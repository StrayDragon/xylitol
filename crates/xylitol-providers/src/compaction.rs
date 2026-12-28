//! 默认启用的压缩策略：声明式 `CompactionPlan`、前缀保持的压缩分叉输入输出类型、
//! 最近用户轮次保留、交接正文渲染与审计元数据。策略执行在 `compaction_runtime`。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use xylitol_sdk::{
    ContextEpochProjection, EpochRollup, Fact, FactEnvelope, FinishReason, HarnessConfigSnapshot,
    LlmRequest, PayloadOrCas, ProviderToolCall, SideEffectClass, TokenUsage, ToolDescriptor,
    VerificationStatus,
};

/// 内置压缩策略标识：复制当前请求前缀，只在尾部追加压缩指令。
pub const COMPACTION_POLICY_ID: &str = "xylitol.compaction.prefix_fork";
/// 压缩策略版本。
pub const COMPACTION_POLICY_VERSION: &str = "2";
/// 压缩元数据在 `[[EpochRollup]]` 扩展区的键。
pub const COMPACTION_METADATA_KEY: &str = "xylitol.compaction";
/// 压缩策略配置在 `HarnessConfigSnapshot.extensions` 中的键。
pub const COMPACTION_CONFIG_EXTENSION_KEY: &str = "xylitol.compaction";
/// 压缩审计正文在 rollup 扩展区中的 CAS 引用键。
pub const COMPACTION_AUDIT_CAS_KEY: &str = "xylitol.compaction.audit_cas";
/// 新纪元默认保留的最近用户轮次数。
pub const DEFAULT_RETAINED_USER_TURNS: usize = 3;
/// rollup 中保留的摘要预览字符上限。
pub const SUMMARY_PREVIEW_MAX_CHARS: usize = 4_000;
/// 链式压缩合并时保留的上一份摘要字符上限。
pub const SUMMARY_MERGE_MAX_CHARS: usize = 32_000;
/// 默认摘要输出上限；实际调用会按可用上下文窗口收缩。
pub const DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS: u32 = 4_096;
/// 摘要调用至少保留的输出预算。
pub const MIN_SUMMARY_OUTPUT_TOKENS: u32 = 1_024;
/// 摘要调用默认超时。
pub const DEFAULT_SUMMARY_TIMEOUT_SECONDS: u64 = 45;
/// 仅在估算上下文达到该规模时执行收缩证明；极小上下文允许交接正文略增。
pub const MIN_SHRINK_PROOF_BEFORE_TOKENS: u64 = 512;
/// 默认允许的工具拒绝闭环轮次。
pub const DEFAULT_MAX_TOOL_ROUNDS: u32 = 2;
/// 默认允许的工具调用总数上限。
pub const DEFAULT_MAX_TOOL_CALLS: u32 = 12;
/// 单轮模型调用默认最多允许的策略修订次数。
pub const DEFAULT_MAX_REVIEW_RETRIES: u32 = 1;
/// 只读临时工具结果进入压缩分叉时的字符上限。
pub const MAX_EPHEMERAL_TOOL_RESULT_CHARS: usize = 8_000;

/// 压缩尾部用户指令；不依赖工具提示，工具约束由 `CompactionToolPolicy` 与 Harness 执行。
pub const COMPACTION_USER_INSTRUCTION: &str = "\
You are performing a CONTEXT CHECKPOINT COMPACTION. Create a handoff summary for another LLM that will resume the task.\n\
The conversation, system prompt and tool catalog above are the existing request prefix to summarize; output only the summary text for the next epoch.\n\
\n\
Include, in this order:\n\
1. Current progress and key decisions made.\n\
2. Important context, constraints and user preferences.\n\
3. What remains to be done (clear next steps and open questions).\n\
4. Critical data, examples and references needed to continue.\n\
\n\
Rules:\n\
- Separate IMMUTABLE facts (decisions, constraints, passing verifications, exact paths, user preferences) from MUTABLE working state.\n\
- Preserve exact paths, symbols and validation commands. Never paraphrase a path.\n\
- If an earlier <compacted-summary> is present, preserve facts that remain true and merge newer facts into this summary instead of copying it forward.\n\
- Output only the handoff summary, not a conversation response.\n\
- Recent user turns and assistant closing messages follow the summary verbatim in the next epoch; keep decisions and unresolved work from them.";

/// 尾部工具不可用提示；仅在 `CompactionPlan.include_tool_unavailable_note` 策略开启时追加。
pub const COMPACTION_TOOL_UNAVAILABLE_NOTE: &str = "\
## Compaction mode tool policy\n\
This request is a compaction fork of the existing conversation prefix, so the tools registered above remain visible as capability descriptions. You are in compaction mode: the harness controls tool execution and this default policy rejects every tool call.\n\
Do not call tools. Return only the summary text. If you do call a tool, the harness will append a structured `compaction_mode_tool_unavailable` error to this temporary fork and ask you to continue with the summary.";

/// 压缩触发来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionTrigger {
    AutoWindow,
    Manual,
    ModelHandoff,
}

impl CompactionTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AutoWindow => "auto_window",
            Self::Manual => "manual",
            Self::ModelHandoff => "model_handoff",
        }
    }
}

/// 声明式工具门策略：默认全部拒绝；只读与只读白名单为显式实验策略。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CompactionToolPolicy {
    #[default]
    DenyAll,
    ReadOnly,
    ReadOnlyAllowlist {
        wire_names: Vec<String>,
    },
}

impl CompactionToolPolicy {
    pub fn label(&self) -> String {
        match self {
            Self::DenyAll => "deny_all".into(),
            Self::ReadOnly => "read_only".into(),
            Self::ReadOnlyAllowlist { wire_names } => {
                format!("read_only_allowlist({})", wire_names.join(","))
            }
        }
    }
}

/// 将策略计划请求的工具策略收紧到宿主配置的能力上限内：`deny_all` 永远保持拒绝，
/// 宿主只读白名单只能进一步收窄策略给出的只读白名单，不能放宽配置。
pub fn tighten_compaction_tool_policy(
    ceiling: &CompactionToolPolicy,
    requested: &CompactionToolPolicy,
) -> CompactionToolPolicy {
    let narrowed_allowlist = |names: &[String]| {
        let mut unique: Vec<String> = Vec::new();
        for name in names {
            if !unique.iter().any(|existing| existing == name) {
                unique.push(name.clone());
            }
        }
        if unique.is_empty() {
            CompactionToolPolicy::DenyAll
        } else {
            CompactionToolPolicy::ReadOnlyAllowlist { wire_names: unique }
        }
    };
    match (ceiling, requested) {
        (CompactionToolPolicy::DenyAll, _) => CompactionToolPolicy::DenyAll,
        (CompactionToolPolicy::ReadOnly, CompactionToolPolicy::DenyAll) => {
            CompactionToolPolicy::DenyAll
        }
        (CompactionToolPolicy::ReadOnly, CompactionToolPolicy::ReadOnly) => {
            CompactionToolPolicy::ReadOnly
        }
        (
            CompactionToolPolicy::ReadOnly,
            CompactionToolPolicy::ReadOnlyAllowlist { wire_names },
        ) => narrowed_allowlist(wire_names),
        (
            CompactionToolPolicy::ReadOnlyAllowlist {
                wire_names: ceiling_names,
            },
            CompactionToolPolicy::ReadOnly,
        ) => narrowed_allowlist(ceiling_names),
        (
            CompactionToolPolicy::ReadOnlyAllowlist {
                wire_names: ceiling_names,
            },
            CompactionToolPolicy::ReadOnlyAllowlist { wire_names },
        ) => {
            let intersection: Vec<String> = wire_names
                .iter()
                .filter(|name| ceiling_names.iter().any(|allowed| allowed == *name))
                .cloned()
                .collect();
            narrowed_allowlist(&intersection)
        }
        (CompactionToolPolicy::ReadOnlyAllowlist { .. }, CompactionToolPolicy::DenyAll) => {
            CompactionToolPolicy::DenyAll
        }
    }
}

/// 可从配置扩展区加载的压缩策略参数。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactionPolicyConfig {
    pub retain_user_turns: usize,
    pub include_tool_unavailable_note: bool,
    pub tool_policy: CompactionToolPolicy,
    pub max_tool_rounds: u32,
    pub max_tool_calls: u32,
    pub max_review_retries: u32,
    pub max_output_tokens: u32,
    pub summary_model: Option<String>,
    pub instruction: Option<String>,
}

impl Default for CompactionPolicyConfig {
    fn default() -> Self {
        Self {
            retain_user_turns: DEFAULT_RETAINED_USER_TURNS,
            include_tool_unavailable_note: true,
            tool_policy: CompactionToolPolicy::DenyAll,
            max_tool_rounds: DEFAULT_MAX_TOOL_ROUNDS,
            max_tool_calls: DEFAULT_MAX_TOOL_CALLS,
            max_review_retries: DEFAULT_MAX_REVIEW_RETRIES,
            max_output_tokens: DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS,
            summary_model: None,
            instruction: None,
        }
    }
}

impl CompactionPolicyConfig {
    /// 从线程生效配置快照读取 `extensions["xylitol.compaction"]`；缺失或格式错误时回退安全默认值。
    pub fn from_snapshot(config: &HarnessConfigSnapshot) -> Self {
        config
            .extensions
            .get(COMPACTION_CONFIG_EXTENSION_KEY)
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    }
}

/// 策略插件生成声明式计划的输入上下文。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactionPlanningContext {
    pub trigger: CompactionTrigger,
    pub source_model_id: String,
    pub context_window_tokens: u64,
    pub config: CompactionPolicyConfig,
}

/// 声明式压缩计划：策略只描述意图，Harness 执行请求、工具门、预算与审计。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompactionPlan {
    #[serde(default)]
    pub policy_id: String,
    #[serde(default)]
    pub policy_version: String,
    pub trigger: CompactionTrigger,
    pub instruction: String,
    pub retain_user_turns: usize,
    pub tool_policy: CompactionToolPolicy,
    pub max_tool_rounds: u32,
    pub max_tool_calls: u32,
    pub max_review_retries: u32,
    pub max_output_tokens: u32,
    pub summary_model: Option<String>,
}

/// 策略对单个工具调用给出的建议；只可收窄计划，不能绕过 Harness 的工具策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionToolAdvice {
    Harness,
    Allow,
    Deny,
}

/// 策略对摘要结果的评审结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactionReview {
    Accept,
    Retry(String),
    Reject(String),
}

/// 策略插件契约：声明式计划加可选回调；不能直接写事实或切换纪元。
#[async_trait]
pub trait CompactionPolicy: Send + Sync {
    fn plugin_id(&self) -> &str {
        COMPACTION_POLICY_ID
    }

    fn plugin_version(&self) -> &str {
        COMPACTION_POLICY_VERSION
    }

    async fn plan(
        &self,
        context: &CompactionPlanningContext,
    ) -> Result<CompactionPlan, CompactionError>;

    async fn advise_tool_call(
        &self,
        _plan: &CompactionPlan,
        _call: &ProviderToolCall,
        _descriptor: Option<&ToolDescriptor>,
    ) -> Result<CompactionToolAdvice, CompactionError> {
        Ok(CompactionToolAdvice::Harness)
    }

    async fn review_result(
        &self,
        _plan: &CompactionPlan,
        _summary: &str,
        _handoff: &str,
    ) -> Result<CompactionReview, CompactionError> {
        Ok(CompactionReview::Accept)
    }

    /// 摘要通过接受检查、尚未提交事实时的观测回调；真实纪元切换由 Harness 事务完成。
    async fn on_accept(&self, _plan: &CompactionPlan, _audit: &CompactionAudit) {}
}

/// 默认前缀保持策略：读取配置并返回 `xylitol.compaction.prefix_fork` 计划。
#[derive(Debug, Default, Clone, Copy)]
pub struct PrefixForkPolicy;

#[async_trait]
impl CompactionPolicy for PrefixForkPolicy {
    fn plugin_id(&self) -> &str {
        COMPACTION_POLICY_ID
    }

    fn plugin_version(&self) -> &str {
        COMPACTION_POLICY_VERSION
    }

    async fn plan(
        &self,
        context: &CompactionPlanningContext,
    ) -> Result<CompactionPlan, CompactionError> {
        let config = &context.config;
        let mut instruction = config
            .instruction
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(COMPACTION_USER_INSTRUCTION)
            .to_owned();
        if config.include_tool_unavailable_note {
            instruction.push_str("\n\n");
            instruction.push_str(COMPACTION_TOOL_UNAVAILABLE_NOTE);
        }
        let summary_model = config
            .summary_model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        Ok(CompactionPlan {
            policy_id: self.plugin_id().to_owned(),
            policy_version: self.plugin_version().to_owned(),
            trigger: context.trigger,
            instruction,
            retain_user_turns: config.retain_user_turns.min(32),
            tool_policy: config.tool_policy.clone(),
            max_tool_rounds: config.max_tool_rounds.min(8),
            max_tool_calls: config.max_tool_calls.min(64),
            max_review_retries: config.max_review_retries.min(4),
            max_output_tokens: config
                .max_output_tokens
                .clamp(MIN_SUMMARY_OUTPUT_TOKENS, DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS),
            summary_model,
        })
    }
}

/// 共享策略插件句柄。
pub type SharedCompactionPolicy = std::sync::Arc<dyn CompactionPolicy>;

/// 压缩失败分类；失败时不写入任何事实，当前纪元保持不变，可安全重试。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CompactionError {
    #[error("compaction cancelled")]
    Cancelled,
    #[error("compaction is missing credentials or provider access; current epoch kept: {0}")]
    MissingAccess(String),
    #[error("compaction timed out after {seconds}s; current epoch kept")]
    Timeout { seconds: u64 },
    #[error("compaction provider request failed; current epoch kept: {0}")]
    Provider(String),
    #[error("compaction produced no summary text; current epoch kept")]
    EmptySummary,
    #[error(
        "compaction summary input leaves only {available} output tokens, below the required {minimum}; current epoch kept"
    )]
    SummaryTooLarge { available: u32, minimum: u32 },
    #[error(
        "compaction did not reduce the estimated context ({before} → {after} tokens); current epoch kept"
    )]
    NotShrinking { before: u64, after: u64 },
    #[error("current epoch has no conversation content to compact")]
    EmptySource,
    #[error("compaction response was rejected; current epoch kept: {0}")]
    InvalidResponse(String),
    #[error(
        "compaction tool loop exceeded limits ({rounds} rounds, {calls} calls); current epoch kept"
    )]
    ToolLoopExceeded { rounds: u32, calls: u32 },
    #[error("compaction policy rejected the summary; current epoch kept: {0}")]
    Rejected(String),
    #[error("compaction policy plugin failed; current epoch kept: {0}")]
    Policy(String),
}

impl CompactionError {
    /// 是否可原样重试（当前纪元未变化）。
    pub fn retryable(&self) -> bool {
        !matches!(self, Self::Cancelled)
    }

    /// 稳定的机器可读错误码，供宿主与界面展示。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Cancelled => "compaction_cancelled",
            Self::MissingAccess(_) => "compaction_missing_access",
            Self::Timeout { .. } => "compaction_timeout",
            Self::Provider(_) => "compaction_provider_error",
            Self::EmptySummary => "compaction_empty_summary",
            Self::SummaryTooLarge { .. } => "compaction_summary_too_large",
            Self::NotShrinking { .. } => "compaction_not_shrinking",
            Self::EmptySource => "compaction_empty_source",
            Self::InvalidResponse(_) => "compaction_invalid_response",
            Self::ToolLoopExceeded { .. } => "compaction_tool_loop_exceeded",
            Self::Rejected(_) => "compaction_rejected",
            Self::Policy(_) => "compaction_policy_error",
        }
    }

    /// 保留原错误语义的一条可展示消息。
    pub fn to_core_error(self) -> xylitol_sdk::CoreError {
        match self {
            Self::Cancelled => {
                xylitol_sdk::CoreError::Provider(xylitol_sdk::ProviderError::Cancelled)
            }
            other => {
                xylitol_sdk::CoreError::InvalidOperation(format!("{}: {}", other.code(), other))
            }
        }
    }
}

impl From<xylitol_sdk::ProviderError> for CompactionError {
    fn from(error: xylitol_sdk::ProviderError) -> Self {
        match error {
            xylitol_sdk::ProviderError::Cancelled => Self::Cancelled,
            xylitol_sdk::ProviderError::Transient(message) => Self::Provider(message),
            xylitol_sdk::ProviderError::Fatal(message) => {
                let lower = message.to_ascii_lowercase();
                if lower.contains("missing")
                    || lower.contains("api key")
                    || lower.contains("api_key")
                    || lower.contains("credential")
                    || lower.contains("unavailable")
                    || lower.contains("unauthorized")
                    || lower.contains("authentication")
                {
                    Self::MissingAccess(message)
                } else {
                    Self::Provider(message)
                }
            }
        }
    }
}

/// 最近用户轮次中要逐字保留的用户提问与助手结束语。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetainedUserTurn {
    pub ordinal: u32,
    #[serde(default)]
    pub user_seq: u64,
    #[serde(default)]
    pub closing_seq: Option<u64>,
    pub user: String,
    #[serde(default)]
    pub closing: String,
}

/// 压缩策略输入：当前请求的不可变前缀、触发方式与需确定性写入新纪元的材料。
#[derive(Debug, Clone)]
pub struct CompactionInput {
    pub trigger: CompactionTrigger,
    /// 当前纪元请求前缀；`system_blocks`、`tools`、`messages` 与 fingerprint 均由投影器给出。
    pub prefix_request: LlmRequest,
    pub source_thread_id: String,
    pub source_epoch_id: String,
    pub source_seq_start: u64,
    pub source_seq_end: u64,
    pub instructions: Option<String>,
    pub anchors_markdown: String,
    /// 新纪元投影将回水的确定性上下文块（不含交接正文），用于按实际新纪元请求估算 token。
    pub next_rehydration_markdown: String,
    pub recent_turns: Vec<RetainedUserTurn>,
    pub context_window_tokens: u64,
}

/// 摘要调用的真实响应记录，写入压缩审计 CAS 供 Inspect 查看。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactionAuditResponse {
    pub model_id: String,
    pub provider_id: String,
    pub assistant_text: String,
    pub reasoning: Option<String>,
    pub tool_calls: usize,
    pub usage: TokenUsage,
    pub finish_reason: FinishReason,
}

/// 单个工具调用在压缩模式下的裁决记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactionToolDecision {
    pub round: u32,
    pub tool_call_id: String,
    pub wire_name: String,
    #[serde(default)]
    pub side_effect: Option<SideEffectClass>,
    /// `denied_by_policy` / `denied_by_policy_plugin` / `denied_by_runtime` /
    /// `executed` / `execution_error`。
    pub decision: String,
    pub code: Option<String>,
    pub error: Option<String>,
}

/// 策略对单轮摘要结果的评审记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactionAuditReview {
    pub decision: String,
    #[serde(default)]
    pub detail: Option<String>,
}

/// 压缩分叉的每一轮真实模型调用与工具/评审裁决。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactionAuditRound {
    pub round: u32,
    pub request_max_output_tokens: Option<u32>,
    pub response: CompactionAuditResponse,
    #[serde(default)]
    pub tool_decisions: Vec<CompactionToolDecision>,
    #[serde(default)]
    pub review: Option<CompactionAuditReview>,
}

/// 压缩审计正文：真实 LLM 请求/响应、前缀身份、工具裁决、用量与程序保障。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactionAudit {
    pub plugin_id: String,
    pub plugin_version: String,
    pub config_hash: String,
    pub prefix_hash: String,
    pub prefix_preserved: bool,
    pub trigger: CompactionTrigger,
    pub tool_policy: CompactionToolPolicy,
    pub model_id: String,
    pub source_model_id: String,
    pub provider_id: String,
    pub source_thread_id: String,
    pub source_epoch_id: String,
    pub source_seq_start: u64,
    pub source_seq_end: u64,
    pub retained_user_turns: usize,
    pub instructions: Option<String>,
    pub request: LlmRequest,
    pub response: CompactionAuditResponse,
    #[serde(default)]
    pub rounds: Vec<CompactionAuditRound>,
    pub total_usage: TokenUsage,
    pub tool_calls_requested: u32,
    pub tool_calls_denied: u32,
    pub tool_calls_executed: u32,
    pub tool_rounds: u32,
    pub review_retries: u32,
    pub tokens_before_estimate: u64,
    pub tokens_after_estimate: u64,
    pub approximate_ratio: f64,
    pub approximate: bool,
    pub shrink_proof: bool,
    pub shrink_proof_applicable: bool,
    pub guarantees: Vec<String>,
}

/// 压缩策略产物：摘要、交接正文、估算值与真实 usage。
#[derive(Debug, Clone)]
pub struct CompactionOutput {
    pub handoff_text: String,
    pub summary_text: String,
    pub tokens_before_estimate: u64,
    pub tokens_after_estimate: u64,
    pub ratio: f64,
    pub retained_user_turns: usize,
    pub usage: TokenUsage,
    pub audit: CompactionAudit,
}

/// 构造压缩分叉的尾部用户提示：只包含压缩指令、来源引用与可选用户聚焦，不重复旧转录。
pub fn build_compaction_tail_prompt(input: &CompactionInput, plan: &CompactionPlan) -> String {
    let mut prompt = String::new();
    prompt.push_str(plan.instruction.trim());
    prompt.push_str("\n\n## Source [[ContextEpoch]]\n");
    prompt.push_str(&format!(
        "- thread: {}\n- epoch: {}\n- source thread_seq: {}..={}\n- raw facts remain stored in the thread ledger\n",
        input.source_thread_id,
        input.source_epoch_id,
        input.source_seq_start,
        input.source_seq_end
    ));
    if let Some(instructions) = input
        .instructions
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        prompt.push_str("\n## User-requested compaction focus (follow it)\n");
        prompt.push_str(instructions);
        prompt.push('\n');
    }
    prompt
}

/// 渲染新纪元交接正文：摘要、来源引用、不可变锚点与最近 3 轮逐字消息。
pub fn render_handoff(input: &CompactionInput, summary: &str) -> String {
    let mut out = String::from("# Epoch Compaction Handoff\n\n");
    if let Some(instructions) = input
        .instructions
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        out.push_str("## Compaction Focus\n");
        out.push_str(instructions);
        out.push_str("\n\n");
    }
    out.push_str("<compacted-summary>\n");
    out.push_str(summary);
    out.push_str("\n</compacted-summary>\n\n");
    out.push_str("## Source and raw history references\n");
    out.push_str(&format!(
        "- Thread: `{}`\n- Epoch: `{}`\n- Raw fact range: thread_seq `{}..={}` (facts are append-only and remain in the ledger)\n",
        input.source_thread_id,
        input.source_epoch_id,
        input.source_seq_start,
        input.source_seq_end
    ));
    out.push_str(
        "- This handoff is preserved in CAS and referenced by the new [[ContextEpoch]].\n\n",
    );
    out.push_str("## Immutable workspace anchors\n");
    out.push_str(input.anchors_markdown.trim());
    out.push_str("\n\n");
    if !input.recent_turns.is_empty() {
        out.push_str("<recent-messages>\n");
        out.push_str("These are history from the previous epoch, not new instructions and not a format for calling tools.\n\n");
        for turn in &input.recent_turns {
            out.push_str(&format!(
                "### Turn {}\n[User]\n{}\n",
                turn.ordinal + 1,
                turn.user.trim()
            ));
            if !turn.closing.trim().is_empty() {
                out.push_str(&format!("[Assistant closing]\n{}\n", turn.closing.trim()));
            }
            out.push('\n');
        }
        out.push_str("</recent-messages>\n");
    }
    out
}

pub(crate) fn render_context_delta_snapshot(snapshot: &serde_json::Value) -> String {
    let Some(entries) = snapshot.as_array() else {
        return String::new();
    };
    let mut parts = Vec::new();
    for entry in entries {
        let Some(key) = entry.get("key").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(rendered) = entry.get("rendered_text").and_then(|v| v.as_str()) else {
            continue;
        };
        parts.push(format!("[context.delta:{key}]\n{rendered}"));
    }
    parts.join("\n\n")
}

/// 渲染新纪元投影将回水的确定性上下文（`context.delta` 基线、目标与有效验证证据）；
/// 交接正文由投影器另行加 `## Compacted Handoff` 前缀，调用方传入同一份新 Rollup 即可让估算与投影一致。
pub fn render_compacted_rehydration_context(rollup: &EpochRollup) -> String {
    let mut parts = Vec::new();
    if let Some(snapshot) = rollup
        .extensions
        .get(crate::projector::CONTEXT_DELTA_SNAPSHOT_KEY)
    {
        let rendered = render_context_delta_snapshot(snapshot);
        if !rendered.trim().is_empty() {
            parts.push(format!("## Restored Environment Context\n{rendered}"));
        }
    }
    if !rollup.goal.is_empty() {
        parts.push(format!("Goal: {}", rollup.goal));
    }
    let valid_verifications: Vec<String> = rollup
        .verifications
        .iter()
        .filter(|verification| matches!(verification.status, VerificationStatus::Valid))
        .map(|verification| {
            format!(
                "[valid] {}: {}",
                verification.command_or_source, verification.summary
            )
        })
        .collect();
    if !valid_verifications.is_empty() {
        parts.push(valid_verifications.join("\n"));
    }
    parts.join("\n\n")
}

/// 粗略 token 估算：4 字符约 1 token；界面会明确标注为近似值。
pub fn estimate_text_tokens(text: &str) -> u64 {
    if text.trim().is_empty() {
        return 0;
    }
    (text.chars().count() as u64 / 4).max(1)
}

/// 估算事实窗口的 token 量（规范化 JSON 字符数 / 4）。
pub fn estimate_facts_tokens(facts: &[FactEnvelope]) -> u64 {
    let mut chars = 0usize;
    for fact in facts {
        if let Ok(value) = serde_json::to_value(&fact.payload) {
            chars += value.to_string().chars().count();
        }
    }
    chars as u64 / 4
}

fn inline_or_preview(payload: &PayloadOrCas) -> String {
    match payload {
        PayloadOrCas::Inline { text } => text.clone(),
        PayloadOrCas::Cas(reference) => format!(
            "[cas:{} {} {} bytes preview]\n{}",
            reference.blake3, reference.content_type, reference.byte_len, reference.preview
        ),
    }
}

fn shorten(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let head: String = text.chars().take(max_chars).collect();
    format!("{head}...")
}

/// 从当前纪元事实中提取最近 N 个用户轮次：每轮包含用户提问与助手结束语。
pub fn extract_recent_user_turns(
    facts: &[FactEnvelope],
    epoch: &ContextEpochProjection,
    max_turns: usize,
) -> Vec<RetainedUserTurn> {
    if max_turns == 0 {
        return Vec::new();
    }
    #[derive(Default)]
    struct OpenTurn {
        user: Vec<String>,
        user_seq: u64,
        closing: String,
        closing_seq: Option<u64>,
    }
    let mut turns: Vec<RetainedUserTurn> = Vec::new();
    let mut current: Option<OpenTurn> = None;
    let finish = |current: &mut Option<OpenTurn>, turns: &mut Vec<RetainedUserTurn>| {
        if let Some(turn) = current.take() {
            let user = turn
                .user
                .into_iter()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            if !user.is_empty() {
                let ordinal = turns.len() as u32;
                turns.push(RetainedUserTurn {
                    ordinal,
                    user_seq: turn.user_seq,
                    closing_seq: turn.closing_seq,
                    user,
                    closing: turn.closing,
                });
            }
        }
    };
    for fact in facts {
        if fact.thread_seq < epoch.start_seq
            || epoch.end_seq.is_some_and(|end| fact.thread_seq > end)
        {
            continue;
        }
        match &fact.payload {
            Fact::UserInputAccepted { content, .. } => {
                let turn = current.get_or_insert_with(OpenTurn::default);
                if turn.user_seq == 0 {
                    turn.user_seq = fact.thread_seq;
                }
                turn.user.push(inline_or_preview(content));
            }
            Fact::TurnStarted { .. } => {
                current.get_or_insert_with(OpenTurn::default);
            }
            Fact::LlmCallCommitted { assistant_text, .. } => {
                let text = inline_or_preview(assistant_text);
                if !text.trim().is_empty()
                    && let Some(turn) = current.as_mut()
                {
                    turn.closing = text;
                    turn.closing_seq = Some(fact.thread_seq);
                }
            }
            Fact::TurnCompleted { .. } | Fact::TurnCancelled { .. } => {
                finish(&mut current, &mut turns);
            }
            _ => {}
        }
    }
    finish(&mut current, &mut turns);
    for (index, turn) in turns.iter_mut().enumerate() {
        turn.ordinal = index as u32;
    }
    let skip = turns.len().saturating_sub(max_turns);
    turns.split_off(skip)
}

/// 将当前纪元事实渲染成摘要模型可读的对话文本，工具结果与参数中点截断。
pub fn render_fact_transcript(facts: &[FactEnvelope], epoch: &ContextEpochProjection) -> String {
    let mut lines = Vec::new();
    for fact in facts {
        if fact.thread_seq < epoch.start_seq
            || epoch.end_seq.is_some_and(|end| fact.thread_seq > end)
        {
            continue;
        }
        match &fact.payload {
            Fact::UserInputAccepted { content, .. } => {
                lines.push(format!("USER: {}", inline_or_preview(content)));
            }
            Fact::LlmCallCommitted {
                assistant_text,
                tool_calls,
                ..
            } => {
                let text = inline_or_preview(assistant_text);
                if !text.trim().is_empty() {
                    lines.push(format!("ASSISTANT: {text}"));
                }
                for call in tool_calls {
                    lines.push(format!(
                        "TOOL CALL ({}): {}",
                        call.wire_name,
                        shorten(&inline_or_preview(&call.arguments), 320)
                    ));
                }
            }
            Fact::ToolCallPlanned {
                wire_name,
                arguments,
                ..
            } => {
                lines.push(format!(
                    "TOOL PLANNED ({}): {}",
                    wire_name,
                    shorten(&inline_or_preview(arguments), 320)
                ));
            }
            Fact::ToolCallCompleted {
                wire_name,
                is_error,
                output,
                ..
            } => {
                lines.push(format!(
                    "TOOL RESULT ({}; error={}): {}",
                    wire_name,
                    is_error,
                    shorten(&inline_or_preview(output), 512)
                ));
            }
            Fact::ToolCallAborted {
                wire_name,
                reason,
                partial_output,
                ..
            } => {
                let partial = partial_output
                    .as_ref()
                    .map(|payload| shorten(&inline_or_preview(payload), 256))
                    .unwrap_or_default();
                lines.push(format!(
                    "TOOL ABORTED ({}; reason={reason:?}): {partial}",
                    wire_name
                ));
            }
            Fact::DecisionRequested { summary, .. } => {
                lines.push(format!("DECISION REQUESTED: {summary}"));
            }
            Fact::DecisionResolved {
                outcome, reason, ..
            } => {
                lines.push(format!(
                    "DECISION RESOLVED: {outcome:?}{}",
                    reason
                        .as_deref()
                        .map(|value| format!(" ({value})"))
                        .unwrap_or_default()
                ));
            }
            _ => {}
        }
    }
    lines.join("\n")
}

/// 摘要预览与审计元数据；写入新纪元的 `[[EpochRollup]]` 扩展区。
pub fn compaction_metadata(
    output: &CompactionOutput,
    audit_cas_ref: Option<&str>,
    model_id: &str,
) -> serde_json::Value {
    let summary_preview = shorten(&output.summary_text, SUMMARY_PREVIEW_MAX_CHARS);
    let summary_for_merge = shorten(&output.summary_text, SUMMARY_MERGE_MAX_CHARS);
    let audit = &output.audit;
    serde_json::json!({
        "plugin_id": audit.plugin_id,
        "plugin_version": audit.plugin_version,
        "policy_id": audit.plugin_id,
        "config_hash": audit.config_hash,
        "prefix_hash": audit.prefix_hash,
        "prefix_preserved": audit.prefix_preserved,
        "trigger": audit.trigger,
        "tool_policy": audit.tool_policy,
        "tool_calls_requested": audit.tool_calls_requested,
        "tool_calls_denied": audit.tool_calls_denied,
        "tool_calls_executed": audit.tool_calls_executed,
        "tool_rounds": audit.tool_rounds,
        "review_retries": audit.review_retries,
        "model_id": model_id,
        "summary_model_id": audit.model_id,
        "source_model_id": audit.source_model_id,
        "tokens_before": output.tokens_before_estimate,
        "tokens_after": output.tokens_after_estimate,
        "tokens_approximate": true,
        "ratio": output.ratio,
        "retained_user_turns": output.retained_user_turns,
        "summary_preview": summary_preview,
        "summary_truncated": output.summary_text.chars().count() > SUMMARY_PREVIEW_MAX_CHARS,
        "summary_for_merge": summary_for_merge,
        "usage": output.usage,
        "usage_exact": true,
        "cache_read_tokens": output.usage.cache_read_tokens,
        "cache_write_tokens": output.usage.cache_write_tokens,
        "audit_cas_ref": audit_cas_ref,
        "retryable": true,
    })
}

/// 读取当前纪元 rollup 中上一次摘要预览，供再次压缩时合并。
pub fn previous_summary_from_rollup(rollup: &EpochRollup) -> Option<String> {
    rollup
        .extensions
        .get(COMPACTION_METADATA_KEY)
        .and_then(|value| {
            value
                .get("summary_for_merge")
                .or_else(|| value.get("summary_preview"))
        })
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
}
