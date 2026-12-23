//! `host.exec` 原语：经 `ExecDriver` 边界执行命令并转发实时输出。

use super::path_guard::resolve_read_path;
use super::{HostPrimitives, PrimitiveContext, PrimitiveError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;
use tokio::sync::mpsc;
use xylitol_sdk::{
    CasRef, CommandSpec, EphemeralDelta, EphemeralExecDelta, ExecOutcome, ExecReceipt, ExecRequest,
    OutputSpill, TraceContext,
};

/// `host.exec` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct ExecArgs {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// `host.exec` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecResult {
    pub exit_code: Option<i32>,
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cas_ref: Option<CasRef>,
    pub truncated: bool,
    pub duration_ms: u64,
    pub timed_out: bool,
}

impl HostPrimitives {
    /// 在项目根内执行命令；`cwd` 先经路径守卫校验，幂等键派生为 `"{parent}:sub:{seq}"`。
    pub async fn exec(
        &self,
        ctx: &PrimitiveContext,
        args: ExecArgs,
    ) -> Result<ExecResult, PrimitiveError> {
        if ctx.cancel.is_cancelled() {
            return Err(PrimitiveError::Cancelled);
        }
        let command = match (args.argv, args.command) {
            (Some(argv), _) => {
                let mut iter = argv.into_iter();
                let program = iter
                    .next()
                    .filter(|program| !program.is_empty())
                    .ok_or_else(|| {
                        PrimitiveError::InvalidArgument("argv must contain a program name".into())
                    })?;
                CommandSpec::Argv {
                    program,
                    args: iter.collect(),
                }
            }
            (None, Some(script)) if !script.trim().is_empty() => CommandSpec::Shell { script },
            _ => {
                return Err(PrimitiveError::InvalidArgument(
                    "exec requires a non-empty `argv` or `command`".into(),
                ));
            }
        };
        let cwd_raw = args.cwd.unwrap_or_else(|| ".".into());
        let cwd = resolve_read_path(&ctx.effective_project_root, &cwd_raw)?;
        let metadata = fs::metadata(&cwd)
            .map_err(|error| PrimitiveError::Io(format!("stat cwd `{cwd_raw}`: {error}")))?;
        if !metadata.is_dir() {
            return Err(PrimitiveError::InvalidArgument(format!(
                "cwd `{cwd_raw}` is not a directory"
            )));
        }
        let timeout_ms = args
            .timeout_ms
            .unwrap_or(self.limits.exec_default_timeout_ms)
            .clamp(1, self.limits.exec_max_timeout_ms);
        let request = ExecRequest {
            idempotency_key: ctx.next_sub_idempotency_key(),
            thread_id: ctx.thread_id.clone(),
            project_root: ctx.effective_project_root.clone(),
            command,
            cwd,
            env: args.env.unwrap_or_default(),
            timeout: Duration::from_millis(timeout_ms),
            trace_ctx: TraceContext {
                correlation_id: ctx.correlation_id.clone(),
                causation_id: None,
            },
        };
        let (exec_delta_tx, mut exec_delta_rx) = mpsc::channel::<EphemeralExecDelta>(64);
        let (delta_tx, thread_id) = (ctx.delta_tx.clone(), ctx.thread_id.clone());
        let (correlation_id, tool_call_id) = (ctx.correlation_id.clone(), ctx.tool_call_id.clone());
        let forwarder = tokio::spawn(async move {
            while let Some(delta) = exec_delta_rx.recv().await {
                let _ = delta_tx.try_send(EphemeralDelta::ToolOutputChunk {
                    thread_id: thread_id.clone(),
                    correlation_id: correlation_id.clone(),
                    tool_call_id: tool_call_id.clone(),
                    stream: delta.stream,
                    chunk: delta.chunk,
                    offset_bytes: delta.offset_bytes,
                });
            }
        });
        let outcome = ctx
            .exec_driver
            .execute(request, exec_delta_tx, ctx.cancel.clone())
            .await;
        let _ = forwarder.await;
        match outcome.map_err(|error| PrimitiveError::Exec(error.to_string()))? {
            ExecOutcome::Completed(receipt) => materialize(ctx, &receipt).await,
            ExecOutcome::Aborted(receipt) => materialize(ctx, &receipt).await,
            ExecOutcome::NeedsDecision(escalation) => {
                Err(PrimitiveError::DecisionRequired(Box::new(escalation)))
            }
        }
    }
}

async fn materialize(
    ctx: &PrimitiveContext,
    receipt: &ExecReceipt,
) -> Result<ExecResult, PrimitiveError> {
    let mut cas_ref = None;
    let mut truncated = false;
    match &receipt.spill {
        Some(OutputSpill::CasRef(existing)) => {
            cas_ref = Some(existing.clone());
            truncated = true;
        }
        Some(spill) => {
            let stream = ctx
                .exec_driver
                .open_spill_stream(spill)
                .await
                .map_err(|error| PrimitiveError::Exec(error.to_string()))?;
            let stored = ctx
                .cas
                .put_stream(stream, "text/plain")
                .await
                .map_err(|error| PrimitiveError::Cas(error.to_string()))?;
            cas_ref = Some(stored);
            truncated = true;
        }
        None => {}
    }
    Ok(ExecResult {
        exit_code: receipt.exit_code,
        output: receipt.inline_or_preview.clone(),
        cas_ref,
        truncated,
        duration_ms: receipt.duration_ms,
        timed_out: receipt.timed_out,
    })
}
