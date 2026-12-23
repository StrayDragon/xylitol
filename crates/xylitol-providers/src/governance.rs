//! 轻量推理模型治理套件：按 Profile 开关启用的升档、熔断与可选提示词编译扩展。

use crate::catalog::ModelCatalog;
use crate::config::{EffortEscalatorConfig, GovernanceConfig, ReasoningBreakerConfig};
use crate::projector::estimate_request_tokens;
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::*;

/// 纯函数推理档位路由：扫描当前轮次尾部失败，输出升档后的 `provider_options` 并返回是否升档。
pub fn apply_effort_escalation(
    cfg: &EffortEscalatorConfig,
    facts: &[FactEnvelope],
    provider_options: &mut BTreeMap<String, serde_json::Value>,
) -> bool {
    let Some(turn_start) = facts
        .iter()
        .rposition(|fact| matches!(fact.payload, Fact::UserInputAccepted { .. }))
    else {
        set_effort(provider_options, &cfg.base_effort);
        return false;
    };
    let current_turn = &facts[turn_start..];
    let hook_failed = cfg.escalate_on_hook_failure
        && current_turn.iter().any(|fact| {
            matches!(
                &fact.payload,
                Fact::ExtensionFact {
                    namespace,
                    data,
                    ..
                } if namespace == "hook"
                    && data.get("succeeded").and_then(|v| v.as_bool()) == Some(false)
            )
        });
    let consecutive_errors = tail_consecutive_tool_errors(current_turn);
    let escalated = hook_failed || consecutive_errors >= cfg.consecutive_tool_errors.max(1);
    let effort = if escalated {
        &cfg.escalated_effort
    } else {
        &cfg.base_effort
    };
    set_effort(provider_options, effort);
    escalated
}

fn tail_consecutive_tool_errors(facts: &[FactEnvelope]) -> u32 {
    let mut count = 0u32;
    for fact in facts.iter().rev() {
        match &fact.payload {
            Fact::ToolCallCompleted { is_error, .. } => {
                if *is_error {
                    count = count.saturating_add(1);
                } else {
                    break;
                }
            }
            Fact::ToolCallAborted { .. } => {
                count = count.saturating_add(1);
            }
            // ~keep 账面编排事实不打断工具结果尾部连续性，只观察真实的工具结局。
            Fact::StepCompleted { .. }
            | Fact::StepStarted { .. }
            | Fact::LlmCallCommitted { .. }
            | Fact::ToolCallPlanned { .. }
            | Fact::DecisionRequested { .. }
            | Fact::DecisionResolved { .. }
            | Fact::ExtensionFact { .. } => {}
            _ => break,
        }
    }
    count
}

fn set_effort(provider_options: &mut BTreeMap<String, serde_json::Value>, effort: &str) {
    let openai = provider_options
        .entry("openai".into())
        .or_insert_with(|| serde_json::json!({}));
    if !openai.is_object() {
        *openai = serde_json::json!({});
    }
    let openai_obj = openai.as_object_mut().expect("openai options object");
    let reasoning = openai_obj
        .entry("reasoning")
        .or_insert_with(|| serde_json::json!({}));
    if !reasoning.is_object() {
        *reasoning = serde_json::json!({});
    }
    reasoning
        .as_object_mut()
        .expect("reasoning options object")
        .insert(
            "effort".into(),
            serde_json::Value::String(effort.to_owned()),
        );

    let anthropic = provider_options
        .entry("anthropic".into())
        .or_insert_with(|| serde_json::json!({}));
    if !anthropic.is_object() {
        *anthropic = serde_json::json!({});
    }
    let anthropic_obj = anthropic.as_object_mut().expect("anthropic options object");
    let output_config = anthropic_obj
        .entry("output_config")
        .or_insert_with(|| serde_json::json!({}));
    if !output_config.is_object() {
        *output_config = serde_json::json!({});
    }
    output_config
        .as_object_mut()
        .expect("output_config object")
        .insert(
            "effort".into(),
            serde_json::Value::String(effort.to_owned()),
        );
}

/// 熔断触发时追加的临时收敛指令标签（仅内存请求，不落盘）。
pub const CONVERGENCE_INSTRUCTION_LABEL: &str = "convergence_instruction";

/// 包装底层 `ModelProvider` 的推理熔断装饰器：旁路观察流式增量，死循环时取消初采并做一次降档补采。
pub struct ReasoningBreakerProvider {
    inner: Arc<dyn ModelProvider>,
    catalog: Arc<ModelCatalog>,
}

impl ReasoningBreakerProvider {
    /// 以底层模型提供方与计费目录构造推理熔断装饰器。
    pub fn new(inner: Arc<dyn ModelProvider>, catalog: Arc<ModelCatalog>) -> Self {
        Self { inner, catalog }
    }

    fn estimate_interrupted_usage(
        &self,
        req: &LlmRequest,
        reasoning_chars: usize,
        assistant_chars: usize,
    ) -> TokenUsage {
        let mut usage = TokenUsage {
            input_tokens: estimate_request_tokens(req),
            output_tokens: ((reasoning_chars + assistant_chars) as u64).div_ceil(3),
            ..Default::default()
        };
        usage.cost_micros = self
            .catalog
            .estimate_cost_micros(&req.fingerprint.model_id, &usage);
        usage
    }

    async fn converge(
        &self,
        req: LlmRequest,
        config: ReasoningBreakerConfig,
        initial_usage: TokenUsage,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        let converge_req = build_convergence_request(req.clone(), &config);
        match self
            .inner
            .complete(converge_req, delta_tx, cancel.clone())
            .await
        {
            Ok(mut resp) => {
                resp.usage = merge_usage(&initial_usage, &resp.usage);
                Ok(resp)
            }
            Err(ProviderError::Cancelled) if cancel.is_cancelled() => {
                Err(ProviderError::Cancelled)
            }
            Err(_) => Ok(LlmResponse {
                model_id: req.fingerprint.model_id.clone(),
                assistant_text:
                    "Reasoning did not converge. I stopped the unproductive loop; please restate or narrow the task."
                        .into(),
                reasoning: None,
                tool_calls: vec![],
                usage: initial_usage,
                finish_reason: FinishReason::Stop,
            }),
        }
    }
}

#[async_trait]
impl ModelProvider for ReasoningBreakerProvider {
    fn provider_id(&self) -> &str {
        "reasoning_breaker"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        let governance = governance_from_request(&req)?;
        let Some(config) = governance.reasoning_breaker else {
            return self.inner.complete(req, delta_tx, cancel).await;
        };
        if !config.enabled {
            return self.inner.complete(req, delta_tx, cancel).await;
        }
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }

        let inner_cancel = cancel.child_token();
        let (observe_tx, mut observe_rx) = mpsc::channel::<EphemeralDelta>(512);
        let inner_fut = self
            .inner
            .complete(req.clone(), observe_tx, inner_cancel.clone());
        tokio::pin!(inner_fut);

        let mut state = LoopState {
            config,
            reasoning: String::new(),
            has_assistant_output: false,
        };
        let mut reasoning_chars = 0usize;
        let mut assistant_chars = 0usize;
        let mut triggered = false;
        let mut observer_open = true;
        let mut result: Option<Result<LlmResponse, ProviderError>> = None;

        loop {
            if cancel.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                maybe_delta = observe_rx.recv(), if result.is_none() && observer_open => {
                    match maybe_delta {
                        Some(delta) => {
                            observe_delta(
                                &delta,
                                &mut state,
                                &mut reasoning_chars,
                                &mut assistant_chars,
                            );
                            if !triggered {
                                let _ = delta_tx.try_send(delta);
                                if state.should_break() {
                                    triggered = true;
                                    inner_cancel.cancel();
                                }
                            }
                        }
                        None => observer_open = false,
                    }
                }
                inner = &mut inner_fut, if result.is_none() => {
                    result = Some(inner);
                }
            }
            if let Some(finished) = result.take() {
                while let Ok(delta) = observe_rx.try_recv() {
                    observe_delta(
                        &delta,
                        &mut state,
                        &mut reasoning_chars,
                        &mut assistant_chars,
                    );
                    if !triggered {
                        let _ = delta_tx.try_send(delta);
                    }
                }
                if !triggered {
                    return finished;
                }
                if cancel.is_cancelled() {
                    return Err(ProviderError::Cancelled);
                }
                let initial_usage = match finished {
                    Ok(resp) => resp.usage,
                    Err(_) => {
                        self.estimate_interrupted_usage(&req, reasoning_chars, assistant_chars)
                    }
                };
                return self
                    .converge(req, state.config.clone(), initial_usage, delta_tx, cancel)
                    .await;
            }
        }
    }
}

struct LoopState {
    config: ReasoningBreakerConfig,
    reasoning: String,
    has_assistant_output: bool,
}

impl LoopState {
    fn should_break(&self) -> bool {
        if self.has_assistant_output {
            return false;
        }
        let chars = self.reasoning.chars().count();
        if chars == 0 {
            return false;
        }
        if self.config.max_reasoning_chars_without_output > 0
            && chars >= self.config.max_reasoning_chars_without_output
        {
            return true;
        }
        let lower = self.reasoning.to_lowercase();
        let markers = [
            "wait,",
            "actually,",
            "let me double-check",
            "let me re-check",
            "hold on",
            "等等",
            "再确认一下",
        ];
        let reflection_count: usize = markers
            .iter()
            .map(|marker| lower.matches(marker).count())
            .sum();
        if self.config.max_reflection_markers > 0
            && reflection_count >= self.config.max_reflection_markers
        {
            return true;
        }
        if self.config.repeat_window_chars > 0 && self.config.repeat_threshold > 1 {
            let normalized: String = self
                .reasoning
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let normalized_chars = normalized.chars().count();
            let window_chars = self.config.repeat_window_chars;
            if normalized_chars >= window_chars * self.config.repeat_threshold {
                let start_char = normalized_chars - window_chars;
                let byte_start = normalized
                    .char_indices()
                    .nth(start_char)
                    .map_or(normalized.len(), |(index, _)| index);
                let window = &normalized[byte_start..];
                if normalized.match_indices(window).count() >= self.config.repeat_threshold {
                    return true;
                }
            }
        }
        false
    }
}

fn observe_delta(
    delta: &EphemeralDelta,
    state: &mut LoopState,
    reasoning_chars: &mut usize,
    assistant_chars: &mut usize,
) {
    match delta {
        EphemeralDelta::ReasoningDelta { delta, .. } => {
            *reasoning_chars += delta.chars().count();
            state.reasoning.push_str(delta);
        }
        EphemeralDelta::AssistantTextDelta { delta, .. } => {
            if !delta.is_empty() {
                *assistant_chars += delta.chars().count();
                state.has_assistant_output = true;
            }
        }
        _ => {}
    }
}

fn governance_from_request(req: &LlmRequest) -> Result<GovernanceConfig, ProviderError> {
    let Some(value) = req
        .provider_options
        .get("xylitol")
        .and_then(|options| options.get("governance"))
    else {
        return Ok(GovernanceConfig::default());
    };
    serde_json::from_value(value.clone())
        .map_err(|err| ProviderError::Fatal(format!("invalid governance provider_options: {err}")))
}

fn build_convergence_request(mut req: LlmRequest, config: &ReasoningBreakerConfig) -> LlmRequest {
    req.max_output_tokens = Some(config.convergence_max_output_tokens);
    set_effort(&mut req.provider_options, "none");
    if let Some(anthropic) = req
        .provider_options
        .get_mut("anthropic")
        .and_then(|value| value.as_object_mut())
    {
        anthropic.remove("thinking");
    }
    req.messages.push(ProviderMessage::ReadOnlyHistoricalFact {
        label: CONVERGENCE_INSTRUCTION_LABEL.into(),
        body: "Stop deliberating. Provide the concise final answer or next concrete action now."
            .into(),
    });
    req
}

fn merge_usage(initial: &TokenUsage, converge: &TokenUsage) -> TokenUsage {
    TokenUsage {
        input_tokens: initial.input_tokens.saturating_add(converge.input_tokens),
        output_tokens: initial.output_tokens.saturating_add(converge.output_tokens),
        cache_read_tokens: initial
            .cache_read_tokens
            .saturating_add(converge.cache_read_tokens),
        cache_write_tokens: initial
            .cache_write_tokens
            .saturating_add(converge.cache_write_tokens),
        cost_micros: initial.cost_micros.saturating_add(converge.cost_micros),
    }
}

/// 可选提示词编译产物（仅作为 `context.delta` 增量落盘，不改写原始用户输入事实）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompiledPrompt {
    pub rendered_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// 可选提示词编译扩展点（默认关闭，零 RTT）。
#[async_trait]
pub trait PromptCompiler: Send + Sync {
    async fn compile(
        &self,
        thread: &ThreadProjection,
        user_input: &str,
        config: &HarnessConfigSnapshot,
    ) -> Result<CompiledPrompt, ProviderError>;
}
