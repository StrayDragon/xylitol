//! 全工具 `CodeMode`：`run_code` 沙箱工具、紧凑 `.d.ts` 与嵌套工具桥。

pub mod bridge;
pub mod dts;

pub use bridge::{
    AUDIT_INLINE_THRESHOLD_BYTES, AuditCommitOutcome, DEFAULT_MAX_NESTED_CALLS,
    DEFAULT_MAX_NESTED_CONCURRENCY, NESTED_OUTPUT_CAS_THRESHOLD_BYTES, NestedCallAuditEntry,
    NestedToolBridge, commit_execution_audit,
};
pub use dts::{
    DEFAULT_INLINE_MCP_DTS_MAX_TOOLS, DTS_DESCRIPTION_MAX_CHARS, DTS_ENUM_MAX_ITEMS,
    DTS_MAX_NESTING_DEPTH, DTS_STATIC_BUDGET_BYTES, generate_mcp_dts,
    generate_run_code_description, generate_tools_dts,
};

use crate::assembly::McpHostBridge;
use crate::js_runtime::{SandboxAbort, SandboxBridge, SandboxConfig, run_script};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use xylitol_core::CoreEngine;
use xylitol_providers::compute_tool_schema_digest;
use xylitol_sdk::{
    AbortReason, CAS_INLINE_THRESHOLD_BYTES, PayloadOrCas, SideEffectClass, Tool, ToolDescriptor,
    ToolError, ToolExecContext, ToolExecOutput,
};

/// `run_code` 默认墙钟超时（毫秒）。
pub const DEFAULT_RUN_CODE_TIMEOUT_MS: u64 = 30_000;
/// `run_code` 硬顶墙钟超时（毫秒）。
pub const MAX_RUN_CODE_TIMEOUT_MS: u64 = 120_000;

/// 泛用 `run_code` 工具：在 32 MiB 沙箱内投影当前 `[[Thread]]` 工具与 MCP 命名空间。
pub struct RunCodeTool {
    descriptor: ToolDescriptor,
    engine: Arc<CoreEngine>,
    mcp_bridge: Option<Arc<dyn McpHostBridge>>,
}

impl RunCodeTool {
    /// 由 Per-Thread 引擎、可选 MCP 桥与非 MCP 工具静态列表构造 `run_code`。
    pub fn new(
        engine: Arc<CoreEngine>,
        mcp_bridge: Option<Arc<dyn McpHostBridge>>,
        static_tools: Vec<ToolDescriptor>,
    ) -> Self {
        let description = generate_run_code_description(&static_tools);
        let json_schema = json!({
            "type": "object",
            "required": ["code"],
            "properties": {
                "code": {
                    "type": "string",
                    "description": "脚本体，运行于 (async () => { ... })() 包装内，可用 return 返回终值"
                },
                "timeout_ms": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_RUN_CODE_TIMEOUT_MS
                }
            }
        });
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "xylitol.builtin.run_code".into(),
                wire_name: "run_code".into(),
                version: "1.0.0".into(),
                schema_digest: compute_tool_schema_digest(&description, &json_schema),
                description,
                json_schema,
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: false,
            },
            engine,
            mcp_bridge,
        }
    }
}

#[async_trait]
impl Tool for RunCodeTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let code = arguments
            .get("code")
            .and_then(Value::as_str)
            .filter(|code| !code.trim().is_empty())
            .ok_or_else(|| ToolError::InvalidArguments("missing non-empty `code`".into()))?
            .to_owned();
        let timeout_ms = arguments
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_RUN_CODE_TIMEOUT_MS)
            .clamp(1, MAX_RUN_CODE_TIMEOUT_MS);
        let config = SandboxConfig {
            timeout: Duration::from_millis(timeout_ms),
            heap_bytes: 32 << 20,
            stack_limit: 512 * 1024,
            native_depth_limit: 64,
            stack_bytes: 4 << 20,
            max_json_depth: 64,
            max_json_bytes: 4 << 20,
            max_output_bytes: 32 * 1024,
            filename: "run_code.js".into(),
            expose_console: true,
        };
        let bridge = Arc::new(NestedToolBridge::new(
            Arc::clone(&self.engine),
            self.mcp_bridge.clone(),
            &ctx,
        ));
        let bridge_dyn: Arc<dyn SandboxBridge> = bridge.clone();
        let outcome = run_script(config, &code, bridge_dyn, ctx.cancel.clone()).await;
        let entries = bridge.audit_entries();
        let audit_outcome = commit_execution_audit(
            &self.engine,
            &ctx.thread_id,
            &ctx.cas,
            &entries,
            outcome.duration_ms,
        )
        .await;
        let audit_json = json!({
            "nested_calls": entries.len(),
            "committed": audit_outcome.committed,
            "conflict_retried": audit_outcome.conflict_retried,
            "cas_ref": audit_outcome.cas_ref,
            "error": audit_outcome.error,
        });
        match outcome.result {
            Ok(value) => {
                let envelope = json!({
                    "result": value,
                    "console": outcome.output,
                    "console_truncated": outcome.output_truncated,
                    "duration_ms": outcome.duration_ms,
                    "_audit": audit_json,
                });
                let text = serde_json::to_string(&envelope)
                    .map_err(|err| ToolError::Execution(err.to_string()))?;
                let output = payload_or_cas(&ctx, text, "application/json").await?;
                Ok(ToolExecOutput::Completed {
                    is_error: false,
                    output,
                    exit_code: Some(0),
                })
            }
            Err(error) => {
                if let Some(abort) = outcome.abort {
                    let reason = match abort {
                        SandboxAbort::Timeout => AbortReason::Timeout,
                        SandboxAbort::Cancelled => AbortReason::Cancelled,
                    };
                    let mut payload = serde_json::to_value(&error).unwrap_or_else(
                        |_| json!({ "code": error.code, "message": error.message }),
                    );
                    if let Some(object) = payload.as_object_mut() {
                        object.insert("console".into(), json!(outcome.output));
                        object.insert("console_truncated".into(), json!(outcome.output_truncated));
                        object.insert("_audit".into(), audit_json);
                    }
                    let text = serde_json::to_string(&payload)
                        .map_err(|err| ToolError::Execution(err.to_string()))?;
                    let partial_output = payload_or_cas(&ctx, text, "application/json").await.ok();
                    return Ok(ToolExecOutput::Aborted {
                        reason,
                        partial_output,
                    });
                }
                let mut payload = serde_json::to_value(&error)
                    .unwrap_or_else(|_| json!({ "code": error.code, "message": error.message }));
                if let Some(object) = payload.as_object_mut() {
                    object.insert("console".into(), json!(outcome.output));
                    object.insert("console_truncated".into(), json!(outcome.output_truncated));
                    object.insert("_audit".into(), audit_json);
                }
                let text = serde_json::to_string(&payload)
                    .map_err(|err| ToolError::Execution(err.to_string()))?;
                let output = payload_or_cas(&ctx, text, "application/json").await?;
                Ok(ToolExecOutput::Completed {
                    is_error: true,
                    output,
                    exit_code: Some(1),
                })
            }
        }
    }
}

async fn payload_or_cas(
    ctx: &ToolExecContext,
    text: String,
    content_type: &str,
) -> Result<PayloadOrCas, ToolError> {
    if text.len() > CAS_INLINE_THRESHOLD_BYTES {
        let cas_ref = ctx
            .cas
            .put_bytes(text.as_bytes(), content_type)
            .await
            .map_err(|err| ToolError::Execution(err.to_string()))?;
        Ok(PayloadOrCas::Cas(cas_ref))
    } else {
        Ok(PayloadOrCas::Inline { text })
    }
}
