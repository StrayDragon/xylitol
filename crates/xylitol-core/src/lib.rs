//! 事件驱动微内核：`[[Fact]]` 账本单写者状态机、极简 ReAct 轮次执行、协作取消、硬熔断、两阶段追赶与读时 Upcasting。
//!
//! 本 crate 保持纯 Rust 可嵌入：仅依赖 `xylitol-sdk`，严禁引入 `rutis`、`rusqlite`、`reqwest`、`rmcp` 或 `nsh-*`。

pub mod catchup;
pub mod defaults;
pub mod engine;
pub mod upcaster;

pub use catchup::{EventBus, subscribe_with_catchup};
pub use defaults::{
    AutoAllowGate, DefaultHookRunner, DirectLocalExecutor, MinimalContextProjector,
    default_verify_resume, materialize_exec_output,
};
pub use engine::{
    BootReconcileReport, Clock, CompactionDecision, ContextWindowGuard, CoreDependencies,
    CoreEngine, CreateThreadRequest, EphemeralToolResult, ManualClock, ResolveDecisionOutcome,
    SubmitInputOutcome, SubmitInputRequest, SystemClock, TurnLease,
};
pub use upcaster::{UpcastFn, UpcasterRegistry};
