//! 宿主原语：JS 沙箱唯一可触达的 Rust 能力面（`exec` / `fs` / `cas`）。

pub mod cas;
pub mod exec;
pub mod fs;
pub mod path_guard;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::{
    CasRef, CasStore, CorrelationId, EphemeralDelta, ExecDriver, IdempotencyKey, ThreadId,
    ToolCallId, ToolExecContext,
};

/// SDK 升级请求类型的语义别名，供 `DecisionRequired` 携带结构化载荷。
pub type DecisionEscalation = xylitol_sdk::EscalationRequest;

/// 宿主原语资源上限（全部可由宿主配置覆盖）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimitiveLimits {
    pub fs_read_default_bytes: usize,
    pub fs_read_hard_bytes: usize,
    pub fs_write_hard_bytes: usize,
    pub fs_list_default_entries: usize,
    pub fs_list_hard_entries: usize,
    pub fs_glob_hard_results: usize,
    pub fs_search_default_matches: usize,
    pub fs_search_hard_matches: usize,
    pub cas_get_hard_bytes: usize,
    pub cas_put_hard_bytes: usize,
    pub exec_default_timeout_ms: u64,
    pub exec_max_timeout_ms: u64,
}

impl Default for PrimitiveLimits {
    fn default() -> Self {
        Self {
            fs_read_default_bytes: 256 * 1024,
            fs_read_hard_bytes: 1024 * 1024,
            fs_write_hard_bytes: 4 * 1024 * 1024,
            fs_list_default_entries: 500,
            fs_list_hard_entries: 2000,
            fs_glob_hard_results: 2000,
            fs_search_default_matches: 200,
            fs_search_hard_matches: 1000,
            cas_get_hard_bytes: 256 * 1024,
            cas_put_hard_bytes: 4 * 1024 * 1024,
            exec_default_timeout_ms: 30_000,
            exec_max_timeout_ms: 300_000,
        }
    }
}

/// 宿主原语统一结构化错误；`code()` 直接作为桥接错误载荷返回给 JS。
#[derive(Debug, Error)]
pub enum PrimitiveError {
    #[error("path resolves outside the project root: {0}")]
    PathOutsideProjectRoot(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    #[error("filesystem error: {0}")]
    Io(String),
    #[error("execution error: {0}")]
    Exec(String),
    #[error("content-addressed storage error: {0}")]
    Cas(String),
    #[error("decision required: {0:?}")]
    DecisionRequired(Box<DecisionEscalation>),
    #[error("operation cancelled")]
    Cancelled,
}

impl PrimitiveError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::PathOutsideProjectRoot(_) => "PATH_OUTSIDE_PROJECT_ROOT",
            Self::InvalidArgument(_) => "INVALID_ARGUMENT",
            Self::NotFound(_) => "NOT_FOUND",
            Self::LimitExceeded(_) => "LIMIT_EXCEEDED",
            Self::Io(_) => "IO_ERROR",
            Self::Exec(_) => "EXEC_ERROR",
            Self::Cas(_) => "CAS_ERROR",
            Self::DecisionRequired(_) => "DECISION_REQUIRED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::DecisionRequired(escalation) => serde_json::json!({
                "code": self.code(),
                "message": "decision required",
                "escalation": escalation.as_ref(),
            }),
            _ => serde_json::json!({
                "code": self.code(),
                "message": self.to_string(),
            }),
        }
    }
}

/// 一次被 `host.fs.read` / `host.fs.write` 成功触碰的文件基线。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TouchedFileEvent {
    pub thread_id: ThreadId,
    pub rel_path: PathBuf,
    pub baseline_cas_ref: Option<CasRef>,
    pub stat_mtime_ns: i128,
    pub stat_len: u64,
    pub content_hash: String,
}

/// 由组合根注入的文件漂移登记回调（例如转发到 `FileDriftSensor::record_touched_file`）。
pub type TouchedFileRecorder = Arc<dyn Fn(TouchedFileEvent) + Send + Sync>;

/// 单次宿主原语执行的只读上下文；所有路径都锚定 `effective_project_root`。
#[derive(Clone)]
pub struct PrimitiveContext {
    pub effective_project_root: PathBuf,
    pub exec_driver: Arc<dyn ExecDriver>,
    pub cas: Arc<dyn CasStore>,
    pub delta_tx: mpsc::Sender<EphemeralDelta>,
    pub cancel: CancellationToken,
    pub thread_id: ThreadId,
    pub correlation_id: CorrelationId,
    pub tool_call_id: ToolCallId,
    pub exec_idempotency_key: IdempotencyKey,
    pub sub_call_seq: Arc<AtomicU64>,
}

impl PrimitiveContext {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        effective_project_root: PathBuf,
        exec_driver: Arc<dyn ExecDriver>,
        cas: Arc<dyn CasStore>,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
        thread_id: ThreadId,
        correlation_id: CorrelationId,
        tool_call_id: ToolCallId,
        exec_idempotency_key: IdempotencyKey,
    ) -> Self {
        Self {
            effective_project_root,
            exec_driver,
            cas,
            delta_tx,
            cancel,
            thread_id,
            correlation_id,
            tool_call_id,
            exec_idempotency_key,
            sub_call_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn from_tool_exec_ctx(ctx: &ToolExecContext) -> Self {
        Self::new(
            ctx.effective_project_root.clone(),
            Arc::clone(&ctx.exec_driver),
            Arc::clone(&ctx.cas),
            ctx.delta_tx.clone(),
            ctx.cancel.clone(),
            ctx.thread_id.clone(),
            ctx.correlation_id.clone(),
            ctx.tool_call_id.clone(),
            ctx.exec_idempotency_key.clone(),
        )
    }

    pub fn next_sub_idempotency_key(&self) -> IdempotencyKey {
        let seq = self.sub_call_seq.fetch_add(1, Ordering::Relaxed);
        IdempotencyKey::from(format!("{}:sub:{seq}", self.exec_idempotency_key.0))
    }
}

impl From<ToolExecContext> for PrimitiveContext {
    fn from(ctx: ToolExecContext) -> Self {
        Self::from_tool_exec_ctx(&ctx)
    }
}

/// 宿主原语集合：熔断路径守卫、大小围栏与可选文件漂移登记。
pub struct HostPrimitives {
    limits: PrimitiveLimits,
    touched_file_recorder: Option<TouchedFileRecorder>,
}

impl HostPrimitives {
    pub fn new() -> Self {
        Self::with_limits(PrimitiveLimits::default())
    }

    pub fn with_limits(limits: PrimitiveLimits) -> Self {
        Self {
            limits,
            touched_file_recorder: None,
        }
    }

    pub fn with_touched_file_recorder(mut self, recorder: TouchedFileRecorder) -> Self {
        self.touched_file_recorder = Some(recorder);
        self
    }

    pub fn limits(&self) -> &PrimitiveLimits {
        &self.limits
    }

    pub(crate) fn record_touched_file(&self, event: TouchedFileEvent) {
        if let Some(recorder) = &self.touched_file_recorder {
            recorder(event);
        }
    }
}

impl Default for HostPrimitives {
    fn default() -> Self {
        Self::new()
    }
}
