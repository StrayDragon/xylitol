//! 压缩分叉执行器：复制当前请求前缀、只在尾部追加压缩指令，并在 Harness 边界执行工具门、
//! 预算、评审、审计与原子失败语义。默认策略 `xylitol.compaction.prefix_fork`。

use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::{
    LlmRequest, LlmResponse, ModelProvider, ProviderMessage, ProviderToolCall, SideEffectClass,
    TokenUsage, ToolDescriptor,
};

use crate::compaction::{
    CompactionAudit, CompactionAuditResponse, CompactionAuditReview, CompactionAuditRound,
    CompactionError, CompactionInput, CompactionOutput, CompactionPlan, CompactionReview,
    CompactionToolAdvice, CompactionToolDecision, CompactionToolPolicy, CompactionTrigger,
    DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS, DEFAULT_SUMMARY_TIMEOUT_SECONDS,
    MAX_EPHEMERAL_TOOL_RESULT_CHARS, MIN_SHRINK_PROOF_BEFORE_TOKENS, MIN_SUMMARY_OUTPUT_TOKENS,
    PrefixForkPolicy, SharedCompactionPolicy, build_compaction_tail_prompt, render_handoff,
};
use crate::manifest::canonical_json_bytes;
use crate::projector::estimate_request_tokens;

/// 临时只读工具结果，只进入本次压缩分叉，不写主线程事实。
#[derive(Debug, Clone)]
pub struct CompactionToolOutput {
    pub is_error: bool,
    pub content: String,
    pub exit_code: Option<i32>,
    /// 工具是否真正执行；仅在能力检查通过并调用后才为 true。
    pub executed: bool,
}

/// Harness 提供的临时只读工具执行运行时；实现方必须不写事实、不触发主线程审批链。
#[async_trait]
pub trait CompactionToolRuntime: Send + Sync {
    async fn execute(
        &self,
        thread_id: &str,
        tool_call_id: &str,
        wire_name: &str,
        arguments_json: &str,
        cancel: CancellationToken,
    ) -> Result<CompactionToolOutput, CompactionError>;
}

/// 共享临时工具运行时句柄。
pub type SharedCompactionToolRuntime = Arc<dyn CompactionToolRuntime>;

/// 声明式策略的首选执行器。
#[derive(Clone)]
pub struct CompactionRuntime {
    provider: Arc<dyn ModelProvider>,
    timeout: Duration,
    policy: SharedCompactionPolicy,
    tool_runtime: Option<SharedCompactionToolRuntime>,
}

/// 共享压缩执行器句柄。
pub type SharedCompactionRuntime = Arc<CompactionRuntime>;

impl CompactionRuntime {
    /// 构造默认启用前缀保持策略的执行器。
    pub fn new(provider: Arc<dyn ModelProvider>) -> Self {
        Self::with_policy(provider, Arc::new(PrefixForkPolicy))
    }

    /// 使用指定策略插件构造执行器。
    pub fn with_policy(provider: Arc<dyn ModelProvider>, policy: SharedCompactionPolicy) -> Self {
        Self {
            provider,
            timeout: Duration::from_secs(DEFAULT_SUMMARY_TIMEOUT_SECONDS),
            policy,
            tool_runtime: None,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_tool_runtime(mut self, tool_runtime: SharedCompactionToolRuntime) -> Self {
        self.tool_runtime = Some(tool_runtime);
        self
    }

    pub fn policy(&self) -> &SharedCompactionPolicy {
        &self.policy
    }

    /// 让策略插件返回声明式计划；计划只影响本次执行，不直接写事实。
    pub async fn plan(
        &self,
        trigger: CompactionTrigger,
        source_model_id: &str,
        context_window_tokens: u64,
        config: &crate::compaction::CompactionPolicyConfig,
    ) -> Result<CompactionPlan, CompactionError> {
        let context = crate::compaction::CompactionPlanningContext {
            trigger,
            source_model_id: source_model_id.to_owned(),
            context_window_tokens,
            config: config.clone(),
        };
        self.policy.plan(&context).await
    }

    /// 按已生成的计划执行前缀保持压缩分叉。成功才返回交接正文；失败不产生任何事实。
    pub async fn compact(
        &self,
        input: CompactionInput,
        plan: &CompactionPlan,
        cancel: CancellationToken,
    ) -> Result<CompactionOutput, CompactionError> {
        if input.prefix_request.messages.is_empty()
            && input.recent_turns.is_empty()
            && input.anchors_markdown.trim().is_empty()
        {
            return Err(CompactionError::EmptySource);
        }

        let source_model_id = input.prefix_request.fingerprint.model_id.clone();
        let summary_model = plan
            .summary_model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(&source_model_id)
            .to_owned();
        let prefix_preserved = summary_model == source_model_id;
        let prefix_hash = compaction_prefix_hash(&input.prefix_request);
        let config_hash = compaction_config_hash(plan)?;
        let tokens_before_estimate = estimate_request_tokens(&input.prefix_request);
        // ~keep 收缩证明按可变上下文（system 与消息，不含两侧不变的工具目录）判断规模，
        // 成本展示与 ratio 统一计入完整请求；工具定义在压缩前后保持同一份。
        let variable_tokens_before = tokens_before_estimate
            .saturating_sub(estimate_tools_tokens(&input.prefix_request.tools));

        let prefix_message_count = input.prefix_request.messages.len();
        let mut request = input.prefix_request.clone();
        if !prefix_preserved {
            // ~keep 显式独立摘要模型作为策略选项：该路由无法复用原模型的 KV 前缀，审计中如实标记。
            request.fingerprint.model_id = summary_model.clone();
        }
        request.messages.push(ProviderMessage::User {
            content: build_compaction_tail_prompt(&input, plan),
            attachments: vec![],
        });
        // ~keep 前缀边界只保护原始消息；尾部压缩指令与临时工具结果可以继续追加。
        if prefix_message_count > 0 {
            request.immutable_prefix_messages = Some(prefix_message_count);
        }

        let initial_output_cap = effective_summary_output_tokens(
            plan.max_output_tokens,
            input.context_window_tokens,
            estimate_request_tokens(&request),
        )?;
        request.max_output_tokens = Some(initial_output_cap);
        let initial_request = request.clone();

        let mut rounds: Vec<CompactionAuditRound> = Vec::new();
        let mut total_usage = TokenUsage::default();
        let mut requested_calls: u32 = 0;
        let mut tool_rounds_used: u32 = 0;
        let mut review_retries_used: u32 = 0;
        let mut round_number: u32 = 0;
        let max_model_calls = 1u32
            .saturating_add(plan.max_tool_rounds)
            .saturating_add(plan.max_review_retries);
        let response = loop {
            if round_number >= max_model_calls {
                return Err(CompactionError::ToolLoopExceeded {
                    rounds: tool_rounds_used.max(plan.max_tool_rounds),
                    calls: requested_calls.max(plan.max_tool_calls),
                });
            }
            let current_estimate = estimate_request_tokens(&request);
            let output_cap = effective_summary_output_tokens(
                plan.max_output_tokens,
                input.context_window_tokens,
                current_estimate,
            )?;
            request.max_output_tokens = Some(output_cap);
            let response = self.complete_with_timeout(request.clone(), &cancel).await?;
            round_number = round_number.saturating_add(1);
            add_usage(&mut total_usage, &response.usage);
            let response_audit = audit_response(self.provider.provider_id(), &response);

            if !response.tool_calls.is_empty() {
                let call_count = u32::try_from(response.tool_calls.len()).unwrap_or(u32::MAX);
                let next_requested = requested_calls.saturating_add(call_count);
                if tool_rounds_used >= plan.max_tool_rounds || next_requested > plan.max_tool_calls
                {
                    return Err(CompactionError::ToolLoopExceeded {
                        rounds: tool_rounds_used,
                        calls: next_requested,
                    });
                }
                requested_calls = next_requested;
                tool_rounds_used = tool_rounds_used.saturating_add(1);
                request.messages.push(ProviderMessage::Assistant {
                    content: response.assistant_text.clone(),
                    tool_calls: response.tool_calls.clone(),
                });
                let mut decisions = Vec::with_capacity(response.tool_calls.len());
                let descriptors = request.tools.clone();
                for call in &response.tool_calls {
                    let descriptor = descriptors
                        .iter()
                        .find(|descriptor| descriptor.wire_name == call.wire_name);
                    let outcome = self
                        .gate_and_run_tool(&input, plan, call, descriptor, round_number, &cancel)
                        .await?;
                    decisions.push(outcome.decision);
                    request.messages.push(ProviderMessage::ToolResult {
                        tool_call_id: call.tool_call_id.clone(),
                        wire_name: call.wire_name.clone(),
                        is_error: outcome.is_error,
                        content: outcome.result_content,
                    });
                }
                rounds.push(CompactionAuditRound {
                    round: round_number,
                    request_max_output_tokens: request.max_output_tokens,
                    response: response_audit,
                    tool_decisions: decisions,
                    review: None,
                });
                continue;
            }

            let summary = response.assistant_text.trim().to_owned();
            if summary.is_empty() {
                return Err(CompactionError::EmptySummary);
            }
            let handoff_preview = render_handoff(&input, &summary);
            match self
                .policy
                .review_result(plan, &summary, &handoff_preview)
                .await?
            {
                CompactionReview::Accept => {
                    rounds.push(CompactionAuditRound {
                        round: round_number,
                        request_max_output_tokens: request.max_output_tokens,
                        response: response_audit,
                        tool_decisions: Vec::new(),
                        review: Some(CompactionAuditReview {
                            decision: "accept".into(),
                            detail: None,
                        }),
                    });
                    break response;
                }
                CompactionReview::Reject(reason) => {
                    return Err(CompactionError::Rejected(reason));
                }
                CompactionReview::Retry(reason) => {
                    if review_retries_used >= plan.max_review_retries {
                        return Err(CompactionError::Rejected(reason));
                    }
                    review_retries_used = review_retries_used.saturating_add(1);
                    rounds.push(CompactionAuditRound {
                        round: round_number,
                        request_max_output_tokens: request.max_output_tokens,
                        response: response_audit,
                        tool_decisions: Vec::new(),
                        review: Some(CompactionAuditReview {
                            decision: "retry".into(),
                            detail: Some(reason.clone()),
                        }),
                    });
                    request.messages.push(ProviderMessage::Assistant {
                        content: response.assistant_text.clone(),
                        tool_calls: Vec::new(),
                    });
                    request.messages.push(ProviderMessage::User {
                        content: format!(
                            "The compaction policy rejected that summary and requested a revision: {reason}\nReturn a corrected handoff summary only."
                        ),
                        attachments: vec![],
                    });
                }
            }
        };
        let summary = response.assistant_text.trim().to_owned();
        let handoff_text = render_handoff(&input, &summary);
        let tokens_after_estimate = estimate_post_compaction_request_tokens(
            &input.prefix_request,
            &handoff_text,
            &input.next_rehydration_markdown,
        );
        let shrink_proof_applicable = variable_tokens_before >= MIN_SHRINK_PROOF_BEFORE_TOKENS;
        let shrink_proof =
            !shrink_proof_applicable || tokens_after_estimate < tokens_before_estimate;
        if !shrink_proof {
            return Err(CompactionError::NotShrinking {
                before: tokens_before_estimate,
                after: tokens_after_estimate,
            });
        }
        let ratio = if tokens_before_estimate == 0 {
            0.0
        } else {
            tokens_after_estimate as f64 / tokens_before_estimate as f64
        };

        let tool_calls_denied = rounds
            .iter()
            .flat_map(|round| &round.tool_decisions)
            .filter(|decision| decision.decision.starts_with("denied"))
            .count() as u32;
        let tool_calls_executed = rounds
            .iter()
            .flat_map(|round| &round.tool_decisions)
            .filter(|decision| {
                decision.decision == "executed" || decision.decision == "execution_error"
            })
            .count() as u32;

        let audit = CompactionAudit {
            plugin_id: plan.policy_id.clone(),
            plugin_version: plan.policy_version.clone(),
            config_hash,
            prefix_hash,
            prefix_preserved,
            trigger: plan.trigger,
            tool_policy: plan.tool_policy.clone(),
            model_id: summary_model,
            source_model_id,
            provider_id: self.provider.provider_id().to_owned(),
            source_thread_id: input.source_thread_id.clone(),
            source_epoch_id: input.source_epoch_id.clone(),
            source_seq_start: input.source_seq_start,
            source_seq_end: input.source_seq_end,
            retained_user_turns: input.recent_turns.len(),
            instructions: input.instructions.clone(),
            request: initial_request,
            response: audit_response(self.provider.provider_id(), &response),
            rounds,
            total_usage: total_usage.clone(),
            tool_calls_requested: requested_calls,
            tool_calls_denied,
            tool_calls_executed,
            tool_rounds: tool_rounds_used,
            review_retries: review_retries_used,
            tokens_before_estimate,
            tokens_after_estimate,
            approximate_ratio: ratio,
            approximate: true,
            shrink_proof,
            shrink_proof_applicable,
            guarantees: vec![
                "摘要请求保留当前 [[ContextEpoch]] 的 system_blocks、tools、消息前缀、模型路由与指纹，只在尾部追加压缩指令；前缀哈希与实际缓存用量写入审计".into(),
                "压缩模式下的工具调用只由 Harness 工具门最终裁决；默认拒绝全部工具，默认策略不产生主线程 ToolCallPlanned/ToolCallCompleted 事实或文件副作用".into(),
                "旧 [[ContextEpoch]] 事实只做遮蔽，原始事实与交接正文写入账本与 CAS".into(),
                "ContextEpochCompacted 与 ContextEpochOpened 在同一事务提交；摘要调用失败时不写入任何事实，当前 [[ContextEpoch]] 保持不变，可安全重试".into(),
                "达到收缩证明规模的上下文，新纪元请求估算 token（交接正文、固定交接头、重水化上下文、保留系统与工具目录、续跑提示）严格小于压缩前完整请求估算值，否则拒绝切换纪元；极小可变上下文按免检处理".into(),
                "前缀保持不保证厂商一定命中缓存；缓存读、缓存写与未缓存输入以 Provider 返回的 usage 为准，压缩后新纪元首次主调用仍会建立新的前缀缓存".into(),
            ],
        };

        self.policy.on_accept(plan, &audit).await;

        Ok(CompactionOutput {
            handoff_text,
            summary_text: summary,
            tokens_before_estimate,
            tokens_after_estimate,
            ratio,
            retained_user_turns: input.recent_turns.len(),
            usage: total_usage,
            audit,
        })
    }

    async fn complete_with_timeout(
        &self,
        request: LlmRequest,
        cancel: &CancellationToken,
    ) -> Result<LlmResponse, CompactionError> {
        let (delta_tx, mut delta_rx) = mpsc::channel(16);
        let drain = tokio::spawn(async move { while delta_rx.recv().await.is_some() {} });
        let call_cancel = CancellationToken::new();
        let call = self
            .provider
            .complete(request, delta_tx, call_cancel.clone());
        let response = tokio::select! {
            _ = cancel.cancelled() => {
                call_cancel.cancel();
                drain.abort();
                return Err(CompactionError::Cancelled);
            }
            _ = tokio::time::sleep(self.timeout) => {
                call_cancel.cancel();
                drain.abort();
                return Err(CompactionError::Timeout { seconds: self.timeout.as_secs() });
            }
            result = call => result,
        };
        drain.abort();
        response.map_err(CompactionError::from)
    }

    async fn gate_and_run_tool(
        &self,
        input: &CompactionInput,
        plan: &CompactionPlan,
        call: &ProviderToolCall,
        descriptor: Option<&ToolDescriptor>,
        round: u32,
        cancel: &CancellationToken,
    ) -> Result<GateOutcome, CompactionError> {
        let advice = self.policy.advise_tool_call(plan, call, descriptor).await?;
        let side_effect = descriptor.map(|descriptor| descriptor.side_effect);
        let plan_allows = match &plan.tool_policy {
            CompactionToolPolicy::DenyAll => false,
            CompactionToolPolicy::ReadOnly => {
                matches!(side_effect, Some(SideEffectClass::ReadOnly))
            }
            CompactionToolPolicy::ReadOnlyAllowlist { wire_names } => {
                matches!(side_effect, Some(SideEffectClass::ReadOnly))
                    && wire_names.iter().any(|name| name == &call.wire_name)
            }
        };
        let deny_by_plugin = matches!(advice, CompactionToolAdvice::Deny);
        if !plan_allows || deny_by_plugin {
            let (decision, code) = if !plan_allows {
                ("denied_by_policy", "compaction_mode_tool_unavailable")
            } else {
                ("denied_by_policy_plugin", "compaction_tool_denied")
            };
            let message = if !plan_allows {
                format!(
                    "Tool `{}` is unavailable in compaction mode under policy `{}`. Do not call tools; continue with the handoff summary only.",
                    call.wire_name,
                    plan.tool_policy.label()
                )
            } else {
                format!(
                    "The compaction policy plugin denied tool `{}` in compaction mode. Continue with the handoff summary only.",
                    call.wire_name
                )
            };
            let content = serde_json::to_string(&serde_json::json!({
                "error": {
                    "code": code,
                    "message": message,
                    "tool": call.wire_name,
                    "compaction_mode": true,
                    "policy": plan.tool_policy.label(),
                }
            }))
            .unwrap_or_else(|_| message.clone());
            return Ok(GateOutcome {
                decision: CompactionToolDecision {
                    round,
                    tool_call_id: call.tool_call_id.as_str().to_owned(),
                    wire_name: call.wire_name.clone(),
                    side_effect,
                    decision: decision.into(),
                    code: Some(code.into()),
                    error: Some(message),
                },
                result_content: content,
                is_error: true,
            });
        }

        let Some(tool_runtime) = &self.tool_runtime else {
            let message = format!(
                "Tool `{}` was admitted by compaction policy `{}` but no ephemeral read-only tool runtime is attached to this executor; the call was denied and no tool executed.",
                call.wire_name,
                plan.tool_policy.label()
            );
            let content = serde_json::to_string(&serde_json::json!({
                "error": {
                    "code": "compaction_tool_runtime_unavailable",
                    "message": message,
                    "tool": call.wire_name,
                    "compaction_mode": true,
                }
            }))
            .unwrap_or_else(|_| message.clone());
            return Ok(GateOutcome {
                decision: CompactionToolDecision {
                    round,
                    tool_call_id: call.tool_call_id.as_str().to_owned(),
                    wire_name: call.wire_name.clone(),
                    side_effect,
                    decision: "denied_by_runtime".into(),
                    code: Some("compaction_tool_runtime_unavailable".into()),
                    error: Some(message),
                },
                result_content: content,
                is_error: true,
            });
        };

        let tool_cancel = cancel.child_token();
        let tool_future = tool_runtime.execute(
            &input.source_thread_id,
            call.tool_call_id.as_str(),
            &call.wire_name,
            &call.arguments_json,
            tool_cancel.clone(),
        );
        let tool_result = tokio::select! {
            _ = cancel.cancelled() => {
                tool_cancel.cancel();
                return Err(CompactionError::Cancelled);
            }
            _ = tokio::time::sleep(self.timeout) => {
                tool_cancel.cancel();
                return Err(CompactionError::Timeout { seconds: self.timeout.as_secs() });
            }
            result = tool_future => result,
        };
        match tool_result {
            Ok(output) => {
                let content = truncate_tool_result(&output.content);
                if !output.executed {
                    return Ok(GateOutcome {
                        decision: CompactionToolDecision {
                            round,
                            tool_call_id: call.tool_call_id.as_str().to_owned(),
                            wire_name: call.wire_name.clone(),
                            side_effect,
                            decision: "denied_by_runtime".into(),
                            code: Some("compaction_tool_not_ephemeral_safe".into()),
                            error: Some(content.clone()),
                        },
                        result_content: content,
                        is_error: true,
                    });
                }
                let (decision, code, error) = if output.is_error {
                    (
                        "execution_error",
                        Some("compaction_tool_execution_failed".to_owned()),
                        Some(content.clone()),
                    )
                } else {
                    ("executed", None, None)
                };
                Ok(GateOutcome {
                    decision: CompactionToolDecision {
                        round,
                        tool_call_id: call.tool_call_id.as_str().to_owned(),
                        wire_name: call.wire_name.clone(),
                        side_effect,
                        decision: decision.into(),
                        code,
                        error,
                    },
                    result_content: content,
                    is_error: output.is_error,
                })
            }
            Err(CompactionError::Cancelled) => Err(CompactionError::Cancelled),
            Err(error) => {
                let message = error.to_string();
                let content = serde_json::to_string(&serde_json::json!({
                    "error": {
                        "code": "compaction_ephemeral_tool_failed",
                        "message": message,
                        "tool": call.wire_name,
                        "compaction_mode": true,
                    }
                }))
                .unwrap_or_else(|_| message.clone());
                Ok(GateOutcome {
                    decision: CompactionToolDecision {
                        round,
                        tool_call_id: call.tool_call_id.as_str().to_owned(),
                        wire_name: call.wire_name.clone(),
                        side_effect,
                        decision: "execution_error".into(),
                        code: Some("compaction_ephemeral_tool_failed".into()),
                        error: Some(message),
                    },
                    result_content: content,
                    is_error: true,
                })
            }
        }
    }
}

struct GateOutcome {
    decision: CompactionToolDecision,
    result_content: String,
    is_error: bool,
}

fn truncate_tool_result(content: &str) -> String {
    let count = content.chars().count();
    if count <= MAX_EPHEMERAL_TOOL_RESULT_CHARS {
        return content.to_owned();
    }
    let head: String = content
        .chars()
        .take(MAX_EPHEMERAL_TOOL_RESULT_CHARS)
        .collect();
    format!("{head}\n...[ephemeral tool result truncated]...")
}

fn audit_response(provider_id: &str, response: &LlmResponse) -> CompactionAuditResponse {
    CompactionAuditResponse {
        model_id: response.model_id.clone(),
        provider_id: provider_id.to_owned(),
        assistant_text: response.assistant_text.clone(),
        reasoning: response.reasoning.clone(),
        tool_calls: response.tool_calls.len(),
        usage: response.usage.clone(),
        finish_reason: response.finish_reason.clone(),
    }
}

fn add_usage(total: &mut TokenUsage, usage: &TokenUsage) {
    total.input_tokens = total.input_tokens.saturating_add(usage.input_tokens);
    total.output_tokens = total.output_tokens.saturating_add(usage.output_tokens);
    total.cache_read_tokens = total
        .cache_read_tokens
        .saturating_add(usage.cache_read_tokens);
    total.cache_write_tokens = total
        .cache_write_tokens
        .saturating_add(usage.cache_write_tokens);
    total.cost_micros = total.cost_micros.saturating_add(usage.cost_micros);
}

fn effective_summary_output_tokens(
    configured: u32,
    context_window_tokens: u64,
    input_tokens_estimate: u64,
) -> Result<u32, CompactionError> {
    let available_u64 = context_window_tokens.saturating_sub(input_tokens_estimate);
    let available = u32::try_from(available_u64).unwrap_or(u32::MAX);
    let chosen = configured
        .min(DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS)
        .min(available);
    if chosen < MIN_SUMMARY_OUTPUT_TOKENS {
        return Err(CompactionError::SummaryTooLarge {
            available,
            minimum: MIN_SUMMARY_OUTPUT_TOKENS,
        });
    }
    Ok(chosen)
}

fn estimate_tools_tokens(tools: &[ToolDescriptor]) -> u64 {
    let chars: usize = tools
        .iter()
        .map(|tool| tool.wire_name.len() + tool.description.chars().count())
        .sum();
    (chars as u64).div_ceil(3)
}

fn estimate_post_compaction_request_tokens(
    prefix: &LlmRequest,
    handoff_text: &str,
    next_rehydration_markdown: &str,
) -> u64 {
    let mut chars = "## Compacted Handoff\n".len() + handoff_text.chars().count();
    if !next_rehydration_markdown.trim().is_empty() {
        chars += 2 + next_rehydration_markdown.chars().count();
    }
    for block in &prefix.system_blocks {
        if !block.contains("## Compacted Handoff") {
            chars += block.chars().count();
        }
    }
    for tool in &prefix.tools {
        chars += tool.wire_name.len() + tool.description.chars().count();
    }
    // ~keep 新纪元尚无新用户消息时投影器总会补一条续跑提示，立即续跑请求始终包含该基线。
    chars += "Continue based on the compacted context handoff above.".len();
    (chars as u64).div_ceil(3).max(1)
}

/// 规范化前缀哈希：覆盖路由/清单指纹、system、tools、旧消息、厂商选项与采样温度。
pub fn compaction_prefix_hash(req: &LlmRequest) -> String {
    let payload = serde_json::json!({
        "fingerprint": &req.fingerprint,
        "system_blocks": &req.system_blocks,
        "tools": &req.tools,
        "messages": &req.messages,
        "provider_options": &req.provider_options,
        "temperature": req.temperature,
    });
    let bytes = canonical_json_bytes(&payload);
    blake3::hash(&bytes).to_hex().to_string()
}

fn compaction_config_hash(plan: &CompactionPlan) -> Result<String, CompactionError> {
    let value = serde_json::to_value(plan)
        .map_err(|error| CompactionError::Policy(format!("serialize compaction plan: {error}")))?;
    let bytes = canonical_json_bytes(&value);
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

/// 默认执行器和策略的组合入口；宿主与自动窗口守卫均可共享同一策略实现。
pub fn shared_compaction_runtime(
    provider: Arc<dyn ModelProvider>,
    policy: SharedCompactionPolicy,
    tool_runtime: Option<SharedCompactionToolRuntime>,
) -> Arc<CompactionRuntime> {
    let mut runtime = CompactionRuntime::with_policy(provider, policy);
    if let Some(tool_runtime) = tool_runtime {
        runtime = runtime.with_tool_runtime(tool_runtime);
    }
    Arc::new(runtime)
}

/// 供测试与宿主共用的默认策略 ID 校验。
pub fn default_policy_id() -> &'static str {
    crate::compaction::COMPACTION_POLICY_ID
}

/// 默认策略类型导出辅助（保持与其他模块一致的显式引用）。
pub fn default_policy() -> SharedCompactionPolicy {
    Arc::new(PrefixForkPolicy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_identity_is_prefix_fork() {
        assert_eq!(default_policy_id(), "xylitol.compaction.prefix_fork");
    }
}
