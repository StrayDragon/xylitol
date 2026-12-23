//! 组合根与 CS 守护进程：全仓唯一允许依赖 `rutis` 的 crate。
//!
//! 承载 `rutis` 插件装配、同仓串行写保护（支持显式 Opt-in Worktree 并行）、
//! CS 传输层（本地 UDS + 回环 HTTP/WebSocket）及纯 SDK 扩展插槽。

mod assembly;
pub mod codemode;
pub mod js_runtime;
pub mod js_tools;
pub mod lockfile;
pub mod plugin_mount;
pub mod primitives;
pub mod protocol;
pub mod sensors;
pub mod shell_tool;
pub mod transport;
pub mod write_guard;

pub use assembly::{
    HostConfig, HostError, HostExtensions, HostRuntime, McpBridgeError, McpBridgeToolSpec,
    McpHostBridge,
};
pub use codemode::{
    AuditCommitOutcome, DEFAULT_INLINE_MCP_DTS_MAX_TOOLS, DEFAULT_MAX_NESTED_CALLS,
    DEFAULT_MAX_NESTED_CONCURRENCY, DTS_STATIC_BUDGET_BYTES, NestedCallAuditEntry,
    NestedToolBridge, RunCodeTool, generate_mcp_dts, generate_tools_dts,
};
pub use js_runtime::{
    BridgeError, BridgeNamespace, JsRunOutcome, NoBridge, SandboxAbort, SandboxBridge,
    SandboxConfig, SandboxError, run_script,
};
pub use js_tools::{JsToolAdapter, JsToolRegistry, manifest as js_tool_manifest};
pub use lockfile::HostLockInfo;
pub use plugin_mount::{
    ControlPlane, EffectivePluginState, FiberSummary, MountDirective, MountScope,
    PluginCapabilityKind, PluginListSnapshot, PluginListTool, PluginMountDescriptor,
    PluginMountManager, PluginMountTool, PluginToolResolver,
};
pub use primitives::{
    HostPrimitives, PrimitiveContext, PrimitiveError, PrimitiveLimits, TouchedFileEvent,
    TouchedFileRecorder,
};
pub use protocol::{
    AttachThreadResponse, CONTEXT_DELTA_NAMESPACE, HostFrame, HostRequest, HostRequestEnvelope,
    MCP_CONTEXT_DELTA_EXT_TYPE, McpServerPhase, McpServerStatus, Principal, PrincipalRole,
    SURFACE_EXTENSION_NAMESPACE, SURFACE_EXTENSION_TYPE, SurfacePayload,
};
pub use sensors::{
    ContextDeltaEnvelope, ContextSensor, ContextSensorRunner, DeltaAction, FileDriftConfig,
    FileDriftSensor, GitStateSensor, McpContextSensor, RulesDeltaConfig, RulesDeltaSensor,
    SensorContext, SensorStage, SurfaceStateConfig, SurfaceStateSensor, TimeContextConfig,
    TimeContextSensor,
};
pub use shell_tool::ShellTool;
#[cfg(unix)]
pub use transport::UdsServer;
pub use transport::{HostDispatcher, LoopbackHttpServer};
pub use write_guard::{ProjectWriteCoordinator, ProjectWritePermit};
