//! T0 分层错误定义。

use crate::ids::ThreadId;
use thiserror::Error;

/// 存储底座错误（SQLite WAL、CAS、快照驱动与 FTS）。
#[derive(Debug, Error)]
pub enum StorageError {
    /// 乐观并发控制冲突：期望的 `thread_seq` 与账本头部不一致。
    #[error(
        "thread {thread_id} optimistic concurrency conflict: expected seq {expected}, actual {actual}"
    )]
    ConcurrencyConflict {
        thread_id: ThreadId,
        expected: u64,
        actual: u64,
    },
    /// 目标实体不存在。
    #[error("storage entity not found: {0}")]
    NotFound(String),
    /// 违反数据不变量（例如超 64 KB 未溢写、试图改写不可变项目根或追加表）。
    #[error("storage invariant violated: {0}")]
    InvariantViolation(String),
    /// 底层 I/O 错误。
    #[error("storage io error: {0}")]
    Io(String),
    /// 底层数据库或序列化错误。
    #[error("storage backend error: {0}")]
    Backend(String),
}

/// `ExecDriver` 执行驱动错误。
#[derive(Debug, Error)]
pub enum ExecDriverError {
    /// 目标目录或命令参数非法。
    #[error("invalid execution request: {0}")]
    InvalidRequest(String),
    /// 启动或回收进程组失败。
    #[error("execution process error: {0}")]
    Process(String),
    /// 读取或传输大输出溢写流失败。
    #[error("spill stream error: {0}")]
    Spill(String),
    /// 执行驱动内部故障。
    #[error("execution driver backend error: {0}")]
    Backend(String),
}

/// `[[DecisionGate]]` 决策门错误。
#[derive(Debug, Error)]
pub enum GateError {
    /// 策略解析或校验失败。
    #[error("decision gate policy error: {0}")]
    Policy(String),
    /// 决策门内部故障。
    #[error("decision gate backend error: {0}")]
    Backend(String),
}

/// `ModelProvider` 模型适配错误。
#[derive(Debug, Error)]
pub enum ProviderError {
    /// 调用已响应协作取消。
    #[error("provider call cancelled")]
    Cancelled,
    /// 可重试的瞬态错误（如限流、网络抖动）。
    #[error("transient provider error: {0}")]
    Transient(String),
    /// 不可重试的永久错误（如鉴权失败、非法请求）。
    #[error("fatal provider error: {0}")]
    Fatal(String),
}

/// 工具执行错误。
#[derive(Debug, Error)]
pub enum ToolError {
    /// 工具参数不满足 Schema 或业务约束。
    #[error("invalid tool arguments: {0}")]
    InvalidArguments(String),
    /// 未找到目标工具。
    #[error("unknown tool: {0}")]
    NotFound(String),
    /// 工具执行故障。
    #[error("tool execution error: {0}")]
    Execution(String),
}

/// 用户声明式生命周期钩子错误。
#[derive(Debug, Error)]
pub enum HookError {
    /// 钩子执行失败。
    #[error("hook {hook_id} failed: {message}")]
    Failed { hook_id: String, message: String },
}

/// 读时 Upcasting 与解码错误。
#[derive(Debug, Error)]
pub enum UpcastError {
    /// 遇到标记 `critical = true` 的未知事实类型，严禁静默跳过以防损坏状态机。
    #[error("unknown critical fact `{event_type}` at schema v{schema_version}: {detail}")]
    UnknownCriticalFact {
        event_type: String,
        schema_version: u32,
        detail: String,
    },
    /// Upcaster 转换函数报错。
    #[error("upcaster failed for `{event_type}` v{schema_version}: {detail}")]
    TransformFailed {
        event_type: String,
        schema_version: u32,
        detail: String,
    },
}

/// `xylitol-core` 微内核顶层错误。
#[derive(Debug, Error)]
pub enum CoreError {
    /// 目标 `[[Thread]]` 正在等待决策或处于崩溃不确定态，拒绝普通提交。
    #[error("thread {thread_id} cannot accept input in current state: {reason}")]
    ThreadBlocked { thread_id: ThreadId, reason: String },
    /// 订阅方通道已关闭。
    #[error("fact subscriber channel closed")]
    SubscriberClosed,
    /// 参数或领域不变量非法。
    #[error("invalid core operation: {0}")]
    InvalidOperation(String),
    /// 存储层错误。
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// 执行驱动错误。
    #[error(transparent)]
    ExecDriver(#[from] ExecDriverError),
    /// 决策门错误。
    #[error(transparent)]
    Gate(#[from] GateError),
    /// 模型提供方错误。
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// 工具错误。
    #[error(transparent)]
    Tool(#[from] ToolError),
    /// 钩子错误。
    #[error(transparent)]
    Hook(#[from] HookError),
    /// 读时升级与解码错误。
    #[error(transparent)]
    Upcast(#[from] UpcastError),
}
