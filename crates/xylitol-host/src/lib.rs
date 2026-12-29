//! 组合根与 CS 守护进程：全仓唯一允许依赖 `rutis` 的 crate。
//!
//! 承载 `rutis` 插件装配、同仓串行写保护（支持显式 Opt-in Worktree 并行）、
//! CS 传输层（本地 UDS + 回环 HTTP/WebSocket）及纯 SDK 扩展插槽。

mod assembly;
pub mod auth;
pub mod codemode;
pub mod compaction_policy_js;
pub mod compaction_runtime;
pub mod handoff;
pub mod js_runtime;
pub mod js_tools;
pub mod lockfile;
pub mod mermaid;
pub mod plugin_mount;
pub mod primitives;
pub mod protocol;
pub mod sensors;
pub mod skills;
pub mod surface;
pub mod telemetry;
pub mod transport;
pub mod write_guard;

pub use assembly::{
    HostConfig, HostError, HostExtensions, HostRuntime, McpBridgeError, McpBridgeToolSpec,
    McpHostBridge, TOOL_GUIDANCE_EXT_TYPE,
};
pub use auth::{FrameTicketStore, InviteStore};
pub use codemode::{
    AuditCommitOutcome, DEFAULT_INLINE_MCP_DTS_MAX_TOOLS, DEFAULT_MAX_NESTED_CALLS,
    DEFAULT_MAX_NESTED_CONCURRENCY, DTS_STATIC_BUDGET_BYTES, NestedCallAuditEntry,
    NestedToolBridge, RunCodeTool, generate_mcp_dts, generate_tools_dts,
};
pub use compaction_policy_js::JsCompactionPolicy;
pub use compaction_runtime::HostCompactionToolRuntime;
pub use handoff::{
    ExplicitHandoff, WorkspaceAnchors, build_compaction_handoff, build_fork_handoff,
    collect_workspace_anchors, collect_workspace_anchors_with_facts, estimate_facts_tokens,
    estimate_text_tokens, execute_explicit_handoff, recent_transcript, transcript_excerpt,
};
pub use js_runtime::{
    BridgeError, BridgeNamespace, JsRunOutcome, NoBridge, SandboxAbort, SandboxBridge,
    SandboxConfig, SandboxError, run_script,
};
pub use js_tools::{JsToolAdapter, JsToolRegistry, manifest as js_tool_manifest};
pub use lockfile::HostLockInfo;
pub use mermaid::{
    MERMAID_MAX_SOURCE_BYTES, MERMAID_MAX_WIDTH, MERMAID_RENDER_TIMEOUT, MermaidChannel,
    MermaidRender, render_mermaid, render_mermaid_async, render_mermaid_for,
};
pub use plugin_mount::{
    ControlPlane, EffectivePluginState, FiberSummary, MountDirective, MountScope,
    PluginCapabilityKind, PluginListSnapshot, PluginListTool, PluginMountDescriptor,
    PluginMountManager, PluginMountTool, PluginToolResolver, RunCodeFactory,
};
pub use primitives::{
    HostPrimitives, PrimitiveContext, PrimitiveError, PrimitiveLimits, TouchedFileEvent,
    TouchedFileRecorder,
};
pub use protocol::{
    AttachThreadResponse, CONTEXT_DELTA_NAMESPACE, ChecklistItem, CompactEpochResponse,
    CreatedInviteResponse, HostFrame, HostRequest, HostRequestEnvelope, InviteSummary,
    LIST_PROJECT_FILES_HARD_CAP, ListModelsResponse, ListSkillsResponse, ListThreadsResponse,
    MCP_CONTEXT_DELTA_EXT_TYPE, McpServerPhase, McpServerStatus, ModelCatalogView,
    PUT_CAS_BLOB_MAX_BYTES, PendingThreadSwitch, Principal, PrincipalRole, PrincipalScope,
    ProjectFilesResponse, PutCasBlobResponse, READ_CAS_BLOB_MAX_BYTES, ReadCasBlobResponse,
    SUBMIT_MAX_ATTACHMENTS, SURFACE_EXT_CLOSE, SURFACE_EXT_PATCH, SURFACE_EXT_UPSERT,
    SURFACE_EXTENSION_NAMESPACE, SURFACE_EXTENSION_TYPE, SURFACE_INLINE_HTML_LIMIT,
    SURFACE_STATE_TEXT_MAX_BYTES, SelectOption, SkillSummary, SurfaceAction, SurfaceBlock,
    SurfacePatchInput, SurfacePayload, SwitchMode, SwitchModelResponse, ThreadSummary,
};
pub use sensors::{
    ContextDeltaEnvelope, ContextSensor, ContextSensorRunner, DeltaAction, FileDriftConfig,
    FileDriftSensor, GitStateSensor, McpContextSensor, RulesDeltaConfig, RulesDeltaSensor,
    SKILL_INDEX_EXT_TYPE, SKILL_INDEX_KEY, SKILL_INDEX_MAX_BYTES, SKILL_TRIGGER_EXT_TYPE,
    SensorContext, SensorStage, SkillIndexSensor, SurfaceStateConfig, SurfaceStateSensor,
    TimeContextConfig, TimeContextSensor,
};
pub use skills::{
    SKILL_DESCRIPTION_MAX_CHARS, discover_skills, parse_skill_triggers, truncate_description,
};
pub use surface::{
    SurfaceTool, apply_surface_patch, commit_surface_fact, load_latest_surface,
    render_blocks_state_text, truncate_surface_text,
};
pub use telemetry::{
    DEBUG_LLM_TRACE_EXT_TYPE, DEBUG_LLM_TRACE_NAMESPACE, INTERNAL_CALL_CTX_KEY, LlmCallContext,
    LlmCallTraceRecord, LlmResponseSummary, LocalDebugTelemetrySink, TelemetrySink,
    WireRequestPreviewer,
};
#[cfg(unix)]
pub use transport::UdsServer;
pub use transport::{
    HostDispatcher, LoopbackHttpServer, PresenceEntry, PresenceGuard, PresenceRegistry,
};
pub use write_guard::{ProjectWriteCoordinator, ProjectWritePermit};
