//! 组合根与 CS 守护进程：全仓唯一允许依赖 `rutis` 的 crate。
//!
//! 承载 `rutis` 插件装配、同仓串行写保护（支持显式 Opt-in Worktree 并行）、
//! CS 传输层（本地 UDS + 回环 HTTP/WebSocket），并为专题 03/04 预留纯 SDK 扩展插槽。

mod assembly;
pub mod protocol;
pub mod transport;
pub mod write_guard;

pub use assembly::{HostConfig, HostError, HostExtensions, HostRuntime};
pub use protocol::{AttachThreadResponse, HostFrame, HostRequest, HostRequestEnvelope};
#[cfg(unix)]
pub use transport::UdsServer;
pub use transport::{HostDispatcher, LoopbackHttpServer};
pub use write_guard::{ProjectWriteCoordinator, ProjectWritePermit};
