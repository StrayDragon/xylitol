//! 统一只读 Telemetry 缝面与本地 LLM 调用快照。
//!
//! 观测型副作用不得阻断或改变 Turn 结果：所有序列化、CAS、存储与 OCC 错误仅告警后吞掉。

use async_trait::async_trait;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_core::{Clock, CoreEngine};
use xylitol_sdk::{
    AppendFactCommand, CURRENT_FACT_SCHEMA_VERSION, CasRef, CasStore, ContextEpochProjection,
    ContextProjector, CoreError, CorrelationId, EphemeralDelta, EpochId, Fact, FactEnvelope,
    FactId, FinishReason, HarnessConfigSnapshot, LlmRequest, LlmResponse, ModelProvider,
    ProviderError, ResourceMeter, ThreadId, ThreadProjection, TokenUsage, ToolManifestSnapshot,
};

/// `Fact::ExtensionFact.namespace`：本地 LLM 调用追踪事实命名空间。
pub const DEBUG_LLM_TRACE_NAMESPACE: &str = "debug.llm_trace";
/// `Fact::ExtensionFact.ext_type`：单次模型调用追踪事实类型。
pub const DEBUG_LLM_TRACE_EXT_TYPE: &str = "call";
/// 投影器注入、Provider 入口剥离的内部调用上下文键，绝不透传给内层 Provider。
pub const INTERNAL_CALL_CTX_KEY: &str = "__xylitol_call_ctx";

/// 单次模型调用的归因上下文（由投影器注入，Provider 装饰器消费）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmCallContext {
    pub thread_id: ThreadId,
    pub project_root: PathBuf,
    pub epoch_id: EpochId,
    pub correlation_id: Option<CorrelationId>,
    pub step_index: u32,
    pub model_id: String,
    pub profile_name: String,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

/// 响应摘要：只保留长度与用量，避免把大文本复制进遥测记录。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmResponseSummary {
    pub model_id: String,
    pub assistant_text_len: usize,
    pub reasoning_len: usize,
    pub tool_call_count: usize,
    pub usage: TokenUsage,
    pub finish_reason: FinishReason,
}

/// 一次模型调用的完整只读遥测记录。
#[derive(Debug, Clone)]
pub struct LlmCallTraceRecord {
    pub ctx: LlmCallContext,
    pub attempt: u32,
    pub provider_id: String,
    pub request: LlmRequest,
    pub wire_request: Option<serde_json::Value>,
    pub response: Option<LlmResponseSummary>,
    pub error: Option<String>,
    pub duration_ms: u64,
    pub started_at_ms: i64,
    pub finished_at_ms: i64,
}

/// 线协议预览器：纯函数地把脱敏后的 `LlmRequest` 映射为线协议 JSON。
pub type WireRequestPreviewer = Arc<dyn Fn(&LlmRequest) -> Option<serde_json::Value> + Send + Sync>;

type AttemptKey = (ThreadId, Option<CorrelationId>, u32);

/// 统一只读遥测接收缝面：任何实现都不得反向驱动 Turn 状态机。
#[async_trait]
pub trait TelemetrySink: Send + Sync {
    fn sink_id(&self) -> &str;

    async fn on_llm_call(&self, record: &LlmCallTraceRecord);
}

const SENSITIVE_KEY_FRAGMENTS: [&str; 4] = ["api_key", "authorization", "secret", "password"];

fn is_sensitive_key(key: &str) -> bool {
    let normalized = key.to_ascii_lowercase().replace('-', "_");
    if SENSITIVE_KEY_FRAGMENTS
        .iter()
        .any(|fragment| normalized.contains(fragment))
    {
        return true;
    }
    // ~keep 匹配凭据类 token（如 token / access_token / x-auth-token），避免误伤 max_tokens / max_output_tokens / budget_tokens。
    normalized == "token" || normalized.ends_with("_token")
}

fn is_non_empty_leaf(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::String(text) => !text.is_empty(),
        serde_json::Value::Object(_) | serde_json::Value::Array(_) => false,
        _ => true,
    }
}

/// 递归移除内部调用上下文键，并把敏感键名下的非空叶子值替换为 `[REDACTED]`。
pub fn sanitize_json_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.remove(INTERNAL_CALL_CTX_KEY);
            for (key, child) in map.iter_mut() {
                if is_sensitive_key(key) && is_non_empty_leaf(child) {
                    *child = serde_json::Value::String("[REDACTED]".into());
                } else {
                    sanitize_json_value(child);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                sanitize_json_value(item);
            }
        }
        _ => {}
    }
}

/// 克隆请求并脱敏 `provider_options`，同时移除内部调用上下文键。
pub fn sanitize_llm_request(req: &LlmRequest) -> LlmRequest {
    let mut sanitized = req.clone();
    sanitized.provider_options.remove(INTERNAL_CALL_CTX_KEY);
    for (key, value) in sanitized.provider_options.iter_mut() {
        if is_sensitive_key(key) && is_non_empty_leaf(value) {
            *value = serde_json::Value::String("[REDACTED]".into());
        } else {
            sanitize_json_value(value);
        }
    }
    sanitized
}

/// 计算系统提示与工具清单的规范化 BLAKE3 前缀摘要。
pub fn compute_prefix_digest(req: &LlmRequest) -> String {
    let payload = serde_json::json!({
        "system_blocks": &req.system_blocks,
        "tools": &req.tools,
    });
    let bytes = xylitol_providers::canonical_json_bytes(&payload);
    blake3::hash(&bytes).to_hex().to_string()
}

fn finish_reason_name(reason: &FinishReason) -> &'static str {
    match reason {
        FinishReason::Stop => "stop",
        FinishReason::ToolUse => "tool_use",
        FinishReason::Length => "length",
        FinishReason::ContentFilter => "content_filter",
        FinishReason::Other { .. } => "other",
    }
}

/// 默认本地调试 Sink：脱敏请求与线协议预览写入 CAS，再同步提交轻量 `ExtensionFact`。
pub struct LocalDebugTelemetrySink {
    cas: Arc<dyn CasStore>,
    clock: Arc<dyn Clock>,
    engine: OnceLock<Weak<CoreEngine>>,
    include_wire_request: bool,
}

impl LocalDebugTelemetrySink {
    /// 构造默认本地调试 Sink；`bind_engine` 前仅能写 CAS，无法提交事实。
    pub fn new(cas: Arc<dyn CasStore>, clock: Arc<dyn Clock>, include_wire_request: bool) -> Self {
        Self {
            cas,
            clock,
            engine: OnceLock::new(),
            include_wire_request,
        }
    }

    /// 在内核创建后一次性绑定弱引用，避免 Sink 阻止 `CoreEngine` 释放。
    pub fn bind_engine(&self, engine: &Arc<CoreEngine>) {
        let _ = self.engine.set(Arc::downgrade(engine));
    }

    async fn record_inner(&self, record: &LlmCallTraceRecord) -> Result<(), String> {
        let sanitized = sanitize_llm_request(&record.request);
        let request_bytes = serde_json::to_vec(&sanitized)
            .map_err(|err| format!("serialize sanitized llm request: {err}"))?;
        let request_cas = self
            .cas
            .put_bytes(&request_bytes, "application/json")
            .await
            .map_err(|err| format!("persist request cas: {err}"))?;

        let wire_request_cas = if self.include_wire_request {
            match &record.wire_request {
                Some(wire_request) => {
                    let mut sanitized_wire = wire_request.clone();
                    sanitize_json_value(&mut sanitized_wire);
                    let bytes = serde_json::to_vec(&sanitized_wire)
                        .map_err(|err| format!("serialize sanitized wire request: {err}"))?;
                    Some(
                        self.cas
                            .put_bytes(&bytes, "application/json")
                            .await
                            .map_err(|err| format!("persist wire request cas: {err}"))?,
                    )
                }
                None => None,
            }
        } else {
            None
        };

        let mut cas_refs: Vec<CasRef> = vec![request_cas.clone()];
        if let Some(wire) = &wire_request_cas {
            cas_refs.push(wire.clone());
        }

        let response = record.response.as_ref();
        let usage = match response {
            Some(summary) => serde_json::to_value(&summary.usage)
                .map_err(|err| format!("serialize telemetry usage: {err}"))?,
            None => serde_json::Value::Null,
        };
        let data = serde_json::json!({
            "epoch_id": &record.ctx.epoch_id,
            "step_index": record.ctx.step_index,
            "attempt": record.attempt,
            "model_id": &record.ctx.model_id,
            "provider_id": &record.provider_id,
            "reasoning_effort": &record.ctx.reasoning_effort,
            "duration_ms": record.duration_ms,
            "ok": record.error.is_none() && response.is_some(),
            "error": &record.error,
            "finish_reason": response.map(|summary| finish_reason_name(&summary.finish_reason)),
            "usage": usage,
            "prefix_digest": compute_prefix_digest(&sanitized),
            "request_cas": &request_cas,
            "wire_request_cas": &wire_request_cas,
        });

        let Some(engine) = self.engine.get().and_then(Weak::upgrade) else {
            return Err("telemetry engine is not bound".into());
        };
        let thread = engine
            .store()
            .get_thread(&record.ctx.thread_id)
            .await
            .map_err(|err| format!("read thread for telemetry: {err}"))?
            .ok_or_else(|| format!("thread {} not found for telemetry", record.ctx.thread_id))?;
        let correlation_id = record
            .ctx
            .correlation_id
            .clone()
            .unwrap_or_else(|| CorrelationId::from("corr_telemetry"));
        engine
            .commit_fact(AppendFactCommand {
                thread_id: record.ctx.thread_id.clone(),
                expected_thread_seq: thread.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id,
                idempotency_key: None,
                created_at_ms: self.clock.now_ms(),
                payload: Fact::ExtensionFact {
                    namespace: DEBUG_LLM_TRACE_NAMESPACE.into(),
                    ext_type: DEBUG_LLM_TRACE_EXT_TYPE.into(),
                    critical: false,
                    cas_refs,
                    data,
                },
            })
            .await
            .map_err(|err| format!("commit telemetry fact: {err}"))?;
        Ok(())
    }
}

#[async_trait]
impl TelemetrySink for LocalDebugTelemetrySink {
    fn sink_id(&self) -> &str {
        "local_debug"
    }

    async fn on_llm_call(&self, record: &LlmCallTraceRecord) {
        if let Err(err) = self.record_inner(record).await {
            tracing::warn!(
                sink = self.sink_id(),
                error = %err,
                "local debug telemetry skipped after failure"
            );
        }
    }
}

/// 投影器外层装饰器：先让内核投影器完成前缀锚点计算，再注入调用上下文。
pub struct TelemetryProjectorDecorator {
    inner: Arc<dyn ContextProjector>,
}

impl TelemetryProjectorDecorator {
    pub fn new(inner: Arc<dyn ContextProjector>) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl ContextProjector for TelemetryProjectorDecorator {
    async fn project(
        &self,
        thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
        facts: &[FactEnvelope],
        config: &HarnessConfigSnapshot,
        manifest: &ToolManifestSnapshot,
        meter: &ResourceMeter,
    ) -> Result<LlmRequest, CoreError> {
        // ~keep 必须先完成内层投影，确保 EpochPrefixAnchor 基于原始请求计算而不产生前缀漂移。
        let mut req = self
            .inner
            .project(thread, epoch, facts, config, manifest, meter)
            .await?;
        let step_index = facts
            .iter()
            .rev()
            .find_map(|envelope| match &envelope.payload {
                Fact::StepStarted { step_index, .. } => Some(*step_index),
                _ => None,
            })
            .unwrap_or(0);
        let ctx = LlmCallContext {
            thread_id: thread.thread_id.clone(),
            project_root: thread.project_root.clone(),
            epoch_id: epoch.epoch_id.clone(),
            correlation_id: thread.active_correlation_id.clone(),
            step_index,
            model_id: epoch.model_id.clone(),
            profile_name: config.profile_name.clone(),
            reasoning_effort: xylitol_providers::configured_reasoning_effort(config),
        };
        let value = serde_json::to_value(&ctx).map_err(|err| {
            CoreError::InvalidOperation(format!("serialize telemetry llm call context: {err}"))
        })?;
        req.provider_options
            .insert(INTERNAL_CALL_CTX_KEY.into(), value);
        Ok(req)
    }
}

/// Provider 装饰器：剥离内部上下文、统计重试次数并在返回前同步扇出遥测记录。
pub struct TelemetryProviderDecorator {
    inner: Arc<dyn ModelProvider>,
    clock: Arc<dyn Clock>,
    previewer: Option<WireRequestPreviewer>,
    sinks: Vec<Arc<dyn TelemetrySink>>,
    attempts: Mutex<HashMap<AttemptKey, u32>>,
}

impl TelemetryProviderDecorator {
    pub fn new(
        inner: Arc<dyn ModelProvider>,
        clock: Arc<dyn Clock>,
        previewer: Option<WireRequestPreviewer>,
        sinks: Vec<Arc<dyn TelemetrySink>>,
    ) -> Self {
        Self {
            inner,
            clock,
            previewer,
            sinks,
            attempts: Mutex::new(HashMap::new()),
        }
    }

    fn next_attempt(&self, ctx: &LlmCallContext) -> u32 {
        let key = (
            ctx.thread_id.clone(),
            ctx.correlation_id.clone(),
            ctx.step_index,
        );
        let mut attempts = self
            .attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if attempts.len() > 1024 {
            attempts.clear();
        }
        let entry = attempts.entry(key).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }
}

#[async_trait]
impl ModelProvider for TelemetryProviderDecorator {
    fn provider_id(&self) -> &str {
        self.inner.provider_id()
    }

    async fn complete(
        &self,
        mut req: LlmRequest,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        let raw_ctx = req.provider_options.remove(INTERNAL_CALL_CTX_KEY);
        let Some(raw_ctx) = raw_ctx else {
            return self.inner.complete(req, delta_tx, cancel).await;
        };
        if self.sinks.is_empty() {
            return self.inner.complete(req, delta_tx, cancel).await;
        }
        let ctx = match serde_json::from_value::<LlmCallContext>(raw_ctx) {
            Ok(ctx) => ctx,
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "invalid internal llm call context; telemetry skipped for this call"
                );
                return self.inner.complete(req, delta_tx, cancel).await;
            }
        };

        let attempt = self.next_attempt(&ctx);
        let started_at_ms = self.clock.now_ms();
        let started = Instant::now();
        let req_snapshot = sanitize_llm_request(&req);
        let wire_request = self
            .previewer
            .as_ref()
            .and_then(|preview| preview(&req_snapshot));
        let provider_id = self.inner.provider_id().to_owned();
        let result = self.inner.complete(req, delta_tx, cancel).await;
        let finished_at_ms = self.clock.now_ms();
        let duration_ms = started.elapsed().as_millis() as u64;
        let (response, error) = match &result {
            Ok(resp) => (
                Some(LlmResponseSummary {
                    model_id: resp.model_id.clone(),
                    assistant_text_len: resp.assistant_text.len(),
                    reasoning_len: resp.reasoning.as_deref().map_or(0, str::len),
                    tool_call_count: resp.tool_calls.len(),
                    usage: resp.usage.clone(),
                    finish_reason: resp.finish_reason.clone(),
                }),
                None,
            ),
            Err(err) => (None, Some(err.to_string())),
        };
        let record = LlmCallTraceRecord {
            ctx,
            attempt,
            provider_id,
            request: req_snapshot,
            wire_request,
            response,
            error,
            duration_ms,
            started_at_ms,
            finished_at_ms,
        };
        // ~keep 顺序同步提交，确保在 CoreEngine 提交 LlmCallCommitted 之前完成，避免并发 OCC 竞态。
        for sink in &self.sinks {
            sink.on_llm_call(&record).await;
        }
        result
    }
}
