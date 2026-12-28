//! 不可变账本 `[[Fact]]`、信封 `FactEnvelope`、瞬态 `[[EphemeralDelta]]` 与 `[[Session]]` 读投影词表。

use crate::errors::StorageError;
use crate::ids::*;
use crate::refs::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// 当前 `[[Fact]]` 词表的最新 Schema 版本。
pub const CURRENT_FACT_SCHEMA_VERSION: u32 = 1;

/// 落盘原始 `[[Fact]]` 记录（读时 Upcasting 与未知非关键事件降级的输入）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredFact {
    pub global_seq: u64,
    pub thread_id: ThreadId,
    pub thread_seq: u64,
    pub fact_id: FactId,
    pub fact_type: String,
    pub schema_version: u32,
    pub causation_id: Option<FactId>,
    pub correlation_id: CorrelationId,
    pub idempotency_key: Option<IdempotencyKey>,
    pub created_at_ms: i64,
    pub payload_json: serde_json::Value,
    /// 本条事实直接引用的全部 CAS `blake3` 哈希集合，供离线 Mark-and-Sweep GC 快速标记。
    pub cas_refs: Vec<String>,
}

/// 经读时 Upcasting 解码后的强类型 `[[Fact]]` 信封。
///
/// 遵循 T0 `@req:r10`：不包含运行时内部轮次标识，对外因果统一由 `correlation_id` 与 `causation_id` 表达。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FactEnvelope {
    pub global_seq: u64,
    pub thread_id: ThreadId,
    pub thread_seq: u64,
    pub fact_id: FactId,
    pub fact_type: String,
    pub schema_version: u32,
    pub causation_id: Option<FactId>,
    pub correlation_id: CorrelationId,
    pub idempotency_key: Option<IdempotencyKey>,
    pub created_at_ms: i64,
    pub payload: Fact,
}

/// 持久化 `[[Fact]]` 词表：模型无关、只追加不可变、单调编号落盘。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fact {
    /// 创建内部单写者 `[[Thread]]`，绑定不可变绝对项目根路径。
    ThreadCreated {
        project_root: PathBuf,
        #[serde(default)]
        worktree_path: Option<PathBuf>,
        #[serde(default)]
        parent_thread_id: Option<ThreadId>,
        #[serde(default)]
        fork_at_seq: Option<u64>,
        #[serde(default)]
        session_id: Option<SessionId>,
        #[serde(default)]
        title: Option<String>,
    },
    /// 接纳一条用户输入（可作为新轮次触发源，或作为 `Running` 态 steer 在下一步边界落盘）。
    UserInputAccepted {
        content: PayloadOrCas,
        #[serde(default)]
        attachments: Vec<CasRef>,
        source: String,
    },
    /// 轮次开始边界（与 `TurnCompleted` / `TurnCancelled` / `BudgetExhausted` 成对）。
    TurnStarted {
        #[serde(default)]
        initial_checkpoint_id: Option<CheckpointId>,
    },
    /// 步骤开始边界（与 `StepCompleted` 成对）。
    StepStarted { step_index: u32, epoch_id: EpochId },
    /// 单次模型调用提交结果（厂商无关规范化载荷）。
    LlmCallCommitted {
        step_index: u32,
        epoch_id: EpochId,
        model_id: String,
        assistant_text: PayloadOrCas,
        #[serde(default)]
        reasoning: Option<PayloadOrCas>,
        #[serde(default)]
        tool_calls: Vec<PlannedToolProposal>,
        usage: TokenUsage,
        finish_reason: FinishReason,
    },
    /// 写前意图（Intent-Before-Side-Effect 第一阶段）：任何外部副作用执行前必先落盘。
    ToolCallPlanned {
        step_index: u32,
        tool_call_id: ToolCallId,
        wire_name: String,
        plugin_id: String,
        tool_version: String,
        side_effect: SideEffectClass,
        #[serde(default)]
        idempotent_hint: bool,
        arguments: PayloadOrCas,
    },
    /// `[[DecisionGate]]` 零算力挂起请求事实（审批、问询或不确定态人工裁决）。
    DecisionRequested {
        decision_token: DecisionToken,
        #[serde(default)]
        tool_call_id: Option<ToolCallId>,
        request_kind: DecisionRequestKind,
        policy_hash: String,
        expires_at_ms: i64,
        summary: serde_json::Value,
    },
    /// `[[DecisionGate]]` 决策终态事实：覆盖放行、拒绝、过期、策略失效与恢复裁决。
    DecisionResolved {
        decision_token: DecisionToken,
        #[serde(default)]
        tool_call_id: Option<ToolCallId>,
        outcome: DecisionOutcome,
        #[serde(default)]
        actor: Option<String>,
        #[serde(default)]
        reason: Option<String>,
    },
    /// 崩溃恢复发现未闭合 `ToolCallPlanned` 且驱动不可自动判定时显式进入不确定态。
    ToolCallIndeterminate {
        tool_call_id: ToolCallId,
        original_planned_fact_id: FactId,
        inspect_summary: String,
        #[serde(default)]
        recovery_checkpoint_id: Option<CheckpointId>,
    },
    /// 工具调用闭合完成事实（>64 KB 载荷已先原子入 CAS）。
    ToolCallCompleted {
        tool_call_id: ToolCallId,
        wire_name: String,
        is_error: bool,
        output: PayloadOrCas,
        #[serde(default)]
        exit_code: Option<i32>,
        duration_ms: u64,
        #[serde(default)]
        recovered: bool,
    },
    /// 工具调用中止事实（取消、决策拒绝/过期/失效或崩溃恢复放弃）。
    ToolCallAborted {
        tool_call_id: ToolCallId,
        wire_name: String,
        reason: AbortReason,
        #[serde(default)]
        partial_output: Option<PayloadOrCas>,
        duration_ms: u64,
    },
    /// 步骤结束边界。
    StepCompleted {
        step_index: u32,
        has_more_work: bool,
    },
    /// 轮次正常收束。
    TurnCompleted {
        #[serde(default)]
        final_checkpoint_id: Option<CheckpointId>,
        total_steps: u32,
    },
    /// 协作取消且进程组回收完毕后落盘的取消终态。
    TurnCancelled {
        reason: String,
        #[serde(default)]
        final_checkpoint_id: Option<CheckpointId>,
        #[serde(default)]
        partial_side_effects: Option<ProjectDiffSummary>,
    },
    /// 记录不可变项目文件检查点锚点。
    CheckpointRecorded {
        checkpoint_id: CheckpointId,
        anchor: SnapshotAnchor,
        reason: CheckpointReason,
    },
    /// 开启新的 `[[ContextEpoch]]`，绑定不可变 `[[EpochManifest]]` 与初始 `[[EpochRollup]]`。
    ContextEpochOpened {
        epoch_id: EpochId,
        epoch_index: u32,
        model_id: String,
        manifest: EpochManifest,
        start_seq: u64,
        #[serde(default)]
        handoff_cas_ref: Option<CasRef>,
        rollup: EpochRollup,
        open_reason: EpochOpenReason,
    },
    /// 压缩并终结旧 `[[ContextEpoch]]`（新纪元与回水 `[[EpochRollup]]` 由同事务紧随的 `ContextEpochOpened` 写入）。
    ContextEpochCompacted {
        closed_epoch_id: EpochId,
        end_seq: u64,
        strategy: CompactionStrategy,
        handoff_cas_ref: CasRef,
        tokens_before: u64,
        tokens_after: u64,
    },
    /// 物理回退项目文件后的补偿事实，内联投影器据此自动将旧验证证据标为 `Invalidated`。
    ProjectRewound {
        from_checkpoint_id: CheckpointId,
        to_checkpoint_id: CheckpointId,
        scope: RewindScope,
        invalidated_verification_ids: Vec<String>,
        diff_summary: ProjectDiffSummary,
    },
    /// 硬预算、重试上限或连续失败熔断器触发事实。
    BudgetExhausted {
        reason: FuseTripReason,
        meter: ResourceMeter,
    },
    /// 开放扩展事实：承载外部 `Hook` 结果、MCP 扩展或读时降级的未知非关键事实。
    ExtensionFact {
        namespace: String,
        ext_type: String,
        #[serde(default)]
        critical: bool,
        #[serde(default)]
        cas_refs: Vec<CasRef>,
        data: serde_json::Value,
    },
}

impl Fact {
    /// 返回稳定的字符串类型名（存入 `facts.fact_type` 与读时 Upcaster 查找键）。
    pub fn fact_type(&self) -> &'static str {
        match self {
            Self::ThreadCreated { .. } => "thread.created",
            Self::UserInputAccepted { .. } => "user.input_accepted",
            Self::TurnStarted { .. } => "turn.started",
            Self::StepStarted { .. } => "step.started",
            Self::LlmCallCommitted { .. } => "llm.call_committed",
            Self::ToolCallPlanned { .. } => "tool.call_planned",
            Self::DecisionRequested { .. } => "decision.requested",
            Self::DecisionResolved { .. } => "decision.resolved",
            Self::ToolCallIndeterminate { .. } => "tool.call_indeterminate",
            Self::ToolCallCompleted { .. } => "tool.call_completed",
            Self::ToolCallAborted { .. } => "tool.call_aborted",
            Self::StepCompleted { .. } => "step.completed",
            Self::TurnCompleted { .. } => "turn.completed",
            Self::TurnCancelled { .. } => "turn.cancelled",
            Self::CheckpointRecorded { .. } => "checkpoint.recorded",
            Self::ContextEpochOpened { .. } => "context_epoch.opened",
            Self::ContextEpochCompacted { .. } => "context_epoch.compacted",
            Self::ProjectRewound { .. } => "project.rewound",
            Self::BudgetExhausted { .. } => "budget.exhausted",
            Self::ExtensionFact { .. } => "extension.fact",
        }
    }

    /// 校验本条事实内所有 `PayloadOrCas::Inline` 均未越过 64 KiB 红线。
    pub fn validate_inline_limits(&self) -> Result<(), StorageError> {
        match self {
            Self::UserInputAccepted { content, .. } => content.validate_size(),
            Self::LlmCallCommitted {
                assistant_text,
                reasoning,
                tool_calls,
                ..
            } => {
                assistant_text.validate_size()?;
                if let Some(r) = reasoning {
                    r.validate_size()?;
                }
                for tc in tool_calls {
                    tc.arguments.validate_size()?;
                }
                Ok(())
            }
            Self::ToolCallPlanned { arguments, .. } => arguments.validate_size(),
            Self::ToolCallCompleted { output, .. } => output.validate_size(),
            Self::ToolCallAborted { partial_output, .. } => {
                if let Some(p) = partial_output {
                    p.validate_size()?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// 提取本条事实直接引用的全部 CAS `blake3` 哈希（去重保序），写入 `facts.cas_refs_json`。
    pub fn collect_cas_refs(&self) -> Vec<String> {
        let mut refs = Vec::new();
        let mut push = |hash: &str| {
            if !refs.iter().any(|h: &String| h == hash) {
                refs.push(hash.to_owned());
            }
        };

        match self {
            Self::UserInputAccepted {
                content,
                attachments,
                ..
            } => {
                if let Some(h) = content.cas_hash() {
                    push(h);
                }
                for a in attachments {
                    push(&a.blake3);
                }
            }
            Self::LlmCallCommitted {
                assistant_text,
                reasoning,
                tool_calls,
                ..
            } => {
                if let Some(h) = assistant_text.cas_hash() {
                    push(h);
                }
                if let Some(h) = reasoning.as_ref().and_then(PayloadOrCas::cas_hash) {
                    push(h);
                }
                for tc in tool_calls {
                    if let Some(h) = tc.arguments.cas_hash() {
                        push(h);
                    }
                }
            }
            Self::ToolCallPlanned { arguments, .. } => {
                if let Some(h) = arguments.cas_hash() {
                    push(h);
                }
            }
            Self::ToolCallCompleted { output, .. } => {
                if let Some(h) = output.cas_hash() {
                    push(h);
                }
            }
            Self::ToolCallAborted { partial_output, .. } => {
                if let Some(h) = partial_output.as_ref().and_then(PayloadOrCas::cas_hash) {
                    push(h);
                }
            }
            Self::CheckpointRecorded { anchor, .. } => {
                if anchor.backend == SnapshotBackend::CasManifest {
                    push(&anchor.object_ref);
                }
            }
            Self::ContextEpochOpened {
                manifest,
                handoff_cas_ref,
                rollup,
                ..
            } => {
                push(&manifest.harness_config_hash);
                push(&manifest.tool_manifest_hash);
                if let Some(h) = handoff_cas_ref {
                    push(&h.blake3);
                }
                // ~keep 扩展区中保存的 64 位十六进制引用（如压缩审计）同样纳入 GC 标记与受限读取归属校验。
                for value in rollup.extensions.values() {
                    collect_extension_cas_hashes(value, &mut push);
                }
            }
            Self::ContextEpochCompacted {
                handoff_cas_ref, ..
            } => {
                push(&handoff_cas_ref.blake3);
            }
            Self::ExtensionFact { cas_refs, .. } => {
                for r in cas_refs {
                    push(&r.blake3);
                }
            }
            _ => {}
        }

        refs
    }
}

fn collect_extension_cas_hashes(value: &serde_json::Value, push: &mut dyn FnMut(&str)) {
    match value {
        serde_json::Value::String(text) => {
            if text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                push(text);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_extension_cas_hashes(item, push);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values() {
                collect_extension_cas_hashes(item, push);
            }
        }
        _ => {}
    }
}

/// `[[EphemeralDelta]]`：绝不分配序号、绝不写入 `facts` 表，仅走纯内存广播且背压可丢弃。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EphemeralDelta {
    AssistantTextDelta {
        thread_id: ThreadId,
        correlation_id: CorrelationId,
        step_index: u32,
        delta: String,
    },
    ReasoningDelta {
        thread_id: ThreadId,
        correlation_id: CorrelationId,
        step_index: u32,
        delta: String,
    },
    ToolOutputChunk {
        thread_id: ThreadId,
        correlation_id: CorrelationId,
        tool_call_id: ToolCallId,
        stream: OutputStream,
        chunk: String,
        offset_bytes: u64,
    },
    TaskHeartbeat {
        thread_id: ThreadId,
        correlation_id: CorrelationId,
        phase: String,
        elapsed_ms: u64,
        rss_bytes: Option<u64>,
    },
    ClientPresence {
        thread_id: ThreadId,
        client_id: String,
        client_kind: String,
        status: PresenceStatus,
    },
    MeterUpdated {
        thread_id: ThreadId,
        meter: ResourceMeter,
    },
}

impl EphemeralDelta {
    /// 返回该瞬态增量所属的 `[[Thread]]` 标识，供多客户端传输层按线程过滤。
    pub fn thread_id(&self) -> &ThreadId {
        match self {
            Self::AssistantTextDelta { thread_id, .. }
            | Self::ReasoningDelta { thread_id, .. }
            | Self::ToolOutputChunk { thread_id, .. }
            | Self::TaskHeartbeat { thread_id, .. }
            | Self::ClientPresence { thread_id, .. }
            | Self::MeterUpdated { thread_id, .. } => thread_id,
        }
    }
}

/// 面向用户与外部协议的 `[[Session]]` 纯读投影，可 1:1 或 1:N 托管内部 `[[Thread]]`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionView {
    pub session_id: SessionId,
    pub primary_thread_id: ThreadId,
    pub thread_ids: Vec<ThreadId>,
    pub project_root: PathBuf,
    #[serde(default)]
    pub title: Option<String>,
}

/// 工具副作用分级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideEffectClass {
    /// 纯只读工具，不改变外部或文件系统状态。
    ReadOnly,
    /// 修改当前项目目录内文件。
    ProjectWrite,
    /// 可能影响项目外部状态（如命令执行、网络、外部服务）。
    ExternalSideEffect,
}

/// 子进程输出流通道分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// 客户端在线附着状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceStatus {
    Attached,
    Detached,
}

/// `[[DecisionGate]]` 挂起请求类别。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionRequestKind {
    ToolExecution,
    DriverEscalation,
    McpElicitation,
    IndeterminateRecovery,
    WorkspaceCommit,
}

/// `[[DecisionGate]]` 决策终态载体。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DecisionOutcome {
    Approved {
        #[serde(default)]
        grant: Option<DecisionGrant>,
    },
    Denied,
    Expired,
    Invalidated {
        reason: InvalidationReason,
    },
    RecoveryResolved {
        resolution: RecoveryResolution,
    },
}

/// 挂起决策在唤醒前复核失败的原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum InvalidationReason {
    PolicyHashChanged { expected: String, actual: String },
    BudgetExhausted,
    ThreadCancelled,
}

/// 崩溃不确定态人工裁决选项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RecoveryResolution {
    MarkCompleted { summary: String },
    MarkAborted,
    ReplanAfterVerify,
}

/// 工具中止原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbortReason {
    Cancelled,
    DecisionDenied,
    DecisionExpired,
    DecisionInvalidated,
    Timeout,
    DriverError,
    CrashRecoveryAborted,
}

/// 硬熔断器触发原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum FuseTripReason {
    TokenBudgetExceeded,
    CostBudgetExceeded,
    MaxStepsExceeded,
    MaxWallTimeExceeded,
    ConsecutiveFailuresExceeded { count: u32 },
    MaxRetriesExceeded { count: u32 },
}

/// 厂商无关的模型结束原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum FinishReason {
    Stop,
    ToolUse,
    Length,
    ContentFilter,
    Other { detail: String },
}

/// 令牌与费用计量（微美元整数计费，杜绝浮点漂移）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
    #[serde(default)]
    pub cost_micros: u64,
}

/// 模型提出的工具调用计划项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedToolProposal {
    pub tool_call_id: ToolCallId,
    pub wire_name: String,
    pub arguments: PayloadOrCas,
}

/// 检查点拍摄原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointReason {
    TurnStart,
    TurnEnd,
    TurnCancelled,
    PreRewindSafety,
    PreDriverCommit,
    CrashRecoveryProbe,
    Manual,
}

/// 开启新 `[[ContextEpoch]]` 的触发原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpochOpenReason {
    Initial,
    ModelOrConfigSwitch,
    ToolManifestChanged,
    Compacted,
    IdleCacheRefresh,
}

/// 上下文压缩策略分类。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionStrategy {
    ToolResultClearing,
    SummaryAndRehydrate,
}

/// 文件回退范围。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RewindScope {
    FullProject,
    SelectedPaths { paths: Vec<PathBuf> },
}

/// 资源仪表快照（面向 Frontier 模型 Meter 与 UI 底部状态栏）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceMeter {
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cached_tokens: u64,
    pub total_cost_micros: u64,
    pub active_context_tokens_est: u64,
    #[serde(default)]
    pub context_window_limit: Option<u64>,
    pub elapsed_ms: u64,
    #[serde(default)]
    pub remaining_cost_micros: Option<u64>,
    #[serde(default)]
    pub remaining_tokens: Option<u64>,
}

/// 跨缝面授权载荷（由 `[[DecisionGate]]` 签发，由 `ExecDriver::apply_grant` 单向消费）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionGrant {
    pub decision_token: DecisionToken,
    pub policy_hash: String,
    pub scope: GrantScope,
    #[serde(default)]
    pub metadata: BTreeMap<String, serde_json::Value>,
}

/// 授权有效期范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantScope {
    Once,
    ThreadLease,
}
