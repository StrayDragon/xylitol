//! `nsh/host` 极薄 CS 通道桥：仅暴露受控窄动词，底层经本机 UDS 直通 `xylitol-host`。
//!
//! 绝不向 TSX JS 暴露 SQLite 句柄、API Key 或本地文件系统权限。

#[cfg(unix)]
use crate::client::UdsClient;
use nsh_platform_tui::HostChannel;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use xylitol_host::{HostFrame, HostRequest, SurfacePatchInput};
use xylitol_sdk::{DecisionOutcome, DecisionToken, IdempotencyKey, SessionId, ThreadId};

/// 允许 TSX 侧调用的受控 `nsh/host` 动词白名单（与 `app/nsh.json` 的 `capabilities.host` 对齐）。
pub const ALLOWED_HOST_METHODS: &[&str] = &[
    "thread.attach",
    "thread.submit",
    "thread.cancel",
    "surface.patch",
    "decision.resolve",
    "session.get",
    "stream.subscribe",
    "mcp.status",
];

/// 为内嵌 `nsh` TUI 装配 `HostChannel`，绑定 `host.params` 与全部受控动词处理器。
#[cfg(unix)]
pub fn configure_host_channel(
    channel: &HostChannel,
    uds_path: PathBuf,
    project_root: &Path,
    rt: tokio::runtime::Handle,
) {
    let mut params = Map::new();
    params.insert(
        "projectRoot".into(),
        Value::String(project_root.to_string_lossy().into_owned()),
    );
    params.insert("target".into(), Value::String("tui".into()));
    params.insert(
        "version".into(),
        Value::String(env!("CARGO_PKG_VERSION").into()),
    );
    channel.set_params(params);

    register_unary_handler(channel, "thread.attach", &uds_path, &rt, |data| {
        let project_root = data
            .get("project_root")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .ok_or_else(|| "missing project_root".to_owned())?;
        let session_id = data
            .get("session_id")
            .and_then(Value::as_str)
            .map(SessionId::from);
        Ok(HostRequest::OpenOrAttachThread {
            project_root,
            worktree_path: None,
            session_id,
            title: None,
            initial_goal: None,
        })
    });

    register_unary_handler(channel, "thread.submit", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .map(ThreadId::from)
            .ok_or_else(|| "missing thread_id".to_owned())?;
        let content = data
            .get("content")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| "missing content".to_owned())?;
        let source = data
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("tui")
            .to_owned();
        let idempotency_key = data
            .get("idempotency_key")
            .and_then(Value::as_str)
            .map(IdempotencyKey::from);
        Ok(HostRequest::SubmitInput {
            thread_id,
            content,
            attachments: vec![],
            source,
            idempotency_key,
        })
    });

    register_unary_handler(channel, "thread.cancel", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .map(ThreadId::from)
            .ok_or_else(|| "missing thread_id".to_owned())?;
        Ok(HostRequest::CancelTurn { thread_id })
    });

    register_unary_handler(channel, "surface.patch", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .map(ThreadId::from)
            .ok_or_else(|| "missing thread_id".to_owned())?;
        let surface_id = data
            .get("surface_id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| "missing surface_id".to_owned())?;
        let expected_revision = data
            .get("expected_revision")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let patch: SurfacePatchInput = serde_json::from_value(
            data.get("patch")
                .cloned()
                .ok_or_else(|| "missing patch".to_owned())?,
        )
        .map_err(|e| format!("invalid patch: {e}"))?;
        Ok(HostRequest::SurfacePatch {
            thread_id,
            surface_id,
            expected_revision,
            patch,
        })
    });

    register_unary_handler(channel, "decision.resolve", &uds_path, &rt, |data| {
        let decision_token = data
            .get("decision_token")
            .and_then(Value::as_str)
            .map(DecisionToken::from)
            .ok_or_else(|| "missing decision_token".to_owned())?;
        let outcome: DecisionOutcome = serde_json::from_value(
            data.get("outcome")
                .cloned()
                .ok_or_else(|| "missing outcome".to_owned())?,
        )
        .map_err(|e| format!("invalid outcome: {e}"))?;
        let actor = data
            .get("actor")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let reason = data
            .get("reason")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let idempotency_key = data
            .get("idempotency_key")
            .and_then(Value::as_str)
            .map(IdempotencyKey::from);
        Ok(HostRequest::ResolveDecision {
            decision_token,
            outcome,
            actor,
            reason,
            idempotency_key,
        })
    });

    register_unary_handler(channel, "session.get", &uds_path, &rt, |data| {
        let session_id = data
            .get("session_id")
            .and_then(Value::as_str)
            .map(SessionId::from)
            .ok_or_else(|| "missing session_id".to_owned())?;
        Ok(HostRequest::GetSessionView { session_id })
    });

    register_unary_handler(channel, "mcp.status", &uds_path, &rt, |_data| {
        Ok(HostRequest::GetMcpStatus)
    });

    // ~keep 订阅转发必须使用 HostCall::sender()，确保 TSX 热重载替换引擎时旧 UDS 转发协程自动关闭不泄漏。
    let sub_uds = uds_path;
    let sub_rt = rt;
    channel.handle("stream.subscribe", move |call| {
        let data = call.data().clone();
        let sender = call.sender();
        let uds = sub_uds.clone();
        sub_rt.spawn(async move {
            let from_global_seq = data
                .get("from_global_seq")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let thread_id = data
                .get("thread_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ThreadId::from);
            let include_ephemeral = data
                .get("include_ephemeral")
                .and_then(Value::as_bool)
                .unwrap_or(true);

            let client = match UdsClient::connect(&uds).await {
                Ok(c) => c,
                Err(e) => {
                    call.reject(e);
                    return;
                }
            };
            let mut rx = match client
                .into_subscription(from_global_seq, thread_id, include_ephemeral)
                .await
            {
                Ok(rx) => rx,
                Err(e) => {
                    call.reject(e);
                    return;
                }
            };
            call.resolve(serde_json::json!({ "subscribed": true }));

            while let Some(frame) = rx.recv().await {
                if sender.is_closed() {
                    break;
                }
                match frame {
                    HostFrame::Fact { envelope } => {
                        if let Some(term_state) =
                            crate::term_status::state_from_fact(&envelope.payload)
                        {
                            crate::term_status::emit_stderr_status(term_state);
                        }
                        if let Ok(val) = serde_json::to_value(envelope)
                            && sender.send("host.fact", val).ok() != Some(true)
                        {
                            break;
                        }
                    }
                    HostFrame::Delta { delta } => {
                        if let Ok(val) = serde_json::to_value(delta)
                            && sender.send("host.delta", val).ok() != Some(true)
                        {
                            break;
                        }
                    }
                    HostFrame::Response { .. } => {}
                }
            }
        });
    });
}

#[cfg(unix)]
fn register_unary_handler<F>(
    channel: &HostChannel,
    name: &'static str,
    uds_path: &Path,
    rt: &tokio::runtime::Handle,
    decode: F,
) where
    F: Fn(&Value) -> Result<HostRequest, String> + Send + Sync + 'static,
{
    let uds = uds_path.to_path_buf();
    let handle = rt.clone();
    let decode = std::sync::Arc::new(decode);
    channel.handle(name, move |call| {
        let data = call.data().clone();
        let uds = uds.clone();
        let decode = std::sync::Arc::clone(&decode);
        handle.spawn(async move {
            let req = match decode(&data) {
                Ok(r) => r,
                Err(e) => {
                    call.reject(e);
                    return;
                }
            };
            match send_uds_unary(&uds, req).await {
                Ok(val) => call.resolve(val),
                Err(e) => call.reject(e),
            }
        });
    });
}

#[cfg(unix)]
async fn send_uds_unary(uds_path: &Path, req: HostRequest) -> Result<Value, String> {
    let mut client = UdsClient::connect(uds_path).await?;
    match client.rpc(req).await? {
        HostFrame::Response {
            ok: true, result, ..
        } => Ok(result.unwrap_or(Value::Null)),
        HostFrame::Response { error, .. } => Err(error.unwrap_or_else(|| "host rpc failed".into())),
        _ => Err("unexpected non-response frame".into()),
    }
}
