//! T0 核心端口 Trait（全对象安全，供 `xylitol-core` 零实现依赖编排）。

use crate::errors::*;
use crate::facts::*;
use crate::ids::*;
use crate::refs::*;
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// 写入一条 `[[Fact]]` 的原子命令。
#[derive(Debug, Clone)]
pub struct AppendFactCommand {
    pub thread_id: ThreadId,
    /// OCC 乐观锁：创建 `[[Thread]]` 时必须为 0，其余为期望的当前 `head_thread_seq`。
    pub expected_thread_seq: u64,
    pub fact_id: FactId,
    pub schema_version: u32,
    pub causation_id: Option<FactId>,
    pub correlation_id: CorrelationId,
    pub idempotency_key: Option<IdempotencyKey>,
    pub created_at_ms: i64,
    pub payload: Fact,
}

/// 账本提交回执。
#[derive(Debug, Clone)]
pub struct AppendReceipt {
    pub envelope: FactEnvelope,
    /// 若命中 `idempotency_key` 短路，返回已落盘记录，内核不得重复广播。
    pub was_duplicate: bool,
}

/// 内部单写者 `[[Thread]]` 的运行状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    Idle,
    Running,
    WaitingDecision,
    NeedsRecovery,
    BudgetExhausted,
    Archived,
}

impl ThreadStatus {
    /// 转换为 SQLite `threads.status` 规范文本值。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::WaitingDecision => "waiting_decision",
            Self::NeedsRecovery => "needs_recovery",
            Self::BudgetExhausted => "budget_exhausted",
            Self::Archived => "archived",
        }
    }

    /// 从 SQLite `threads.status` 文本解析。
    pub fn parse(raw: &str) -> Result<Self, StorageError> {
        match raw {
            "idle" => Ok(Self::Idle),
            "running" => Ok(Self::Running),
            "waiting_decision" => Ok(Self::WaitingDecision),
            "needs_recovery" => Ok(Self::NeedsRecovery),
            "budget_exhausted" => Ok(Self::BudgetExhausted),
            "archived" => Ok(Self::Archived),
            other => Err(StorageError::Backend(format!(
                "unknown thread status `{other}`"
            ))),
        }
    }
}

/// `threads` 表同事务内联热投影。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ThreadProjection {
    pub thread_id: ThreadId,
    pub session_id: Option<SessionId>,
    pub project_root: PathBuf,
    pub worktree_path: Option<PathBuf>,
    pub parent_thread_id: Option<ThreadId>,
    pub fork_at_seq: Option<u64>,
    pub status: ThreadStatus,
    pub head_thread_seq: u64,
    pub active_epoch_id: Option<EpochId>,
    pub active_correlation_id: Option<CorrelationId>,
    pub last_checkpoint_id: Option<CheckpointId>,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cached_tokens: u64,
    pub total_cost_micros: u64,
    pub consecutive_failures: u32,
    pub title: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl ThreadProjection {
    /// 返回用于文件与写锁协调的本地工作目录（显式绑定 worktree 时优先使用 worktree）。
    pub fn effective_local_dir(&self) -> &Path {
        self.worktree_path
            .as_deref()
            .unwrap_or(self.project_root.as_path())
    }
}

/// `context_epochs` 表同事务内联热投影。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ContextEpochProjection {
    pub epoch_id: EpochId,
    pub thread_id: ThreadId,
    pub epoch_index: u32,
    pub model_id: String,
    pub manifest: EpochManifest,
    pub handoff_cas_hash: Option<String>,
    pub rollup: EpochRollup,
    pub start_seq: u64,
    pub end_seq: Option<u64>,
    pub status: String,
    pub created_at_ms: i64,
    pub closed_at_ms: Option<i64>,
}

/// `pending_decisions` 表同事务内联热投影。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PendingDecisionProjection {
    pub decision_token: DecisionToken,
    pub thread_id: ThreadId,
    pub tool_call_id: Option<ToolCallId>,
    pub request_fact_id: FactId,
    pub correlation_id: CorrelationId,
    pub policy_hash: String,
    pub request_kind: DecisionRequestKind,
    pub request_summary: serde_json::Value,
    pub status: String,
    pub expires_at_ms: i64,
    pub created_at_ms: i64,
}

/// 崩溃恢复扫描命中的未闭合 `ToolCallPlanned`。
#[derive(Debug, Clone)]
pub struct UnclosedToolCall {
    pub thread_id: ThreadId,
    pub planned_fact: StoredFact,
    pub tool_call_id: ToolCallId,
    pub idempotency_key: IdempotencyKey,
    pub wire_name: String,
    pub side_effect: SideEffectClass,
    pub idempotent_hint: bool,
}

/// `[[Thread]]` 列表查询过滤条件。
#[derive(Debug, Clone, Default)]
pub struct ThreadFilter {
    pub project_root: Option<PathBuf>,
    pub session_id: Option<SessionId>,
    pub include_archived: bool,
    pub limit: usize,
}

/// FTS5 检索查询参数。
#[derive(Debug, Clone)]
pub struct FtsQuery {
    pub thread_id: Option<ThreadId>,
    pub query: String,
    pub limit: usize,
}

/// FTS5 命中结果。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FtsHit {
    pub thread_id: ThreadId,
    pub fact_id: FactId,
    pub global_seq: u64,
    pub source_kind: String,
    pub snippet: String,
    pub rank: f64,
}

/// 单写者事实账本与内联热投影存储端口。
#[async_trait]
pub trait FactStore: Send + Sync {
    /// 原子执行：幂等短路 -> OCC 校验 -> 写 `facts` 与内联热投影 -> `tx.commit()`。
    async fn append(&self, cmd: AppendFactCommand) -> Result<AppendReceipt, StorageError>;

    /// 同事务批量原子提交（如 `ContextEpochCompacted` + `ContextEpochOpened`）。
    async fn append_batch(
        &self,
        cmds: Vec<AppendFactCommand>,
    ) -> Result<Vec<AppendReceipt>, StorageError>;

    /// 按全局序号增量拉取（供两阶段 Cursor Catch-up 与异步投影器使用）。
    async fn read_from_global_seq(
        &self,
        after_global_seq: u64,
        limit: usize,
    ) -> Result<Vec<StoredFact>, StorageError>;

    /// 按单条 `[[Thread]]` 的 `thread_seq` 拉取事实。
    async fn read_thread_facts(
        &self,
        thread_id: &ThreadId,
        after_thread_seq: u64,
        limit: usize,
    ) -> Result<Vec<StoredFact>, StorageError>;

    /// 读取单条 `[[Thread]]` 投影。
    async fn get_thread(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<ThreadProjection>, StorageError>;

    /// 列出符合条件的 `[[Thread]]`。
    async fn list_threads(
        &self,
        filter: ThreadFilter,
    ) -> Result<Vec<ThreadProjection>, StorageError>;

    /// 读取指定 `[[Thread]]` 当前活跃的 `[[ContextEpoch]]`。
    async fn get_active_epoch(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<ContextEpochProjection>, StorageError>;

    /// 按令牌查询挂起决策。
    async fn get_pending_decision(
        &self,
        token: &DecisionToken,
    ) -> Result<Option<PendingDecisionProjection>, StorageError>;

    /// 列出全部或指定 `[[Thread]]` 的待处理决策。
    async fn list_pending_decisions(
        &self,
        thread_id: Option<&ThreadId>,
    ) -> Result<Vec<PendingDecisionProjection>, StorageError>;

    /// 崩溃恢复核心查询：仅扫描处于 `running` / `waiting_decision` / `needs_recovery` 状态的
    /// `[[Thread]]` 自最近 `TurnStarted` 起的尾部事件，找出未闭合的 `ToolCallPlanned`。
    async fn find_unclosed_tool_calls(
        &self,
        thread_id: Option<&ThreadId>,
    ) -> Result<Vec<UnclosedToolCall>, StorageError>;

    /// 查找所有已超时但仍为 `pending` 的决策请求，供周期扫描以事实收口。
    async fn list_expired_decisions(
        &self,
        now_ms: i64,
    ) -> Result<Vec<PendingDecisionProjection>, StorageError>;

    /// 读取异步 Catch-Up Projector 游标。
    async fn get_projector_checkpoint(&self, projector_name: &str) -> Result<u64, StorageError>;

    /// 推进异步 Catch-Up Projector 游标。
    async fn advance_projector_checkpoint(
        &self,
        projector_name: &str,
        last_global_seq: u64,
    ) -> Result<(), StorageError>;

    /// 写入 FTS5 索引（实现层必须在 Rust 中硬截断至 `<= 8,192` Unicode 字符）。
    async fn upsert_fts_entry(
        &self,
        thread_id: &ThreadId,
        fact_id: &FactId,
        global_seq: u64,
        source_kind: &str,
        text: &str,
    ) -> Result<(), StorageError>;

    /// 检索 FTS5 历史记忆。
    async fn search_fts(&self, query: &FtsQuery) -> Result<Vec<FtsHit>, StorageError>;
}

/// 纯异步字节流接口（零 HTTP / 传输框架依赖泄漏）。
pub type ByteChunkStream =
    Pin<Box<dyn futures_core::Stream<Item = Result<Vec<u8>, ExecDriverError>> + Send>>;

/// 离线 Mark-and-Sweep GC 执行报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    pub reachable_blobs: usize,
    pub deleted_db_rows: usize,
    pub deleted_disk_files: usize,
    pub deleted_orphan_tmp_files: usize,
    pub reclaimed_bytes: u64,
}

/// 64 KiB 分层 BLAKE3/Zstd 内容寻址存储端口。
#[async_trait]
pub trait CasStore: Send + Sync {
    /// 写入完整字节切片（`<= 64 KiB` 走 inline，`> 64 KiB` 先原子落盘 `.zst`）。
    async fn put_bytes(&self, bytes: &[u8], content_type: &str) -> Result<CasRef, StorageError>;

    /// 流式入库，兼容大输出与远程沙箱流式传输且保持恒定内存占用。
    async fn put_stream(
        &self,
        stream: ByteChunkStream,
        content_type: &str,
    ) -> Result<CasRef, StorageError>;

    /// 零拷贝接管本地临时文件，校验哈希并原子 `rename` 进 `blobs/<prefix>/<blake3>.zst`。
    async fn adopt_local_temp_file(
        &self,
        temp_path: &Path,
        expected_blake3: &str,
        already_zstd: bool,
        content_type: &str,
    ) -> Result<CasRef, StorageError>;

    /// 按 `blake3` 哈希读取原始未压缩字节。
    async fn get_bytes(&self, blake3: &str) -> Result<Option<Vec<u8>>, StorageError>;

    /// 判断指定 `blake3` 对象是否存在。
    async fn exists(&self, blake3: &str) -> Result<bool, StorageError>;

    /// 离线或空闲期 Mark-and-Sweep 可达性回收（无脆弱 `ref_count`）。
    async fn mark_and_sweep_gc(&self, grace_period: Duration) -> Result<GcReport, StorageError>;
}

/// 项目快照拍摄请求。
#[derive(Debug, Clone)]
pub struct SnapshotCaptureRequest {
    pub thread_id: ThreadId,
    pub effective_project_root: PathBuf,
    pub thread_seq: u64,
    pub parent_anchor: Option<SnapshotAnchor>,
}

/// 项目快照回退请求。
#[derive(Debug, Clone)]
pub struct SnapshotRewindRequest {
    pub thread_id: ThreadId,
    pub effective_project_root: PathBuf,
    pub target_anchor: SnapshotAnchor,
    pub scope: RewindScope,
}

/// 项目快照回退回执。
#[derive(Debug, Clone)]
pub struct SnapshotRewindReceipt {
    pub restored_anchor: SnapshotAnchor,
    pub diff_summary: ProjectDiffSummary,
}

/// 项目文件检查点与回退驱动端口（Git 影子索引或非 Git CAS 清单降级）。
#[async_trait]
pub trait SnapshotDriver: Send + Sync {
    /// 拍摄当前项目目录的不可变快照（绝不干扰用户暂存区与 `HEAD`）。
    async fn capture(&self, req: SnapshotCaptureRequest) -> Result<SnapshotAnchor, StorageError>;

    /// 将项目目录恢复到目标快照，并返回文件变更摘要。
    async fn rewind(
        &self,
        req: SnapshotRewindRequest,
    ) -> Result<SnapshotRewindReceipt, StorageError>;

    /// 计算两个快照之间的文件差异摘要。
    async fn diff_summary(
        &self,
        effective_project_root: &Path,
        from: &SnapshotAnchor,
        to: &SnapshotAnchor,
    ) -> Result<ProjectDiffSummary, StorageError>;
}

/// 命令规格。
#[derive(Debug, Clone)]
pub enum CommandSpec {
    /// 直接按参数数组启动可执行程序。
    Argv { program: String, args: Vec<String> },
    /// 通过系统 Shell 执行脚本文本。
    Shell { script: String },
}

/// 因果追踪上下文。
#[derive(Debug, Clone)]
pub struct TraceContext {
    pub correlation_id: CorrelationId,
    pub causation_id: Option<FactId>,
}

/// `ExecDriver` 命令执行请求。
#[derive(Debug, Clone)]
pub struct ExecRequest {
    /// 单次执行尝试的幂等键（审批重跑时按 `"{tool_call_id}:attempt:{attempt_no}"` 递增）。
    pub idempotency_key: IdempotencyKey,
    pub thread_id: ThreadId,
    pub project_root: PathBuf,
    pub command: CommandSpec,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub timeout: Duration,
    pub trace_ctx: TraceContext,
}

/// `ExecDriver` 实时输出瞬态片段（仅进纯内存总线，绝不写库）。
#[derive(Debug, Clone)]
pub struct EphemeralExecDelta {
    pub stream: OutputStream,
    pub chunk: String,
    pub offset_bytes: u64,
}

/// 传输无关的大输出（`> 64 KiB`）溢写抽象，兼顾本地 UDS 零拷贝与远程 HTTP 流式入 CAS。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutputSpill {
    LocalTempFile {
        path: PathBuf,
        blake3: String,
        total_bytes: u64,
        already_zstd: bool,
    },
    CasRef(CasRef),
    RemoteHandle {
        handle_id: String,
        blake3: String,
        total_bytes: u64,
    },
}

/// 命令执行回执。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ExecReceipt {
    pub exit_code: Option<i32>,
    /// 不超过 64 KiB 的内联输出或预览文本。
    pub inline_or_preview: String,
    pub spill: Option<OutputSpill>,
    pub duration_ms: u64,
    pub timed_out: bool,
}

/// 越界升级或交互确认请求载荷。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EscalationRequest {
    pub decision_token: DecisionToken,
    pub policy_hash: String,
    pub request_kind: DecisionRequestKind,
    pub violation_summary: serde_json::Value,
    pub suggested_grant: Option<DecisionGrant>,
    pub expires_at_ms: i64,
}

/// `ExecDriver` 三态执行结果（单向解耦 `[[DecisionGate]]`）。
#[derive(Debug, Clone)]
pub enum ExecOutcome {
    Completed(ExecReceipt),
    Aborted(ExecReceipt),
    NeedsDecision(EscalationRequest),
}

/// 崩溃恢复幂等探测结果。
#[derive(Debug, Clone)]
pub enum ExecInspectState {
    Unknown,
    Running { external_exec_id: Option<String> },
    Completed(ExecReceipt),
    Aborted(ExecReceipt),
}

/// 影子工作区回写请求（V1 直通模式为 no-op）。
#[derive(Debug, Clone)]
pub struct WorkspaceCommitRequest {
    pub thread_id: ThreadId,
    pub project_root: PathBuf,
    pub expected_base_head: Option<String>,
}

/// 影子工作区回写结果。
#[derive(Debug, Clone)]
pub enum WorkspaceCommitOutcome {
    NoOp,
    Committed { diff: ProjectDiffSummary },
    NeedsDecision(EscalationRequest),
    Conflict { conflicting_paths: Vec<PathBuf> },
}

/// 统一执行驱动缝面（`ExecDriver`）：命令与文件视图同源、三态返回、幂等探测、传输无关大输出溢写。
///
/// 铁律：严禁在 `ExecDriver` 内部反向持有或直接调用 `[[DecisionGate]]`。
#[async_trait]
pub trait ExecDriver: Send + Sync {
    /// 解析当前 `[[Thread]]` 在执行边界内生效的项目根，防止内置文件工具与未来 `cow_shadow` 沙箱脑裂。
    async fn resolve_project_root(
        &self,
        thread_id: &ThreadId,
        project_root: &Path,
    ) -> Result<PathBuf, ExecDriverError>;

    /// 可选影子工作区回写钩子；V1 `DirectLocalExecutor` 返回 `WorkspaceCommitOutcome::NoOp`。
    async fn commit_workspace(
        &self,
        req: WorkspaceCommitRequest,
    ) -> Result<WorkspaceCommitOutcome, ExecDriverError>;

    /// 执行外部命令，流式输出仅经 `delta_tx` 推送，协作取消须回收整个进程组。
    async fn execute(
        &self,
        req: ExecRequest,
        delta_tx: mpsc::Sender<EphemeralExecDelta>,
        cancel: CancellationToken,
    ) -> Result<ExecOutcome, ExecDriverError>;

    /// 崩溃恢复幂等探测（对应未闭合的 `ToolCallPlanned`）。
    async fn inspect(
        &self,
        idempotency_key: &IdempotencyKey,
    ) -> Result<ExecInspectState, ExecDriverError>;

    /// 接收内核单向下发的授权（V1 `DirectLocalExecutor` 为 no-op）。
    async fn apply_grant(&self, grant: DecisionGrant) -> Result<(), ExecDriverError>;

    /// 打开远端或本地溢写对象的纯字节流，使 `xylitol-core` 零 HTTP 依赖地灌入 `CasStore`。
    async fn open_spill_stream(
        &self,
        spill: &OutputSpill,
    ) -> Result<ByteChunkStream, ExecDriverError>;
}

/// `[[DecisionGate]]` 评估请求。
#[derive(Debug, Clone)]
pub struct GateRequest {
    pub thread_id: ThreadId,
    pub tool_call_id: Option<ToolCallId>,
    pub wire_name: Option<String>,
    pub side_effect: SideEffectClass,
    pub summary: serde_json::Value,
}

/// `[[DecisionGate]]` 评估裁决。
#[derive(Debug, Clone)]
pub enum GateVerdict {
    Allow { policy_hash: String },
    Deny { reason: String },
    Suspend(EscalationRequest),
}

/// 唤醒前策略与预算复核结果。
#[derive(Debug, Clone)]
pub enum ResumeVerification {
    Approved { grant: Option<DecisionGrant> },
    Denied { reason: String },
    Expired,
    PolicyChanged { expected: String, actual: String },
    BudgetExhausted,
    RecoveryResolved { resolution: RecoveryResolution },
}

/// `[[DecisionGate]]` 零算力挂起与唤醒复核缝面（V1 默认 `AutoAllowGate` 零开销放行）。
#[async_trait]
pub trait DecisionGate: Send + Sync {
    /// 是否需要对只读工具调用同样执行门控评估；默认跳过只读以保证零开销。
    fn inspects_read_only(&self) -> bool {
        false
    }

    /// 获取当前生效策略的规范化 BLAKE3 哈希。
    async fn current_policy_hash(&self, thread_id: &ThreadId) -> Result<String, GateError>;

    /// 评估是否放行、拒绝或提交请求事实零算力挂起。
    async fn evaluate(&self, req: GateRequest) -> Result<GateVerdict, GateError>;

    /// 唤醒前强制复核策略哈希、过期时间与预算。
    async fn verify_resume(
        &self,
        pending: &PendingDecisionProjection,
        outcome: &DecisionOutcome,
        current_policy_hash: &str,
        now_ms: i64,
        budget_remaining: bool,
    ) -> Result<ResumeVerification, GateError>;
}

/// 厂商无关的模型调用请求（纯函数投影产物）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LlmRequest {
    pub fingerprint: CachePrefixFingerprint,
    pub system_blocks: Vec<String>,
    pub messages: Vec<ProviderMessage>,
    pub tools: Vec<ToolDescriptor>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub provider_options: BTreeMap<String, serde_json::Value>,
    /// 编码期保留的不可变消息前缀边界：前 N 条消息在方言编码后不得被尾部消息改写，
    /// 厂商缓存断点仍锚定原前缀；缺省表示无额外边界，由方言归一化按原规则处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub immutable_prefix_messages: Option<usize>,
}

/// 厂商无关的消息视图。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum ProviderMessage {
    User {
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<CasRef>,
    },
    Assistant {
        content: String,
        #[serde(default)]
        tool_calls: Vec<ProviderToolCall>,
    },
    ToolResult {
        tool_call_id: ToolCallId,
        wire_name: String,
        is_error: bool,
        content: String,
    },
    /// 跨模型重投影时折叠已移除或不兼容的历史工具调用，避免上游报 HTTP 400。
    ReadOnlyHistoricalFact { label: String, body: String },
}

/// 模型返回的工具调用提案。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProviderToolCall {
    pub tool_call_id: ToolCallId,
    pub wire_name: String,
    pub arguments_json: String,
}

/// 厂商无关的模型响应。
#[derive(Debug, Clone)]
pub struct LlmResponse {
    pub model_id: String,
    pub assistant_text: String,
    pub reasoning: Option<String>,
    pub tool_calls: Vec<ProviderToolCall>,
    pub usage: TokenUsage,
    pub finish_reason: FinishReason,
}

/// 基类模型提供方端口（由 `xylitol-providers` 实现，内核零厂商依赖）。
#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn provider_id(&self) -> &str;

    async fn complete(
        &self,
        req: LlmRequest,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError>;
}

/// 工具执行上下文（已解析同源项目根并注入端口）。
pub struct ToolExecContext {
    pub thread_id: ThreadId,
    pub correlation_id: CorrelationId,
    pub tool_call_id: ToolCallId,
    /// 当前尝试的执行幂等键（`"{tool_call_id}:attempt:{attempt_no}"`）。
    pub exec_idempotency_key: IdempotencyKey,
    /// 经 `ExecDriver::resolve_project_root` 解析的有效项目根。
    pub effective_project_root: PathBuf,
    pub exec_driver: Arc<dyn ExecDriver>,
    pub cas: Arc<dyn CasStore>,
    pub delta_tx: mpsc::Sender<EphemeralDelta>,
    pub cancel: CancellationToken,
}

/// 工具执行三态结果。
#[derive(Debug, Clone)]
pub enum ToolExecOutput {
    Completed {
        is_error: bool,
        output: PayloadOrCas,
        exit_code: Option<i32>,
    },
    Aborted {
        reason: AbortReason,
        partial_output: Option<PayloadOrCas>,
    },
    NeedsDecision(EscalationRequest),
}

/// 工具端口。
#[async_trait]
pub trait Tool: Send + Sync {
    fn descriptor(&self) -> &ToolDescriptor;

    /// 是否允许在压缩分叉的无账本临时路径中执行；仅纯只读、无嵌套工具调用、
    /// 无 DecisionGate 与事实写入能力的工具可显式开启，默认拒绝。
    fn supports_ephemeral_read_only(&self) -> bool {
        false
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError>;
}

/// 纯函数上下文投影端口：内核仅持接口与默认简单实现。
#[async_trait]
pub trait ContextProjector: Send + Sync {
    async fn project(
        &self,
        thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
        facts: &[FactEnvelope],
        config: &HarnessConfigSnapshot,
        manifest: &ToolManifestSnapshot,
        meter: &ResourceMeter,
    ) -> Result<LlmRequest, CoreError>;
}

/// 用户声明式外部 `Hook` 执行结果（结果先落盘为 `ExtensionFact` 再供续跑投影）。
#[derive(Debug, Clone)]
pub struct HookResult {
    pub hook_id: String,
    pub succeeded: bool,
    pub exit_code: Option<i32>,
    pub output: PayloadOrCas,
    pub duration_ms: u64,
}

/// 用户声明式外部钩子执行器端口（底层走 `ExecDriver`，继承进程组取消与 64 KiB CAS）。
#[async_trait]
pub trait HookRunner: Send + Sync {
    #[allow(clippy::too_many_arguments)]
    async fn run_hook(
        &self,
        spec: &HookSpec,
        thread_id: &ThreadId,
        project_root: &Path,
        trace_ctx: TraceContext,
        env_extra: BTreeMap<String, String>,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<HookResult, HookError>;
}
