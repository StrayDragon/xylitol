//! 默认内置 `bash` 工具：执行链路 100% 穿过 `ExecDriver` 与 64 KiB `CasStore`。
//!
//! 本模块仅作极薄宿主执行外衣（可随时由上层可插拔工具层整体替换），不直接绕过执行边界启动子进程。

use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::sync::mpsc;
use xylitol_providers::compute_tool_schema_digest;
use xylitol_sdk::{
    AbortReason, CAS_INLINE_THRESHOLD_BYTES, CommandSpec, EphemeralDelta, EphemeralExecDelta,
    ExecOutcome, ExecReceipt, ExecRequest, OutputSpill, PayloadOrCas, SideEffectClass, Tool,
    ToolDescriptor, ToolError, ToolExecContext, ToolExecOutput, TraceContext,
};

const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const MAX_TIMEOUT_MS: u64 = 300_000;
const MIN_TIMEOUT_MS: u64 = 100;

const DESCRIPTION: &str = "在项目根目录执行 bash 脚本；stdout/stderr 实时流式回传，超过 64 KiB 的输出自动溢写入 CAS。timeout_ms 默认 30000，上限 300000。";

/// 内置 `bash` 工具（`wire_name = "bash"`，经 `ExecDriver` 执行并继承进程组回收与 CAS 溢写）。
pub struct ShellTool {
    descriptor: ToolDescriptor,
}

impl ShellTool {
    /// 构造默认 `ShellTool` 描述符（线协议名保持干净的 `bash`）。
    pub fn new() -> Self {
        let schema = json!({
            "type": "object",
            "required": ["command"],
            "properties": {
                "command": { "type": "string", "description": "待执行的 bash 脚本文本" },
                "timeout_ms": {
                    "type": "integer",
                    "minimum": MIN_TIMEOUT_MS,
                    "description": "墙钟超时（毫秒），默认 30000，上限 300000"
                }
            }
        });
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "xylitol.builtin.shell".into(),
                wire_name: "bash".into(),
                version: "0.1.0".into(),
                schema_digest: compute_tool_schema_digest(DESCRIPTION, &schema),
                description: DESCRIPTION.into(),
                json_schema: schema,
                side_effect: SideEffectClass::ExternalSideEffect,
                idempotent_hint: false,
            },
        }
    }
}

impl Default for ShellTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ShellTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let script = arguments
            .get("command")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| ToolError::InvalidArguments("missing non-empty `command`".into()))?
            .to_owned();
        let timeout_ms = arguments
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
        let root = ctx.effective_project_root.clone();

        let request = ExecRequest {
            idempotency_key: ctx.exec_idempotency_key.clone(),
            thread_id: ctx.thread_id.clone(),
            project_root: root.clone(),
            command: CommandSpec::Shell { script },
            cwd: root,
            env: BTreeMap::new(),
            timeout: Duration::from_millis(timeout_ms),
            trace_ctx: TraceContext {
                correlation_id: ctx.correlation_id.clone(),
                causation_id: None,
            },
        };

        let (exec_delta_tx, mut exec_delta_rx) = mpsc::channel::<EphemeralExecDelta>(64);
        let (delta_tx, thread_id) = (ctx.delta_tx.clone(), ctx.thread_id.clone());
        let (correlation_id, tool_call_id) = (ctx.correlation_id.clone(), ctx.tool_call_id.clone());
        // ~keep 驱动器只产出与线程无关的 `EphemeralExecDelta`，在此补齐权威归属后推入纯内存总线。
        let forwarder = tokio::spawn(async move {
            while let Some(d) = exec_delta_rx.recv().await {
                let _ = delta_tx.try_send(EphemeralDelta::ToolOutputChunk {
                    thread_id: thread_id.clone(),
                    correlation_id: correlation_id.clone(),
                    tool_call_id: tool_call_id.clone(),
                    stream: d.stream,
                    chunk: d.chunk,
                    offset_bytes: d.offset_bytes,
                });
            }
        });
        let outcome = ctx
            .exec_driver
            .execute(request, exec_delta_tx, ctx.cancel.clone())
            .await;
        let _ = forwarder.await;
        let outcome = outcome.map_err(|e| ToolError::Execution(e.to_string()))?;

        match outcome {
            ExecOutcome::Completed(receipt) => Ok(ToolExecOutput::Completed {
                is_error: receipt.timed_out || receipt.exit_code.unwrap_or(0) != 0,
                output: materialize_output(&ctx, &receipt).await?,
                exit_code: receipt.exit_code,
            }),
            ExecOutcome::Aborted(receipt) => {
                let partial_output =
                    if receipt.spill.is_some() || !receipt.inline_or_preview.is_empty() {
                        Some(materialize_output(&ctx, &receipt).await?)
                    } else {
                        None
                    };
                Ok(ToolExecOutput::Aborted {
                    reason: if receipt.timed_out {
                        AbortReason::Timeout
                    } else {
                        AbortReason::Cancelled
                    },
                    partial_output,
                })
            }
            // ~keep 驱动内越界升级原样透传给内核提交 `DecisionRequested`，工具层绝不自行裁决。
            ExecOutcome::NeedsDecision(escalation) => Ok(ToolExecOutput::NeedsDecision(escalation)),
        }
    }
}

async fn materialize_output(
    ctx: &ToolExecContext,
    receipt: &ExecReceipt,
) -> Result<PayloadOrCas, ToolError> {
    match &receipt.spill {
        Some(OutputSpill::CasRef(cas_ref)) => Ok(PayloadOrCas::Cas(cas_ref.clone())),
        Some(spill) => {
            let stream = ctx
                .exec_driver
                .open_spill_stream(spill)
                .await
                .map_err(|e| ToolError::Execution(e.to_string()))?;
            let cas_ref = ctx
                .cas
                .put_stream(stream, "text/plain")
                .await
                .map_err(|e| ToolError::Execution(e.to_string()))?;
            Ok(PayloadOrCas::Cas(cas_ref))
        }
        None if receipt.inline_or_preview.len() > CAS_INLINE_THRESHOLD_BYTES => {
            let cas_ref = ctx
                .cas
                .put_bytes(receipt.inline_or_preview.as_bytes(), "text/plain")
                .await
                .map_err(|e| ToolError::Execution(e.to_string()))?;
            Ok(PayloadOrCas::Cas(cas_ref))
        }
        None => Ok(PayloadOrCas::Inline {
            text: receipt.inline_or_preview.clone(),
        }),
    }
}
