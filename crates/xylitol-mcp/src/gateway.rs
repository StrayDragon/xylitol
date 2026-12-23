//! 常驻轻量 MCP Gateway 元工具与经 `xylitol_providers::native_defer_loading_enabled` 的透明 `defer_loading` 升级。

use crate::hub::McpHub;
use crate::transport::McpError;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;
use xylitol_providers::{compute_tool_schema_digest, native_defer_loading_enabled};
use xylitol_sdk::{
    AbortReason, CAS_INLINE_THRESHOLD_BYTES, HarnessConfigSnapshot, PayloadOrCas, SideEffectClass,
    Tool, ToolDescriptor, ToolError, ToolExecContext, ToolExecOutput,
};

/// MCP 工具暴露策略：上游支持原生延迟加载时透明升级，其余统一走常驻轻量 Gateway 保 Prompt Cache。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpToolExposureMode {
    GatewayMetaTools,
    NativeDeferLoading,
}

/// 基于专题 03 公开开关判定当前配置的 MCP 工具暴露模式（零反向耦合）。
pub fn resolve_tool_exposure_mode(config: &HarnessConfigSnapshot) -> McpToolExposureMode {
    if native_defer_loading_enabled(config) {
        McpToolExposureMode::NativeDeferLoading
    } else {
        McpToolExposureMode::GatewayMetaTools
    }
}

/// 构造稳定顺序的常驻 Gateway 元工具集（3 必选 + 按需开放 `resources` / `prompts`）。
pub fn build_gateway_tools(
    hub: Arc<McpHub>,
    include_resources: bool,
    include_prompts: bool,
) -> Vec<Arc<dyn Tool>> {
    let mut tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(McpSearchTools::new(Arc::clone(&hub))),
        Arc::new(McpDescribeTool::new(Arc::clone(&hub))),
        Arc::new(McpCallTool::new(Arc::clone(&hub))),
    ];
    if include_resources {
        tools.push(Arc::new(McpReadResource::new(Arc::clone(&hub))));
    }
    if include_prompts {
        tools.push(Arc::new(McpGetPrompt::new(hub)));
    }
    tools.sort_by(|a, b| a.descriptor().wire_name.cmp(&b.descriptor().wire_name));
    tools
}

/// 当上游 Provider 支持 `native_defer_loading` 时，按确定性字典序生成可直接透传的延迟工具描述清单。
pub fn build_deferred_tool_descriptors(hub: &McpHub) -> Vec<ToolDescriptor> {
    let mut out = Vec::new();
    for snap in hub.server_snapshots() {
        for tool in snap.tools {
            let wire_name = format!("mcp__{}__{}", snap.server_id, tool.name);
            let schema_digest = compute_tool_schema_digest(&tool.description, &tool.input_schema);
            out.push(ToolDescriptor {
                plugin_id: format!("mcp:{}", snap.server_id),
                wire_name,
                version: "1.0.0".into(),
                schema_digest,
                description: tool.description,
                json_schema: tool.input_schema,
                side_effect: SideEffectClass::ExternalSideEffect,
                idempotent_hint: false,
            });
        }
    }
    out.sort_by(|a, b| a.wire_name.cmp(&b.wire_name));
    out
}

fn make_descriptor(
    wire_name: &str,
    description: &str,
    schema: Value,
    side_effect: SideEffectClass,
    idempotent_hint: bool,
) -> ToolDescriptor {
    let digest = compute_tool_schema_digest(description, &schema);
    ToolDescriptor {
        plugin_id: "xylitol.mcp.gateway".into(),
        wire_name: wire_name.into(),
        version: "1.0.0".into(),
        schema_digest: digest,
        description: description.into(),
        json_schema: schema,
        side_effect,
        idempotent_hint,
    }
}

async fn materialize_json_output(
    ctx: &ToolExecContext,
    value: Value,
    is_error: bool,
) -> Result<ToolExecOutput, ToolError> {
    let text = serde_json::to_string(&value).map_err(|e| ToolError::Execution(e.to_string()))?;
    let payload = if text.len() > CAS_INLINE_THRESHOLD_BYTES {
        let cas = ctx
            .cas
            .put_bytes(text.as_bytes(), "application/json")
            .await
            .map_err(|e| ToolError::Execution(e.to_string()))?;
        PayloadOrCas::Cas(cas)
    } else {
        PayloadOrCas::Inline { text }
    };
    Ok(ToolExecOutput::Completed {
        is_error,
        output: payload,
        exit_code: Some(if is_error { 1 } else { 0 }),
    })
}

fn format_structured_mcp_error(err: McpError) -> Value {
    match err {
        McpError::AuthRequired { server_id, info } => json!({
            "error_code": "AUTH_REQUIRED",
            "server_id": server_id,
            "status_code": info.status_code,
            "resource_metadata_url": info.resource_metadata_url,
            "message": info.detail,
        }),
        McpError::NotReady { server_id, phase } => json!({
            "error_code": "TOOL_NOT_READY",
            "server_id": server_id,
            "phase": phase,
            "message": format!("MCP server `{server_id}` is currently `{phase}`; retry once ready"),
        }),
        McpError::UnknownServer(server_id) => json!({
            "error_code": "UNKNOWN_SERVER",
            "server_id": server_id,
            "message": format!("MCP server `{server_id}` is not configured"),
        }),
        McpError::Protocol { code, message } => json!({
            "error_code": "MCP_PROTOCOL_ERROR",
            "rpc_code": code,
            "message": message,
        }),
        McpError::Transport(message) => json!({
            "error_code": "MCP_TRANSPORT_ERROR",
            "message": message,
        }),
    }
}

/// Gateway 元工具：`mcp_search_tools(query, server?)`。
pub struct McpSearchTools {
    hub: Arc<McpHub>,
    desc: ToolDescriptor,
}

impl McpSearchTools {
    pub fn new(hub: Arc<McpHub>) -> Self {
        let schema = json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "搜索关键字，空字符串返回全部已就绪工具" },
                "server": { "type": "string", "description": "可选过滤指定 MCP Server ID" }
            }
        });
        Self {
            hub,
            desc: make_descriptor(
                "mcp_search_tools",
                "搜索当前已就绪 MCP Server 的工具名与简述（不返回完整 Schema）。",
                schema,
                SideEffectClass::ReadOnly,
                true,
            ),
        }
    }
}

#[async_trait]
impl Tool for McpSearchTools {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.desc
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let query = arguments.get("query").and_then(Value::as_str).unwrap_or("");
        let server = arguments.get("server").and_then(Value::as_str);
        let hits: Vec<Value> = self
            .hub
            .search_tools(query, server)
            .into_iter()
            .map(|(server_id, name, description)| {
                json!({
                    "server": server_id,
                    "tool": name,
                    "description": description,
                })
            })
            .collect();
        materialize_json_output(&ctx, json!({ "tools": hits }), false).await
    }
}

/// Gateway 元工具：`mcp_describe_tool(server, tool)`。
pub struct McpDescribeTool {
    hub: Arc<McpHub>,
    desc: ToolDescriptor,
}

impl McpDescribeTool {
    pub fn new(hub: Arc<McpHub>) -> Self {
        let schema = json!({
            "type": "object",
            "required": ["server", "tool"],
            "properties": {
                "server": { "type": "string" },
                "tool": { "type": "string" }
            }
        });
        Self {
            hub,
            desc: make_descriptor(
                "mcp_describe_tool",
                "按需拉取单个 MCP 工具的完整 JSON Schema。",
                schema,
                SideEffectClass::ReadOnly,
                true,
            ),
        }
    }
}

#[async_trait]
impl Tool for McpDescribeTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.desc
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let server = arguments
            .get("server")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `server`".into()))?;
        let tool = arguments
            .get("tool")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `tool`".into()))?;
        match self.hub.describe_tool(server, tool) {
            Ok(info) => materialize_json_output(&ctx, json!(info), false).await,
            Err(err) => materialize_json_output(&ctx, format_structured_mcp_error(err), true).await,
        }
    }
}

/// Gateway 元工具：`mcp_call_tool(server, tool, arguments)`。
pub struct McpCallTool {
    hub: Arc<McpHub>,
    desc: ToolDescriptor,
}

impl McpCallTool {
    pub fn new(hub: Arc<McpHub>) -> Self {
        let schema = json!({
            "type": "object",
            "required": ["server", "tool"],
            "properties": {
                "server": { "type": "string" },
                "tool": { "type": "string" },
                "arguments": { "type": "object" }
            }
        });
        Self {
            hub,
            desc: make_descriptor(
                "mcp_call_tool",
                "调用指定已就绪 MCP Server 的工具；若 Server 未就绪或需鉴权，立即返回结构化状态错误。",
                schema,
                SideEffectClass::ExternalSideEffect,
                false,
            ),
        }
    }
}

#[async_trait]
impl Tool for McpCallTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.desc
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let server = arguments
            .get("server")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `server`".into()))?;
        let tool = arguments
            .get("tool")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `tool`".into()))?;
        let inner_args = arguments
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let result = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                return Ok(ToolExecOutput::Aborted {
                    reason: AbortReason::Cancelled,
                    partial_output: None,
                });
            }
            res = self.hub.call_tool(server, tool, inner_args) => res,
        };
        match result {
            Ok(res) => materialize_json_output(&ctx, res, false).await,
            Err(err) => materialize_json_output(&ctx, format_structured_mcp_error(err), true).await,
        }
    }
}

/// 按需 Gateway 元工具：`mcp_read_resource(server, uri)`。
pub struct McpReadResource {
    hub: Arc<McpHub>,
    desc: ToolDescriptor,
}

impl McpReadResource {
    pub fn new(hub: Arc<McpHub>) -> Self {
        let schema = json!({
            "type": "object",
            "required": ["server", "uri"],
            "properties": {
                "server": { "type": "string" },
                "uri": { "type": "string" }
            }
        });
        Self {
            hub,
            desc: make_descriptor(
                "mcp_read_resource",
                "读取 MCP Server 暴露的资源（含后续 MCP Apps `ui://` 资源读取桥）。",
                schema,
                SideEffectClass::ReadOnly,
                true,
            ),
        }
    }
}

#[async_trait]
impl Tool for McpReadResource {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.desc
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let server = arguments
            .get("server")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `server`".into()))?;
        let uri = arguments
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `uri`".into()))?;
        let result = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                return Ok(ToolExecOutput::Aborted {
                    reason: AbortReason::Cancelled,
                    partial_output: None,
                });
            }
            res = self.hub.read_resource(server, uri) => res,
        };
        match result {
            Ok(res) => materialize_json_output(&ctx, res, false).await,
            Err(err) => materialize_json_output(&ctx, format_structured_mcp_error(err), true).await,
        }
    }
}

/// 按需 Gateway 元工具：`mcp_get_prompt(server, name, arguments?)`。
pub struct McpGetPrompt {
    hub: Arc<McpHub>,
    desc: ToolDescriptor,
}

impl McpGetPrompt {
    pub fn new(hub: Arc<McpHub>) -> Self {
        let schema = json!({
            "type": "object",
            "required": ["server", "name"],
            "properties": {
                "server": { "type": "string" },
                "name": { "type": "string" },
                "arguments": { "type": "object" }
            }
        });
        Self {
            hub,
            desc: make_descriptor(
                "mcp_get_prompt",
                "获取 MCP Server 暴露的提示模板内容。",
                schema,
                SideEffectClass::ReadOnly,
                true,
            ),
        }
    }
}

#[async_trait]
impl Tool for McpGetPrompt {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.desc
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let server = arguments
            .get("server")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `server`".into()))?;
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `name`".into()))?;
        let inner_args = arguments.get("arguments").cloned();
        let result = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                return Ok(ToolExecOutput::Aborted {
                    reason: AbortReason::Cancelled,
                    partial_output: None,
                });
            }
            res = self.hub.get_prompt(server, name, inner_args) => res,
        };
        match result {
            Ok(res) => materialize_json_output(&ctx, res, false).await,
            Err(err) => materialize_json_output(&ctx, format_structured_mcp_error(err), true).await,
        }
    }
}
