//! `run_code` 嵌套工具桥：Per-Thread 解析、全量决策门、CAS 护栏与聚合审计。

use crate::assembly::{McpBridgeToolSpec, McpHostBridge};
use crate::codemode::dts::generate_mcp_dts;
use crate::js_runtime::{BridgeError, BridgeNamespace, SandboxBridge};
use crate::protocol::McpServerPhase;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_core::CoreEngine;
use xylitol_sdk::*;

/// 默认最大嵌套调用次数。
pub const DEFAULT_MAX_NESTED_CALLS: usize = 64;
/// 默认最大并发嵌套调用数。
pub const DEFAULT_MAX_NESTED_CONCURRENCY: usize = 8;
/// 子工具输出进入 JS 堆前的 CAS 溢写阈值。
pub const NESTED_OUTPUT_CAS_THRESHOLD_BYTES: usize = 512 * 1024;
/// 审计事实内联阈值，超出即写 CAS。
pub const AUDIT_INLINE_THRESHOLD_BYTES: usize = 64 * 1024;

/// 单次嵌套工具调用审计条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NestedCallAuditEntry {
    pub namespace: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_effect: Option<SideEffectClass>,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cas_ref: Option<String>,
}

/// 聚合审计落盘结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditCommitOutcome {
    pub committed: bool,
    pub conflict_retried: bool,
    pub cas_ref: Option<CasRef>,
    pub error: Option<String>,
}

/// 按当前 `[[Thread]]` 动态投影工具/MCP 命名空间的沙箱桥。
pub struct NestedToolBridge {
    engine: Arc<CoreEngine>,
    mcp_bridge: Option<Arc<dyn McpHostBridge>>,
    thread_id: ThreadId,
    correlation_id: CorrelationId,
    tool_call_id: ToolCallId,
    exec_idempotency_key: IdempotencyKey,
    effective_project_root: PathBuf,
    exec_driver: Arc<dyn ExecDriver>,
    cas: Arc<dyn CasStore>,
    delta_tx: mpsc::Sender<EphemeralDelta>,
    max_nested_calls: usize,
    semaphore: Arc<Semaphore>,
    call_count: AtomicUsize,
    counter: AtomicU64,
    audit: Mutex<Vec<NestedCallAuditEntry>>,
}

impl NestedToolBridge {
    /// 从一次顶层工具执行上下文构造桥；可见工具每次实时从内核线程视图解析。
    pub fn new(
        engine: Arc<CoreEngine>,
        mcp_bridge: Option<Arc<dyn McpHostBridge>>,
        ctx: &ToolExecContext,
    ) -> Self {
        Self {
            engine,
            mcp_bridge,
            thread_id: ctx.thread_id.clone(),
            correlation_id: ctx.correlation_id.clone(),
            tool_call_id: ctx.tool_call_id.clone(),
            exec_idempotency_key: ctx.exec_idempotency_key.clone(),
            effective_project_root: ctx.effective_project_root.clone(),
            exec_driver: Arc::clone(&ctx.exec_driver),
            cas: Arc::clone(&ctx.cas),
            delta_tx: ctx.delta_tx.clone(),
            max_nested_calls: DEFAULT_MAX_NESTED_CALLS,
            semaphore: Arc::new(Semaphore::new(DEFAULT_MAX_NESTED_CONCURRENCY)),
            call_count: AtomicUsize::new(0),
            counter: AtomicU64::new(0),
            audit: Mutex::new(Vec::new()),
        }
    }

    /// 覆盖嵌套调用上限与并发上限。
    pub fn with_limits(mut self, max_nested_calls: usize, max_concurrency: usize) -> Self {
        self.max_nested_calls = max_nested_calls;
        self.semaphore = Arc::new(Semaphore::new(max_concurrency.max(1)));
        self
    }

    /// 返回至今收集的审计条目快照。
    pub fn audit_entries(&self) -> Vec<NestedCallAuditEntry> {
        self.audit
            .lock()
            .expect("nested audit lock poisoned")
            .clone()
    }

    fn next_seq(&self) -> u64 {
        self.counter.fetch_add(1, Ordering::Relaxed) + 1
    }

    #[allow(clippy::too_many_arguments)]
    fn record_audit(
        &self,
        namespace: &str,
        target: &str,
        tool: Option<&str>,
        server_id: Option<&str>,
        side_effect: Option<SideEffectClass>,
        outcome: &str,
        error_code: Option<&str>,
        started: Instant,
        output_bytes: Option<usize>,
        cas_ref: Option<String>,
    ) {
        self.audit
            .lock()
            .expect("nested audit lock poisoned")
            .push(NestedCallAuditEntry {
                namespace: namespace.to_owned(),
                target: target.to_owned(),
                tool: tool.map(ToOwned::to_owned),
                server_id: server_id.map(ToOwned::to_owned),
                side_effect,
                outcome: outcome.to_owned(),
                error_code: error_code.map(ToOwned::to_owned),
                duration_ms: started.elapsed().as_millis() as u64,
                output_bytes,
                cas_ref,
            });
    }

    async fn evaluate_gate(
        &self,
        wire_name: &str,
        side_effect: SideEffectClass,
        summary: Value,
    ) -> Result<(), BridgeError> {
        let verdict = self
            .engine
            .decision_gate()
            .evaluate(GateRequest {
                thread_id: self.thread_id.clone(),
                tool_call_id: Some(self.tool_call_id.clone()),
                wire_name: Some(wire_name.to_owned()),
                side_effect,
                summary,
            })
            .await
            .map_err(|err| BridgeError::new("GATE_ERROR", err.to_string()))?;
        match verdict {
            GateVerdict::Allow { .. } => Ok(()),
            GateVerdict::Deny { reason } => Err(BridgeError {
                code: "PERMISSION_DENIED".into(),
                message: reason.clone(),
                details: Some(json!({ "tool": wire_name, "reason": reason })),
            }),
            GateVerdict::Suspend(escalation) => Err(decision_required_error(
                wire_name,
                side_effect,
                escalation.violation_summary,
            )),
        }
    }

    async fn call_tool(
        &self,
        method: &str,
        arguments: Value,
        cancel: CancellationToken,
        started: Instant,
    ) -> Result<Value, BridgeError> {
        if method == "run_code" {
            let error = BridgeError::new(
                "SELF_RECURSION_FORBIDDEN",
                "run_code cannot be invoked from inside run_code",
            );
            self.record_audit(
                "tools",
                method,
                Some(method),
                None,
                None,
                "error",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        }
        let Some(tool) = self.engine.resolve_tool_for(&self.thread_id, method) else {
            let error = BridgeError {
                code: "TOOL_NOT_FOUND".into(),
                message: format!("tool `{method}` is not available on this thread"),
                details: Some(json!({ "tool": method })),
            };
            self.record_audit(
                "tools",
                method,
                Some(method),
                None,
                None,
                "error",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        };
        let descriptor = tool.descriptor().clone();
        let side_effect = descriptor.side_effect;
        if let Err(error) = self
            .evaluate_gate(
                method,
                side_effect,
                json!({
                    "wire_name": method,
                    "arguments": arguments,
                    "nested": true,
                }),
            )
            .await
        {
            self.record_audit(
                "tools",
                method,
                Some(method),
                None,
                Some(side_effect),
                audit_outcome_for_code(&error.code),
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        }
        let seq = self.next_seq();
        let child_ctx = ToolExecContext {
            thread_id: self.thread_id.clone(),
            correlation_id: self.correlation_id.clone(),
            tool_call_id: ToolCallId::from(format!("{}:nested:{seq}", self.tool_call_id.0)),
            exec_idempotency_key: IdempotencyKey::from(format!(
                "{}:nested:{seq}",
                self.exec_idempotency_key.0
            )),
            effective_project_root: self.effective_project_root.clone(),
            exec_driver: Arc::clone(&self.exec_driver),
            cas: Arc::clone(&self.cas),
            delta_tx: self.delta_tx.clone(),
            cancel,
        };
        let result = tool.execute(child_ctx, arguments).await;
        self.finish_tool_result(method, side_effect, result, started)
            .await
    }

    async fn finish_tool_result(
        &self,
        method: &str,
        side_effect: SideEffectClass,
        result: Result<ToolExecOutput, ToolError>,
        started: Instant,
    ) -> Result<Value, BridgeError> {
        let error = match result {
            Ok(ToolExecOutput::Completed {
                is_error: false,
                output,
                ..
            }) => {
                return match self.payload_to_value(output).await {
                    Ok((value, output_bytes, cas_ref)) => {
                        self.record_audit(
                            "tools",
                            method,
                            Some(method),
                            None,
                            Some(side_effect),
                            "ok",
                            None,
                            started,
                            output_bytes,
                            cas_ref,
                        );
                        Ok(value)
                    }
                    Err(error) => {
                        self.record_audit(
                            "tools",
                            method,
                            Some(method),
                            None,
                            Some(side_effect),
                            "error",
                            Some(&error.code),
                            started,
                            None,
                            None,
                        );
                        Err(error)
                    }
                };
            }
            Ok(ToolExecOutput::Completed {
                is_error: true,
                output,
                ..
            }) => {
                let (code, message, details) = extract_tool_error(&output);
                BridgeError {
                    code,
                    message,
                    details,
                }
            }
            Ok(ToolExecOutput::NeedsDecision(escalation)) => {
                decision_required_error(method, side_effect, escalation.violation_summary)
            }
            Ok(ToolExecOutput::Aborted { reason, .. }) => {
                let code = match reason {
                    AbortReason::Timeout => "TIMEOUT",
                    AbortReason::Cancelled => "CANCELLED",
                    _ => "ABORTED",
                };
                BridgeError {
                    code: code.into(),
                    message: format!("nested tool `{method}` aborted"),
                    details: Some(json!({ "tool": method, "reason": reason })),
                }
            }
            Err(ToolError::InvalidArguments(message)) => BridgeError {
                code: "INVALID_ARGUMENT".into(),
                message,
                details: Some(json!({ "tool": method })),
            },
            Err(ToolError::NotFound(message)) => BridgeError {
                code: "NOT_FOUND".into(),
                message,
                details: Some(json!({ "tool": method })),
            },
            Err(ToolError::Execution(message)) => BridgeError {
                code: "TOOL_ERROR".into(),
                message,
                details: Some(json!({ "tool": method })),
            },
        };
        self.record_audit(
            "tools",
            method,
            Some(method),
            None,
            Some(side_effect),
            audit_outcome_for_code(&error.code),
            Some(&error.code),
            started,
            None,
            None,
        );
        Err(error)
    }

    async fn call_mcp(
        &self,
        method: &str,
        arguments: Value,
        started: Instant,
        cancel: CancellationToken,
    ) -> Result<Value, BridgeError> {
        match method {
            "list" => self.mcp_list(arguments, started).await,
            "describe" => self.mcp_describe(arguments, started).await,
            "call" => self.mcp_call(arguments, started, cancel).await,
            target_path => {
                self.mcp_call_target(target_path, arguments, started, cancel)
                    .await
            }
        }
    }

    async fn mcp_list(&self, arguments: Value, started: Instant) -> Result<Value, BridgeError> {
        if let Err(error) = self
            .evaluate_gate(
                "mcp.list",
                SideEffectClass::ReadOnly,
                json!({ "method": "mcp.list", "arguments": arguments }),
            )
            .await
        {
            self.record_audit(
                "mcp",
                "list",
                None,
                None,
                Some(SideEffectClass::ReadOnly),
                audit_outcome_for_code(&error.code),
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        }
        let mut statuses = self
            .mcp_bridge
            .as_ref()
            .map(|bridge| bridge.statuses())
            .unwrap_or_default();
        statuses.sort_by(|a, b| a.server_id.cmp(&b.server_id));
        let mut tools = self.ready_mcp_tools();
        tools.sort_by(|a, b| {
            a.server_id
                .cmp(&b.server_id)
                .then_with(|| a.tool_name.cmp(&b.tool_name))
        });
        let summaries: Vec<Value> = tools
            .iter()
            .map(|spec| {
                json!({
                    "server_id": spec.server_id,
                    "tool_name": spec.tool_name,
                    "description": spec.description,
                })
            })
            .collect();
        let value = json!({ "servers": statuses, "tools": summaries });
        let output_bytes = serde_json::to_vec(&value).map(|bytes| bytes.len()).ok();
        self.record_audit(
            "mcp",
            "list",
            None,
            None,
            Some(SideEffectClass::ReadOnly),
            "ok",
            None,
            started,
            output_bytes,
            None,
        );
        Ok(value)
    }

    async fn mcp_describe(&self, arguments: Value, started: Instant) -> Result<Value, BridgeError> {
        let Some(server_id) = server_id_from_arguments(&arguments) else {
            let error = BridgeError {
                code: "INVALID_ARGUMENT".into(),
                message: "mcp.describe requires a server name".into(),
                details: None,
            };
            self.record_audit(
                "mcp",
                "describe",
                None,
                None,
                Some(SideEffectClass::ReadOnly),
                "error",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        };
        if let Err(error) = self
            .evaluate_gate(
                "mcp.describe",
                SideEffectClass::ReadOnly,
                json!({ "method": "mcp.describe", "server_id": server_id }),
            )
            .await
        {
            self.record_audit(
                "mcp",
                &server_id,
                None,
                Some(&server_id),
                Some(SideEffectClass::ReadOnly),
                audit_outcome_for_code(&error.code),
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        }
        let status = self
            .mcp_bridge
            .as_ref()
            .map(|bridge| bridge.statuses())
            .unwrap_or_default()
            .into_iter()
            .find(|status| status.server_id == server_id);
        let Some(status) = status else {
            let error = BridgeError {
                code: "UNKNOWN_SERVER".into(),
                message: format!("mcp server `{server_id}` not found"),
                details: Some(json!({ "server_id": server_id })),
            };
            self.record_audit(
                "mcp",
                &server_id,
                None,
                Some(&server_id),
                Some(SideEffectClass::ReadOnly),
                "not_ready",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        };
        let tools: Vec<McpBridgeToolSpec> = self
            .ready_mcp_tools()
            .into_iter()
            .filter(|spec| spec.server_id == server_id)
            .collect();
        if tools.is_empty() {
            let error = match status.phase {
                McpServerPhase::NeedsAuth => BridgeError {
                    code: "AUTH_REQUIRED".into(),
                    message: format!("mcp server `{server_id}` requires authentication"),
                    details: Some(json!({ "server_id": server_id })),
                },
                _ => BridgeError {
                    code: "TOOL_NOT_READY".into(),
                    message: format!("mcp server `{server_id}` has no ready tools"),
                    details: Some(json!({ "server_id": server_id, "phase": status.phase })),
                },
            };
            self.record_audit(
                "mcp",
                &server_id,
                None,
                Some(&server_id),
                Some(SideEffectClass::ReadOnly),
                "not_ready",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        }
        let dts = generate_mcp_dts(&tools);
        let output_bytes = Some(dts.len());
        self.record_audit(
            "mcp",
            &server_id,
            None,
            Some(&server_id),
            Some(SideEffectClass::ReadOnly),
            "ok",
            None,
            started,
            output_bytes,
            None,
        );
        Ok(Value::String(dts))
    }

    async fn mcp_call(
        &self,
        arguments: Value,
        started: Instant,
        cancel: CancellationToken,
    ) -> Result<Value, BridgeError> {
        let Some((server_id, tool_name, tool_arguments)) = parse_mcp_call_arguments(&arguments)
        else {
            let error = BridgeError {
                code: "INVALID_ARGUMENT".into(),
                message:
                    "mcp.call requires (server, tool, args?) or an object with server and tool"
                        .into(),
                details: None,
            };
            self.record_audit(
                "mcp",
                "call",
                None,
                None,
                Some(SideEffectClass::ExternalSideEffect),
                "error",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        };
        self.invoke_mcp_target(server_id, tool_name, tool_arguments, started, cancel)
            .await
    }

    async fn mcp_call_target(
        &self,
        target_path: &str,
        arguments: Value,
        started: Instant,
        cancel: CancellationToken,
    ) -> Result<Value, BridgeError> {
        let ready = self.ready_mcp_tools();
        let matched = ready
            .into_iter()
            .find(|spec| format!("{}.{}", spec.server_id, spec.tool_name) == target_path);
        let (server_id, tool_name) = match matched {
            Some(spec) => (spec.server_id, spec.tool_name),
            None => {
                let Some((server_id, tool_name)) = target_path.split_once('.') else {
                    let error = BridgeError {
                        code: "TOOL_NOT_FOUND".into(),
                        message: format!("unknown mcp target `{target_path}`"),
                        details: Some(json!({ "target": target_path })),
                    };
                    self.record_audit(
                        "mcp",
                        target_path,
                        None,
                        None,
                        Some(SideEffectClass::ExternalSideEffect),
                        "not_ready",
                        Some(&error.code),
                        started,
                        None,
                        None,
                    );
                    return Err(error);
                };
                (server_id.to_owned(), tool_name.to_owned())
            }
        };
        self.invoke_mcp_target(server_id, tool_name, arguments, started, cancel)
            .await
    }

    async fn invoke_mcp_target(
        &self,
        server_id: String,
        tool_name: String,
        arguments: Value,
        started: Instant,
        cancel: CancellationToken,
    ) -> Result<Value, BridgeError> {
        let target = format!("{server_id}.{tool_name}");
        let wire_name = format!("mcp.{target}");
        if let Err(error) = self
            .evaluate_gate(
                &wire_name,
                SideEffectClass::ExternalSideEffect,
                json!({
                    "wire_name": wire_name,
                    "server_id": server_id,
                    "tool": tool_name,
                    "arguments": arguments,
                }),
            )
            .await
        {
            self.record_audit(
                "mcp",
                &target,
                Some(&tool_name),
                Some(&server_id),
                Some(SideEffectClass::ExternalSideEffect),
                audit_outcome_for_code(&error.code),
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        }
        let ready = self
            .ready_mcp_tools()
            .into_iter()
            .any(|spec| spec.server_id == server_id && spec.tool_name == tool_name);
        if !ready {
            let error = self.mcp_readiness_error(&server_id, &tool_name);
            self.record_audit(
                "mcp",
                &target,
                Some(&tool_name),
                Some(&server_id),
                Some(SideEffectClass::ExternalSideEffect),
                "not_ready",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        }
        let Some(bridge) = &self.mcp_bridge else {
            let error = BridgeError {
                code: "UNKNOWN_SERVER".into(),
                message: format!("mcp server `{server_id}` not found"),
                details: Some(json!({ "server_id": server_id, "tool": tool_name })),
            };
            self.record_audit(
                "mcp",
                &target,
                Some(&tool_name),
                Some(&server_id),
                Some(SideEffectClass::ExternalSideEffect),
                "not_ready",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        };
        let call_result = tokio::select! {
            _ = cancel.cancelled() => {
                let error = BridgeError::new(
                    "CANCELLED",
                    format!("mcp call `{target}` was cancelled"),
                );
                self.record_audit(
                    "mcp",
                    &target,
                    Some(&tool_name),
                    Some(&server_id),
                    Some(SideEffectClass::ExternalSideEffect),
                    "error",
                    Some(&error.code),
                    started,
                    None,
                    None,
                );
                return Err(error);
            }
            result = bridge.call_tool(&server_id, &tool_name, arguments) => result,
        };
        match call_result {
            Ok(value) => {
                let bytes = serde_json::to_vec(&value)
                    .map_err(|err| BridgeError::new("SERIALIZATION_ERROR", err.to_string()))?;
                let output_bytes = Some(bytes.len());
                if bytes.len() > NESTED_OUTPUT_CAS_THRESHOLD_BYTES {
                    let cas_ref = self
                        .cas
                        .put_bytes(&bytes, "application/json")
                        .await
                        .map_err(|err| BridgeError::new("CAS_ERROR", err.to_string()))?;
                    let cas_hash = cas_ref.blake3.clone();
                    let summary = cas_summary(cas_ref);
                    self.record_audit(
                        "mcp",
                        &target,
                        Some(&tool_name),
                        Some(&server_id),
                        Some(SideEffectClass::ExternalSideEffect),
                        "ok",
                        None,
                        started,
                        output_bytes,
                        Some(cas_hash),
                    );
                    return Ok(summary);
                }
                self.record_audit(
                    "mcp",
                    &target,
                    Some(&tool_name),
                    Some(&server_id),
                    Some(SideEffectClass::ExternalSideEffect),
                    "ok",
                    None,
                    started,
                    output_bytes,
                    None,
                );
                Ok(value)
            }
            Err(error) => {
                let code = if error.code.is_empty() {
                    "MCP_ERROR".to_owned()
                } else {
                    error.code.clone()
                };
                let bridge_error = BridgeError {
                    code: code.clone(),
                    message: error.message.clone(),
                    details: Some(json!({
                        "server_id": error.server_id,
                        "tool": tool_name,
                        "status_code": error.status_code,
                        "resource_metadata_url": error.resource_metadata_url,
                        "rpc_code": error.rpc_code,
                    })),
                };
                let outcome = if matches!(code.as_str(), "AUTH_REQUIRED" | "TOOL_NOT_READY") {
                    "not_ready"
                } else {
                    "error"
                };
                self.record_audit(
                    "mcp",
                    &target,
                    Some(&tool_name),
                    Some(&server_id),
                    Some(SideEffectClass::ExternalSideEffect),
                    outcome,
                    Some(&code),
                    started,
                    None,
                    None,
                );
                Err(bridge_error)
            }
        }
    }

    fn ready_mcp_tools(&self) -> Vec<McpBridgeToolSpec> {
        self.mcp_bridge
            .as_ref()
            .map(|bridge| bridge.ready_tool_catalog())
            .unwrap_or_default()
    }

    fn mcp_readiness_error(&self, server_id: &str, tool_name: &str) -> BridgeError {
        let statuses = self
            .mcp_bridge
            .as_ref()
            .map(|bridge| bridge.statuses())
            .unwrap_or_default();
        if let Some(status) = statuses
            .into_iter()
            .find(|status| status.server_id == server_id)
        {
            match status.phase {
                McpServerPhase::NeedsAuth => BridgeError {
                    code: "AUTH_REQUIRED".into(),
                    message: format!("mcp server `{server_id}` requires authentication"),
                    details: Some(json!({
                        "server_id": server_id,
                        "tool": tool_name,
                        "phase": status.phase,
                    })),
                },
                _ => BridgeError {
                    code: "TOOL_NOT_READY".into(),
                    message: format!("mcp tool `{server_id}.{tool_name}` is not ready"),
                    details: Some(json!({
                        "server_id": server_id,
                        "tool": tool_name,
                        "phase": status.phase,
                    })),
                },
            }
        } else {
            BridgeError {
                code: "UNKNOWN_SERVER".into(),
                message: format!("mcp server `{server_id}` not found"),
                details: Some(json!({ "server_id": server_id, "tool": tool_name })),
            }
        }
    }

    async fn payload_to_value(
        &self,
        output: PayloadOrCas,
    ) -> Result<(Value, Option<usize>, Option<String>), BridgeError> {
        match output {
            PayloadOrCas::Inline { text } => {
                let byte_len = text.len();
                if byte_len > NESTED_OUTPUT_CAS_THRESHOLD_BYTES {
                    let cas_ref = self
                        .cas
                        .put_bytes(text.as_bytes(), "text/plain")
                        .await
                        .map_err(|err| BridgeError::new("CAS_ERROR", err.to_string()))?;
                    let cas_hash = cas_ref.blake3.clone();
                    let value = cas_summary(cas_ref);
                    Ok((value, Some(byte_len), Some(cas_hash)))
                } else {
                    let value = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
                    Ok((value, Some(byte_len), None))
                }
            }
            PayloadOrCas::Cas(cas_ref) => {
                let byte_len = usize::try_from(cas_ref.byte_len).ok();
                let cas_hash = cas_ref.blake3.clone();
                if cas_ref.byte_len <= NESTED_OUTPUT_CAS_THRESHOLD_BYTES as u64 {
                    let bytes = self
                        .cas
                        .get_bytes(&cas_ref.blake3)
                        .await
                        .map_err(|err| BridgeError::new("CAS_ERROR", err.to_string()))?
                        .ok_or_else(|| {
                            BridgeError::new(
                                "CAS_NOT_FOUND",
                                format!("cas object `{}` is missing", cas_ref.blake3),
                            )
                        })?;
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    let value = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
                    Ok((value, byte_len, Some(cas_hash)))
                } else {
                    let value = cas_summary(cas_ref);
                    Ok((value, byte_len, Some(cas_hash)))
                }
            }
        }
    }
}

#[async_trait]
impl SandboxBridge for NestedToolBridge {
    fn namespaces(&self) -> Vec<BridgeNamespace> {
        let mut tools: Vec<String> = self
            .engine
            .list_tools_for(&self.thread_id)
            .into_iter()
            .map(|tool| tool.descriptor().wire_name.clone())
            .filter(|wire_name| wire_name != "run_code")
            .collect();
        tools.sort();
        tools.dedup();
        let mut mcp_methods: BTreeSet<String> = ["list", "describe", "call"]
            .into_iter()
            .map(ToOwned::to_owned)
            .collect();
        for spec in self.ready_mcp_tools() {
            mcp_methods.insert(format!("{}.{}", spec.server_id, spec.tool_name));
        }
        vec![
            BridgeNamespace::new("tools", tools),
            BridgeNamespace::new("mcp", mcp_methods),
        ]
    }

    async fn call(
        &self,
        namespace: &str,
        method: &str,
        arguments: Value,
        cancel: CancellationToken,
    ) -> Result<Value, BridgeError> {
        let started = Instant::now();
        let count = self.call_count.fetch_add(1, Ordering::SeqCst) + 1;
        if count > self.max_nested_calls {
            let error = BridgeError::new(
                "MAX_NESTED_CALLS_EXCEEDED",
                format!(
                    "nested call {count} exceeds the limit of {}",
                    self.max_nested_calls
                ),
            );
            self.record_audit(
                namespace,
                method,
                None,
                None,
                None,
                "error",
                Some(&error.code),
                started,
                None,
                None,
            );
            return Err(error);
        }
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|err| BridgeError::new("BRIDGE_CLOSED", err.to_string()))?;
        match namespace {
            "tools" => self.call_tool(method, arguments, cancel, started).await,
            "mcp" => self.call_mcp(method, arguments, started, cancel).await,
            other => {
                let error = BridgeError::new(
                    "BRIDGE_UNAVAILABLE",
                    format!("unknown bridge namespace `{other}`"),
                );
                self.record_audit(
                    other,
                    method,
                    None,
                    None,
                    None,
                    "error",
                    Some(&error.code),
                    started,
                    None,
                    None,
                );
                Err(error)
            }
        }
    }
}

/// 将嵌套调用审计聚合落盘为单条 `ExtensionFact`；遇首次 OCC 冲突重读重试一次。
pub async fn commit_execution_audit(
    engine: &CoreEngine,
    thread_id: &ThreadId,
    cas: &Arc<dyn CasStore>,
    entries: &[NestedCallAuditEntry],
    duration_ms: u64,
) -> AuditCommitOutcome {
    let initial = json!({
        "entries": entries,
        "nested_calls": entries.len(),
        "duration_ms": duration_ms,
    });
    let mut data = initial.clone();
    let mut cas_refs = Vec::new();
    let mut audit_cas_ref = None;
    let serialized = serde_json::to_vec(&initial).unwrap_or_default();
    if serialized.len() > AUDIT_INLINE_THRESHOLD_BYTES {
        match cas.put_bytes(&serialized, "application/json").await {
            Ok(cas_ref) => {
                let compact = json!({
                    "__cas_ref": cas_ref.clone(),
                    "nested_calls": entries.len(),
                    "duration_ms": duration_ms,
                    "truncated": true,
                });
                cas_refs.push(cas_ref.clone());
                audit_cas_ref = Some(cas_ref);
                data = compact;
            }
            Err(err) => {
                tracing::warn!("failed to spill codemode execution audit to CAS: {err}");
                data = json!({
                    "nested_calls": entries.len(),
                    "duration_ms": duration_ms,
                    "truncated": true,
                    "summary_error": err.to_string(),
                });
            }
        }
    }

    let created_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);
    let mut conflict_retried = false;
    for attempt in 0..2 {
        let latest = match engine.store().get_thread(thread_id).await {
            Ok(Some(thread)) => thread,
            Ok(None) => {
                return AuditCommitOutcome {
                    committed: false,
                    conflict_retried,
                    cas_ref: audit_cas_ref,
                    error: Some(format!("thread {thread_id} not found")),
                };
            }
            Err(err) => {
                return AuditCommitOutcome {
                    committed: false,
                    conflict_retried,
                    cas_ref: audit_cas_ref,
                    error: Some(err.to_string()),
                };
            }
        };
        let command = AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from(format!("corr_{}", Uuid::now_v7())),
            idempotency_key: None,
            created_at_ms,
            payload: Fact::ExtensionFact {
                namespace: "codemode".into(),
                ext_type: "execution_audit".into(),
                critical: false,
                cas_refs: cas_refs.clone(),
                data: data.clone(),
            },
        };
        match engine.commit_fact(command).await {
            Ok(_) => {
                return AuditCommitOutcome {
                    committed: true,
                    conflict_retried,
                    cas_ref: audit_cas_ref,
                    error: None,
                };
            }
            Err(CoreError::Storage(StorageError::ConcurrencyConflict { .. })) if attempt == 0 => {
                conflict_retried = true;
                continue;
            }
            Err(err) => {
                tracing::warn!(
                    "failed to commit codemode execution audit for thread {thread_id}: {err}"
                );
                return AuditCommitOutcome {
                    committed: false,
                    conflict_retried,
                    cas_ref: audit_cas_ref,
                    error: Some(err.to_string()),
                };
            }
        }
    }
    AuditCommitOutcome {
        committed: false,
        conflict_retried,
        cas_ref: audit_cas_ref,
        error: Some("execution audit commit exhausted retries".into()),
    }
}

fn cas_summary(cas_ref: CasRef) -> Value {
    let preview = cas_ref.preview.clone();
    json!({
        "__cas_ref": cas_ref,
        "preview": preview,
        "truncated": true,
    })
}

fn extract_tool_error(output: &PayloadOrCas) -> (String, String, Option<Value>) {
    match output {
        PayloadOrCas::Inline { text } => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(mut object)) => {
                let code = object
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("TOOL_ERROR")
                    .to_owned();
                let message = object
                    .get("message")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| text.clone());
                object.remove("code");
                object.remove("message");
                let details = if object.is_empty() {
                    None
                } else {
                    Some(Value::Object(object))
                };
                (code, message, details)
            }
            _ => ("TOOL_ERROR".into(), text.clone(), None),
        },
        PayloadOrCas::Cas(cas_ref) => (
            "TOOL_ERROR".into(),
            cas_ref.preview.clone(),
            Some(json!({ "cas_ref": cas_ref })),
        ),
    }
}

fn server_id_from_arguments(arguments: &Value) -> Option<String> {
    match arguments {
        Value::String(value) if !value.is_empty() => Some(value.clone()),
        Value::Object(object) => object
            .get("server")
            .or_else(|| object.get("server_id"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
        _ => None,
    }
}

fn parse_mcp_call_arguments(arguments: &Value) -> Option<(String, String, Value)> {
    match arguments {
        Value::Array(items) => {
            if !(2..=3).contains(&items.len()) {
                return None;
            }
            let server_id = non_empty_string(&items[0])?;
            let tool_name = non_empty_string(&items[1])?;
            let tool_arguments = items.get(2).cloned().unwrap_or_else(|| json!({}));
            Some((server_id, tool_name, tool_arguments))
        }
        Value::Object(object) => {
            let server_id = object
                .get("server")
                .or_else(|| object.get("server_id"))
                .and_then(non_empty_string)?;
            let tool_name = object
                .get("tool")
                .or_else(|| object.get("tool_name"))
                .and_then(non_empty_string)?;
            let tool_arguments = object
                .get("arguments")
                .or_else(|| object.get("args"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            Some((server_id, tool_name, tool_arguments))
        }
        _ => None,
    }
}

fn non_empty_string(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

fn audit_outcome_for_code(code: &str) -> &'static str {
    match code {
        "PERMISSION_DENIED" => "denied",
        "DECISION_REQUIRED" => "decision_required",
        _ => "error",
    }
}

fn decision_required_error(tool: &str, side_effect: SideEffectClass, reason: Value) -> BridgeError {
    BridgeError {
        code: "DECISION_REQUIRED".into(),
        message: "decision required; call this tool directly at top-level to request approval"
            .into(),
        details: Some(json!({
            "tool": tool,
            "side_effect": side_effect,
            "reason": reason,
            "hint": "Call this tool directly at top-level to request approval.",
        })),
    }
}
