//! `xylitol print`（别名 `exec`）：无头一次性执行，支持 `text` 与 `stream-json` NDJSON 输出。

use crate::client::{build_host_config_for_project, resolve_data_dir};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_host::{
    AttachThreadResponse, HostDispatcher, HostFrame, HostRequest, HostRequestEnvelope, HostRuntime,
};
use xylitol_sdk::{EphemeralDelta, Fact, ThreadId};

/// 无头输出格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OutputFormat {
    Text,
    #[value(name = "stream-json")]
    StreamJson,
}

/// `xylitol print` 执行参数。
#[derive(Debug, Clone)]
pub struct PrintOptions {
    pub prompt: Option<String>,
    pub project: PathBuf,
    pub data_dir: Option<PathBuf>,
    pub config_path: Option<PathBuf>,
    pub model: Option<String>,
    pub output_format: OutputFormat,
    pub include_deltas: bool,
    pub wait_mcp_ms: u64,
}

/// 无头单次执行退出码（对齐 RFC §2.1）。
pub mod exit_codes {
    pub const OK: u8 = 0;
    pub const ERROR: u8 = 1;
    pub const BUDGET_EXHAUSTED: u8 = 3;
    pub const SUSPENDED: u8 = 4;
    pub const CANCELLED: u8 = 130;
}

/// `xylitol print` CLI 入口。
pub fn run(opts: PrintOptions) -> ExitCode {
    let prompt = match resolve_prompt(opts.prompt.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("xylitol print: {e}");
            return ExitCode::from(exit_codes::ERROR);
        }
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("xylitol print: 创建运行时失败: {e}");
            return ExitCode::from(exit_codes::ERROR);
        }
    };

    let code = rt.block_on(async move {
        let data_dir = resolve_data_dir(opts.data_dir.as_deref());
        let host_cfg = match build_host_config_for_project(
            &opts.project,
            &data_dir,
            opts.config_path.as_deref(),
            opts.model.as_deref(),
        ) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("xylitol print: {e}");
                return exit_codes::ERROR;
            }
        };
        if let Some(hint) = host_cfg.default_model_unavailable_hint() {
            eprintln!("xylitol print: {hint}");
            return exit_codes::ERROR;
        }
        let runtime = match HostRuntime::boot(host_cfg).await {
            Ok(r) => Arc::new(r),
            Err(e) => {
                eprintln!("xylitol print: 启动 HostRuntime 失败: {e}");
                return exit_codes::ERROR;
            }
        };
        let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
        let cancel = CancellationToken::new();
        let sig_cancel = cancel.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            sig_cancel.cancel();
        });

        let mut stdout = io::stdout().lock();
        let code = execute_print_with_dispatcher(
            &dispatcher,
            &opts.project,
            &prompt,
            opts.output_format,
            opts.include_deltas,
            Duration::from_millis(opts.wait_mcp_ms),
            cancel,
            &mut stdout,
        )
        .await
        .unwrap_or_else(|e| {
            eprintln!("xylitol print: {e}");
            exit_codes::ERROR
        });

        let _ = runtime.shutdown().await;
        code
    });

    ExitCode::from(code)
}

fn resolve_prompt(arg: Option<&str>) -> Result<String, String> {
    if let Some(text) = arg {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_owned());
        }
    }
    let mut stdin_buf = String::new();
    io::stdin()
        .read_to_string(&mut stdin_buf)
        .map_err(|e| format!("读取标准输入失败: {e}"))?;
    let trimmed = stdin_buf.trim();
    if trimmed.is_empty() {
        return Err("缺少输入提示词（请通过位置参数或 stdin 提供）".into());
    }
    Ok(trimmed.to_owned())
}

/// 通过已有 `HostDispatcher` 执行无头单轮对话并将结果写入 `writer`（便于集成测试与复用）。
#[allow(clippy::too_many_arguments)]
pub async fn execute_print_with_dispatcher<W: Write>(
    dispatcher: &HostDispatcher,
    project_root: &std::path::Path,
    prompt: &str,
    output_format: OutputFormat,
    include_deltas: bool,
    wait_mcp: Duration,
    cancel: CancellationToken,
    writer: &mut W,
) -> Result<u8, String> {
    if !wait_mcp.is_zero()
        && let Some(bridge) = dispatcher.runtime().mcp_bridge()
    {
        tokio::select! {
            _ = cancel.cancelled() => return Ok(exit_codes::CANCELLED),
            _ = bridge.wait_settled(wait_mcp) => {}
        }
    }
    let attach_frame = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: format!("print_attach_{}", Uuid::now_v7()),
            request: HostRequest::OpenOrAttachThread {
                project_root: project_root.to_path_buf(),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: Some("print".into()),
                initial_goal: Some(prompt.to_owned()),
            },
        })
        .await;

    let attach: AttachThreadResponse = match attach_frame {
        HostFrame::Response {
            ok: true,
            result: Some(v),
            ..
        } => serde_json::from_value(v).map_err(|e| format!("解析附着响应失败: {e}"))?,
        HostFrame::Response { error, .. } => {
            return Err(error.unwrap_or_else(|| "open_or_attach_thread failed".into()));
        }
        _ => return Err("unexpected attach response frame".into()),
    };

    let thread_id: ThreadId = attach.thread.thread_id.clone();

    // ~keep O(1) 读取当前线程末尾事实的 global_seq 作为订阅水位（绝不扫描全局 facts 表），先订阅再提交确保零漏帧。
    let start_global_seq = if attach.thread.head_thread_seq > 0 {
        dispatcher
            .runtime()
            .engine()
            .store()
            .read_thread_facts(
                &thread_id,
                attach.thread.head_thread_seq.saturating_sub(1),
                1,
            )
            .await
            .map_err(|e| e.to_string())?
            .last()
            .map(|f| f.global_seq)
            .unwrap_or(0)
    } else {
        0
    };

    let sub_cancel = cancel.child_token();
    let mut fact_rx = dispatcher.runtime().engine().subscribe_catchup_with_cancel(
        start_global_seq,
        Some(thread_id.clone()),
        256,
        sub_cancel.clone(),
    );

    let (delta_tx, mut delta_rx) = mpsc::channel::<EphemeralDelta>(256);
    if include_deltas {
        let mut bus_rx = dispatcher.runtime().engine().event_bus().subscribe_deltas();
        let target_tid = thread_id.clone();
        let d_cancel = sub_cancel.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = d_cancel.cancelled() => break,
                    res = bus_rx.recv() => match res {
                        Ok(delta) if delta.thread_id() == &target_tid => {
                            let _ = delta_tx.try_send(delta);
                        }
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        });
    } else {
        drop(delta_tx);
    }

    let submit_frame = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: format!("print_submit_{}", Uuid::now_v7()),
            request: HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: prompt.to_owned(),
                attachments: vec![],
                source: "cli:print".into(),
                idempotency_key: Some(xylitol_sdk::IdempotencyKey::from(format!(
                    "print:{}",
                    Uuid::now_v7()
                ))),
            },
        })
        .await;

    if let HostFrame::Response {
        ok: false, error, ..
    } = submit_frame
    {
        sub_cancel.cancel();
        return Err(error.unwrap_or_else(|| "submit_input failed".into()));
    }

    let mut last_assistant_text = String::new();
    let exit_code: u8;

    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = dispatcher.runtime().engine().cancel_turn(&thread_id).await;
                exit_code = exit_codes::CANCELLED;
                break;
            }
            Some(delta) = delta_rx.recv(), if include_deltas => {
                if output_format == OutputFormat::StreamJson {
                    write_ndjson(writer, &HostFrame::Delta { delta: Box::new(delta) })?;
                }
            }
            maybe = fact_rx.recv() => {
                let Some(env) = maybe else {
                    exit_code = exit_codes::ERROR;
                    break;
                };
                if output_format == OutputFormat::StreamJson {
                    write_ndjson(writer, &HostFrame::Fact { envelope: Box::new(env.clone()) })?;
                }
                match &env.payload {
                    Fact::LlmCallCommitted { assistant_text, .. } => {
                        last_assistant_text = assistant_text.text_or_preview().to_owned();
                    }
                    Fact::TurnCompleted { .. } => {
                        exit_code = exit_codes::OK;
                        break;
                    }
                    Fact::TurnCancelled { .. } => {
                        exit_code = exit_codes::CANCELLED;
                        break;
                    }
                    Fact::BudgetExhausted { .. } => {
                        exit_code = exit_codes::BUDGET_EXHAUSTED;
                        break;
                    }
                    Fact::DecisionRequested { .. } | Fact::ToolCallIndeterminate { .. } => {
                        exit_code = exit_codes::SUSPENDED;
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    sub_cancel.cancel();

    match output_format {
        OutputFormat::Text => {
            if !last_assistant_text.is_empty() {
                writeln!(writer, "{last_assistant_text}").map_err(|e| e.to_string())?;
            }
        }
        OutputFormat::StreamJson => {
            let summary = serde_json::json!({
                "frame": "summary",
                "thread_id": thread_id,
                "exit_code": exit_code,
            });
            write_ndjson(writer, &summary)?;
        }
    }
    writer.flush().map_err(|e| e.to_string())?;

    Ok(exit_code)
}

fn write_ndjson<W: Write, T: serde::Serialize>(writer: &mut W, value: &T) -> Result<(), String> {
    serde_json::to_writer(&mut *writer, value).map_err(|e| e.to_string())?;
    writeln!(writer).map_err(|e| e.to_string())
}
