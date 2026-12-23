//! 精简 MCP Client + 常驻轻量 Gateway + Turn 边界幂等 `McpContextDelta` + 代码即真源能力矩阵。
//!
//! 默认 configured-only：无配置时不装配、不拉起任何子进程；对外零第三方协议类型泄漏。

pub mod capabilities;
pub mod delta;
pub mod gateway;
pub mod hub;
pub mod oauth;
pub mod transport;

pub use crate::capabilities::{
    CapabilityStatus, ClientCapBuildOptions, MCP_CLIENT_CAPABILITIES, McpCapabilitySpec,
    NegotiatedBit, build_wire_client_capabilities, render_capabilities_json,
    render_capabilities_markdown,
};
pub use crate::delta::{
    CONTEXT_DELTA_NAMESPACE, MAX_SERVER_INSTRUCTIONS_CHARS, MAX_TOTAL_INSTRUCTIONS_CHARS,
    MCP_CONTEXT_DELTA_EXT_TYPE, McpContextDelta, McpServerDelta, ToolIndexHint,
    compute_next_context_delta,
};
pub use crate::gateway::{
    McpCallTool, McpDescribeTool, McpGetPrompt, McpReadResource, McpSearchTools,
    McpToolExposureMode, build_deferred_tool_descriptors, build_gateway_tools,
    resolve_tool_exposure_mode,
};
pub use crate::hub::{
    McpConfig, McpHub, McpPhase, McpServerConfig, McpServerStateSummary, ServerRecordSnapshot,
};
pub use crate::oauth::{
    AuthRequiredInfo, OAuthSessionState, PkceChallenge, build_authorization_url,
    parse_www_authenticate_resource_metadata, validate_callback_query,
};
pub use crate::transport::{
    MCP_PROTOCOL_VERSION, McpConnection, McpDiscoverySnapshot, McpError, McpPromptInfo,
    McpResourceInfo, McpServerCaps, McpToolInfo, McpTransportConfig, StdioMcpConnection,
    StreamableHttpMcpConnection,
};
