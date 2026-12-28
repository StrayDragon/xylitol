//! 压缩策略评估基础：脚本化 warm-prefix Provider、声明式策略变体与统一指标报告，
//! 让默认 fork、静默工具门、只读 allowlist、独立摘要模型与 Provider 原生压缩可复现比较。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::{
    EphemeralDelta, FinishReason, LlmRequest, LlmResponse, ModelProvider, ProviderError,
    ProviderMessage, ProviderToolCall, TokenUsage, ToolCallId,
};

use crate::compaction::{
    CompactionError, CompactionInput, CompactionOutput, CompactionPolicyConfig, CompactionTrigger,
    RetainedUserTurn, estimate_text_tokens,
};
use crate::compaction_runtime::{
    CompactionRuntime, CompactionToolOutput, CompactionToolRuntime, SharedCompactionToolRuntime,
    compaction_prefix_hash,
};
use crate::projector::{estimate_request_tokens, has_provider_native_compaction};

/// 评估用摘要输出，包含关键路径与验证命令以便比较质量保留。
pub const EVAL_SUMMARY: &str = "\
## Progress
- Implemented prefix-preserving compaction and verified the Harness tool gate.
## Immutable facts
- Exact path: crates/xylitol-providers/src/compaction_runtime.rs
- Validation: cargo test -p xylitol-providers
## Next steps
- Run the full evaluation suite before enabling read-only tools.";

/// 评估 provider 的脚本回复。
#[derive(Debug, Clone)]
pub enum CompactionEvalReply {
    Text(String),
    ToolCall(ProviderToolCall),
}

/// 内置评估变体。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactionEvalVariant {
    PrefixForkDefault,
    PrefixForkQuiet,
    PrefixForkReadOnly,
    PrefixForkSeparateModel,
    ProviderNative,
}

impl CompactionEvalVariant {
    pub fn name(&self) -> &'static str {
        match self {
            Self::PrefixForkDefault => "prefix_fork_default",
            Self::PrefixForkQuiet => "prefix_fork_quiet",
            Self::PrefixForkReadOnly => "prefix_fork_read_only",
            Self::PrefixForkSeparateModel => "prefix_fork_separate_model",
            Self::ProviderNative => "provider_native",
        }
    }
}

/// 单个评估用例：策略配置与脚本化模型行为。
#[derive(Debug, Clone)]
pub struct CompactionEvalCase {
    pub variant: CompactionEvalVariant,
    pub config: CompactionPolicyConfig,
    pub replies: Vec<CompactionEvalReply>,
}

/// 可序列化的评估报告；token 成本字段以 provider usage 为准，模型缺失时记为空。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactionEvalReport {
    pub variant: String,
    pub policy_id: Option<String>,
    pub policy_version: Option<String>,
    pub succeeded: bool,
    pub error_code: Option<String>,
    /// 仅做配置探测，没有发起真实 Provider 原生压缩调用；此时不声明委托成功或前缀保持。
    #[serde(default)]
    pub configuration_probe_only: bool,
    pub delegated_to_provider: bool,
    pub prefix_preserved: bool,
    pub prefix_hash: Option<String>,
    pub config_hash: Option<String>,
    pub model_calls: u32,
    pub prompt_tokens_estimate: u64,
    pub prefix_tokens_estimate: u64,
    pub tail_tokens_estimate: u64,
    pub summary_output_tokens_estimate: u64,
    pub cached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub cost_micros: u64,
    pub cache_hit_ratio: f64,
    pub tool_calls_requested: u32,
    pub tool_calls_denied: u32,
    pub tool_calls_executed: u32,
    pub tool_rounds: u32,
    pub summary_model: Option<String>,
    pub summary_text: Option<String>,
    pub handoff_text: Option<String>,
    pub notes: Vec<String>,
}

struct WarmPrefixEvalProvider {
    warm_prefix: LlmRequest,
    prefix_tokens: u64,
    replies: Mutex<VecDeque<CompactionEvalReply>>,
    requests: Arc<Mutex<Vec<LlmRequest>>>,
}

impl WarmPrefixEvalProvider {
    fn new(
        warm_prefix: LlmRequest,
        replies: Vec<CompactionEvalReply>,
        requests: Arc<Mutex<Vec<LlmRequest>>>,
    ) -> Self {
        let prefix_tokens = estimate_request_tokens(&warm_prefix);
        Self {
            warm_prefix,
            prefix_tokens,
            replies: Mutex::new(replies.into()),
            requests,
        }
    }

    fn prefix_matches(&self, req: &LlmRequest) -> bool {
        let Some(prefix_len) = req
            .immutable_prefix_messages
            .filter(|len| *len > 0 && *len <= req.messages.len())
        else {
            return false;
        };
        if req.fingerprint != self.warm_prefix.fingerprint
            || req.system_blocks != self.warm_prefix.system_blocks
            || req.tools != self.warm_prefix.tools
            || req.provider_options != self.warm_prefix.provider_options
            || req.temperature != self.warm_prefix.temperature
            || prefix_len != self.warm_prefix.messages.len()
        {
            return false;
        }
        serde_json::to_value(&req.messages[..prefix_len]).ok()
            == serde_json::to_value(&self.warm_prefix.messages).ok()
    }
}

#[async_trait]
impl ModelProvider for WarmPrefixEvalProvider {
    fn provider_id(&self) -> &str {
        "eval_warm_prefix"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        self.requests.lock().unwrap().push(req.clone());
        let reply = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| CompactionEvalReply::Text(EVAL_SUMMARY.into()));
        let warm_hit = self.prefix_matches(&req);
        let prompt_tokens = estimate_request_tokens(&req);
        let (assistant_text, tool_calls, finish_reason, output_tokens) = match reply {
            CompactionEvalReply::Text(text) => (
                text.clone(),
                vec![],
                FinishReason::Stop,
                estimate_text_tokens(&text).max(1),
            ),
            CompactionEvalReply::ToolCall(call) => (
                "I need a tool before producing the handoff summary.".into(),
                vec![call],
                FinishReason::ToolUse,
                estimate_text_tokens("I need a tool before producing the handoff summary.").max(1),
            ),
        };
        let cache_read = if warm_hit {
            self.prefix_tokens.min(prompt_tokens)
        } else {
            0
        };
        let cache_write = if warm_hit {
            0
        } else {
            self.prefix_tokens.min(prompt_tokens)
        };
        Ok(LlmResponse {
            model_id: req.fingerprint.model_id,
            assistant_text,
            reasoning: None,
            tool_calls,
            usage: TokenUsage {
                input_tokens: prompt_tokens,
                output_tokens,
                cache_read_tokens: cache_read,
                cache_write_tokens: cache_write,
                cost_micros: 0,
            },
            finish_reason,
        })
    }
}

/// 纯模拟的只读工具运行时：没有文件或网络副作用，供评估与契约测试使用。
pub struct SimulatedReadOnlyToolRuntime;

#[async_trait]
impl CompactionToolRuntime for SimulatedReadOnlyToolRuntime {
    async fn execute(
        &self,
        _thread_id: &str,
        _tool_call_id: &str,
        wire_name: &str,
        arguments_json: &str,
        _cancel: CancellationToken,
    ) -> Result<CompactionToolOutput, CompactionError> {
        Ok(CompactionToolOutput {
            is_error: false,
            content: format!("simulated read result for `{wire_name}`: {arguments_json}"),
            exit_code: Some(0),
            executed: true,
        })
    }
}

fn eval_tool_call(id: &str) -> ProviderToolCall {
    ProviderToolCall {
        tool_call_id: ToolCallId::from(id),
        wire_name: "read".into(),
        arguments_json: "{\"path\":\"src/lib.rs\"}".into(),
    }
}

/// 内置四组本地策略与一个 Provider 原生配置探测对照。
pub fn builtin_compaction_eval_cases() -> Vec<CompactionEvalCase> {
    let tool_replies = || {
        vec![
            CompactionEvalReply::ToolCall(eval_tool_call("tc_eval_read")),
            CompactionEvalReply::Text(EVAL_SUMMARY.into()),
        ]
    };
    vec![
        CompactionEvalCase {
            variant: CompactionEvalVariant::PrefixForkDefault,
            config: CompactionPolicyConfig::default(),
            replies: tool_replies(),
        },
        CompactionEvalCase {
            variant: CompactionEvalVariant::PrefixForkQuiet,
            config: CompactionPolicyConfig {
                include_tool_unavailable_note: false,
                ..CompactionPolicyConfig::default()
            },
            replies: tool_replies(),
        },
        CompactionEvalCase {
            variant: CompactionEvalVariant::PrefixForkReadOnly,
            config: CompactionPolicyConfig {
                tool_policy: crate::compaction::CompactionToolPolicy::ReadOnlyAllowlist {
                    wire_names: vec!["read".into()],
                },
                ..CompactionPolicyConfig::default()
            },
            replies: tool_replies(),
        },
        CompactionEvalCase {
            variant: CompactionEvalVariant::PrefixForkSeparateModel,
            config: CompactionPolicyConfig {
                summary_model: Some("eval-summary-model".into()),
                ..CompactionPolicyConfig::default()
            },
            replies: tool_replies(),
        },
        CompactionEvalCase {
            variant: CompactionEvalVariant::ProviderNative,
            config: CompactionPolicyConfig::default(),
            replies: vec![],
        },
    ]
}

fn eval_input(prefix: LlmRequest) -> CompactionInput {
    let source_thread_id = "th_compaction_eval".to_owned();
    let source_epoch_id = "ep_compaction_eval".to_owned();
    CompactionInput {
        trigger: CompactionTrigger::AutoWindow,
        prefix_request: prefix,
        source_thread_id,
        source_epoch_id,
        source_seq_start: 1,
        source_seq_end: 64,
        instructions: Some("preserve exact paths and validation commands".into()),
        anchors_markdown:
            "- branch: rewrite\n- exact path: crates/xylitol-providers/src/compaction_runtime.rs\n"
                .into(),
        next_rehydration_markdown: String::new(),
        recent_turns: vec![
            RetainedUserTurn {
                ordinal: 0,
                user_seq: 3,
                closing_seq: Some(4),
                user: "Implement prefix-preserving compaction".into(),
                closing: "The fork request preserves system, tools and old messages.".into(),
            },
            RetainedUserTurn {
                ordinal: 1,
                user_seq: 7,
                closing_seq: Some(8),
                user: "Keep tool calls denied by default".into(),
                closing: "The Harness tool gate returns compaction_mode_tool_unavailable.".into(),
            },
            RetainedUserTurn {
                ordinal: 2,
                user_seq: 11,
                closing_seq: Some(12),
                user: "Record real cache usage".into(),
                closing: "Audit usage comes from the provider response.".into(),
            },
        ],
        context_window_tokens: 200_000,
    }
}

fn report_from_output(
    variant: &CompactionEvalVariant,
    prefix: &LlmRequest,
    output: CompactionOutput,
    cache_requests: usize,
) -> CompactionEvalReport {
    let prefix_tokens_estimate = estimate_request_tokens(prefix);
    let initial_tail_tokens = output
        .audit
        .request
        .messages
        .last()
        .and_then(|message| match message {
            ProviderMessage::User { content, .. } => Some(estimate_text_tokens(content)),
            _ => None,
        })
        .unwrap_or(0);
    let cache_hit_ratio = if output.usage.input_tokens == 0 {
        0.0
    } else {
        output.usage.cache_read_tokens as f64 / output.usage.input_tokens as f64
    };
    CompactionEvalReport {
        variant: variant.name().into(),
        policy_id: Some(output.audit.plugin_id.clone()),
        policy_version: Some(output.audit.plugin_version.clone()),
        succeeded: true,
        error_code: None,
        configuration_probe_only: false,
        delegated_to_provider: false,
        prefix_preserved: output.audit.prefix_preserved,
        prefix_hash: Some(output.audit.prefix_hash.clone()),
        config_hash: Some(output.audit.config_hash.clone()),
        model_calls: output.audit.rounds.len() as u32,
        prompt_tokens_estimate: output.usage.input_tokens,
        prefix_tokens_estimate,
        tail_tokens_estimate: initial_tail_tokens,
        summary_output_tokens_estimate: estimate_text_tokens(&output.summary_text),
        cached_input_tokens: output.usage.cache_read_tokens,
        cache_write_tokens: output.usage.cache_write_tokens,
        uncached_input_tokens: output
            .usage
            .input_tokens
            .saturating_sub(output.usage.cache_read_tokens),
        output_tokens: output.usage.output_tokens,
        cost_micros: output.usage.cost_micros,
        cache_hit_ratio,
        tool_calls_requested: output.audit.tool_calls_requested,
        tool_calls_denied: output.audit.tool_calls_denied,
        tool_calls_executed: output.audit.tool_calls_executed,
        tool_rounds: output.audit.tool_rounds,
        summary_model: Some(output.audit.model_id.clone()),
        summary_text: Some(output.summary_text.clone()),
        handoff_text: Some(output.handoff_text.clone()),
        notes: vec![format!(
            "scripted provider observed {cache_requests} warm/miss request(s); actual provider cache usage is always reported through usage"
        )],
    }
}

fn failed_report(variant: &CompactionEvalVariant, error: &CompactionError) -> CompactionEvalReport {
    CompactionEvalReport {
        variant: variant.name().into(),
        policy_id: None,
        policy_version: None,
        succeeded: false,
        error_code: Some(error.code().into()),
        configuration_probe_only: false,
        delegated_to_provider: false,
        prefix_preserved: false,
        prefix_hash: None,
        config_hash: None,
        model_calls: 0,
        prompt_tokens_estimate: 0,
        prefix_tokens_estimate: 0,
        tail_tokens_estimate: 0,
        summary_output_tokens_estimate: 0,
        cached_input_tokens: 0,
        cache_write_tokens: 0,
        uncached_input_tokens: 0,
        output_tokens: 0,
        cost_micros: 0,
        cache_hit_ratio: 0.0,
        tool_calls_requested: 0,
        tool_calls_denied: 0,
        tool_calls_executed: 0,
        tool_rounds: 0,
        summary_model: None,
        summary_text: None,
        handoff_text: None,
        notes: vec![error.to_string()],
    }
}

/// 运行单个评估用例；失败也返回可比较的报告，不向上传播 provider 错误。
pub async fn run_compaction_eval_case(
    case: &CompactionEvalCase,
    prefix: &LlmRequest,
    tool_runtime: Option<SharedCompactionToolRuntime>,
) -> CompactionEvalReport {
    if case.variant == CompactionEvalVariant::ProviderNative {
        let mut native_prefix = prefix.clone();
        native_prefix.provider_options.insert(
            "anthropic".into(),
            serde_json::json!({"compaction": {"enabled": true}}),
        );
        let configured = has_provider_native_compaction(&native_prefix);
        let detail = if configured {
            "configuration includes a provider-native compaction option; this evaluation case only probes configuration and made no provider call, so delegation, prefix preservation and cache usage remain unverified"
        } else {
            "no provider-native compaction option is present in the probe configuration; no provider call was made"
        };
        return CompactionEvalReport {
            variant: case.variant.name().into(),
            policy_id: Some("provider.native.config_probe".into()),
            policy_version: None,
            succeeded: false,
            error_code: if configured {
                Some("provider_native_not_verified".into())
            } else {
                Some("provider_native_not_configured".into())
            },
            configuration_probe_only: true,
            delegated_to_provider: false,
            prefix_preserved: false,
            prefix_hash: Some(compaction_prefix_hash(&native_prefix)),
            config_hash: None,
            model_calls: 0,
            prompt_tokens_estimate: 0,
            prefix_tokens_estimate: estimate_request_tokens(&native_prefix),
            tail_tokens_estimate: 0,
            summary_output_tokens_estimate: 0,
            cached_input_tokens: 0,
            cache_write_tokens: 0,
            uncached_input_tokens: 0,
            output_tokens: 0,
            cost_micros: 0,
            cache_hit_ratio: 0.0,
            tool_calls_requested: 0,
            tool_calls_denied: 0,
            tool_calls_executed: 0,
            tool_rounds: 0,
            summary_model: Some(prefix.fingerprint.model_id.clone()),
            summary_text: None,
            handoff_text: None,
            notes: vec![detail.into()],
        };
    }

    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider: Arc<dyn ModelProvider> = Arc::new(WarmPrefixEvalProvider::new(
        prefix.clone(),
        case.replies.clone(),
        Arc::clone(&requests),
    ));
    let tool_runtime = match &case.variant {
        CompactionEvalVariant::PrefixForkReadOnly => tool_runtime.or_else(|| {
            Some(Arc::new(SimulatedReadOnlyToolRuntime) as SharedCompactionToolRuntime)
        }),
        _ => tool_runtime,
    };
    let mut runtime = CompactionRuntime::new(provider).with_timeout(Duration::from_secs(5));
    if let Some(tool_runtime) = tool_runtime {
        runtime = runtime.with_tool_runtime(tool_runtime);
    }
    let plan = match runtime
        .plan(
            CompactionTrigger::AutoWindow,
            &prefix.fingerprint.model_id,
            200_000,
            &case.config,
        )
        .await
    {
        Ok(plan) => plan,
        Err(error) => return failed_report(&case.variant, &error),
    };
    let input = eval_input(prefix.clone());
    match runtime
        .compact(input, &plan, CancellationToken::new())
        .await
    {
        Ok(output) => {
            let cache_requests = requests.lock().unwrap().len();
            report_from_output(&case.variant, prefix, output, cache_requests)
        }
        Err(error) => failed_report(&case.variant, &error),
    }
}

/// 运行内置策略套件；所有变体共享同一 warm prefix 与脚本化模型行为。
pub async fn run_builtin_compaction_eval(prefix: &LlmRequest) -> Vec<CompactionEvalReport> {
    let tool_runtime: SharedCompactionToolRuntime = Arc::new(SimulatedReadOnlyToolRuntime);
    let mut reports = Vec::new();
    for case in builtin_compaction_eval_cases() {
        reports
            .push(run_compaction_eval_case(&case, prefix, Some(Arc::clone(&tool_runtime))).await);
    }
    reports
}

/// 将评估报告渲染为稳定的 Markdown 表，供人工审查或未来 CLI 输出。
pub fn render_compaction_eval_markdown(reports: &[CompactionEvalReport]) -> String {
    let mut out = String::from(
        "| 变体 | 策略 | 状态 | 错误码 | 评估范围 | 委托 Provider | 模型调用 | 缓存读 | 未缓存输入 | 输出 | 缓存命中率 | 工具请求/拒绝/执行 | 摘要模型 |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
    );
    for report in reports {
        let status = if report.succeeded { "成功" } else { "失败" };
        let scope = if report.configuration_probe_only {
            "仅配置探测"
        } else {
            "本地压缩"
        };
        let delegated = if report.delegated_to_provider {
            "是"
        } else {
            "否"
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {:.2}% | {}/{}/{} | {} |\n",
            report.variant,
            report.policy_id.as_deref().unwrap_or("—"),
            status,
            report.error_code.as_deref().unwrap_or("—"),
            scope,
            delegated,
            report.model_calls,
            report.cached_input_tokens,
            report.uncached_input_tokens,
            report.output_tokens,
            report.cache_hit_ratio * 100.0,
            report.tool_calls_requested,
            report.tool_calls_denied,
            report.tool_calls_executed,
            report.summary_model.as_deref().unwrap_or("—"),
        ));
    }
    out
}
