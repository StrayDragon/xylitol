//! MCP 上下文传感器：统一接管 TurnPrepare 的 MCP 增量注入并封装为 `context.delta` 信封。

use crate::assembly::{HostError, McpHostBridge};
use crate::sensors::envelope::{
    CONTEXT_DELTA_NAMESPACE, ContextDeltaEnvelope, ContextSensor, DeltaAction, SensorContext,
    previous_context_delta,
};
use async_trait::async_trait;
use std::sync::Arc;
use xylitol_sdk::Fact;

/// 包装既有 `McpHostBridge` 的零重复 MCP 上下文传感器。
pub struct McpContextSensor {
    bridge: Arc<dyn McpHostBridge>,
}

impl McpContextSensor {
    /// 以宿主 MCP 桥构造传感器。
    pub fn new(bridge: Arc<dyn McpHostBridge>) -> Self {
        Self { bridge }
    }
}

#[async_trait]
impl ContextSensor for McpContextSensor {
    fn id(&self) -> &str {
        "mcp"
    }

    async fn sample(
        &self,
        ctx: &SensorContext<'_>,
    ) -> Result<Vec<ContextDeltaEnvelope>, HostError> {
        let last_data = ctx
            .epoch_facts
            .iter()
            .rev()
            .find_map(|fact| match &fact.payload {
                Fact::ExtensionFact {
                    namespace,
                    ext_type,
                    data,
                    ..
                } if namespace == CONTEXT_DELTA_NAMESPACE && ext_type == "mcp" => {
                    Some(data.clone())
                }
                _ => None,
            })
            .or_else(|| previous_context_delta(ctx.epoch_facts, ctx.active_epoch, "mcp:hub"));
        let source = last_data
            .as_ref()
            .and_then(|data| data.get("meta").filter(|meta| meta.is_object()))
            .or(last_data.as_ref());
        let last_rev = source
            .and_then(|data| data.get("revision"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let last_hash = source
            .and_then(|data| data.get("content_hash"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let previous_ready = source
            .and_then(|data| data.get("servers"))
            .and_then(|v| v.as_array())
            .map(|servers| ready_server_ids(servers))
            .unwrap_or_default();
        let last_action = last_data
            .as_ref()
            .and_then(|data| data.get("action"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);

        let Some(raw_delta) =
            self.bridge
                .next_context_delta(last_rev, last_hash.as_deref(), ctx.user_input)
        else {
            return Ok(Vec::new());
        };
        if let Some(last_hash) = last_hash.as_deref()
            && raw_delta.get("content_hash").and_then(|v| v.as_str()) == Some(last_hash)
        {
            return Ok(Vec::new());
        }
        let servers = raw_delta
            .get("servers")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let current_ready = ready_server_ids(&servers);
        let mut lines: Vec<String> = servers.iter().map(render_server_summary).collect();
        for removed_id in previous_ready
            .iter()
            .filter(|id| !current_ready.iter().any(|ready| ready == *id))
        {
            lines.push(format!(
                "The earlier instructions supplied by MCP server '{removed_id}' no longer apply."
            ));
        }
        let rendered_text = if lines.is_empty() {
            "MCP context is empty.".to_owned()
        } else {
            lines.join("\n")
        };
        let action = if !previous_ready.is_empty() && current_ready.is_empty() {
            DeltaAction::Remove
        } else if last_data.is_none() || last_action.as_deref() == Some("remove") {
            DeltaAction::Update
        } else {
            DeltaAction::Supersede
        };
        let content_hash = raw_delta
            .get("content_hash")
            .and_then(|v| v.as_str())
            .filter(|hash| !hash.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| blake3::hash(rendered_text.as_bytes()).to_hex().to_string());
        Ok(vec![ContextDeltaEnvelope {
            key: "mcp:hub".into(),
            action,
            content_hash,
            rendered_text,
            meta: Some(raw_delta),
        }])
    }
}

fn ready_server_ids(servers: &[serde_json::Value]) -> Vec<String> {
    servers
        .iter()
        .filter(|server| server.get("phase").and_then(|v| v.as_str()) == Some("ready"))
        .filter_map(|server| server.get("server_id").and_then(|v| v.as_str()))
        .map(ToOwned::to_owned)
        .collect()
}

fn render_server_summary(server: &serde_json::Value) -> String {
    let server_id = server
        .get("server_id")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let phase = server
        .get("phase")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let mut lines = vec![format!("- MCP server '{server_id}' phase={phase}")];
    if let Some(excerpt) = server
        .get("instructions_excerpt")
        .and_then(|v| v.as_str())
        .filter(|text| !text.trim().is_empty())
    {
        lines.push(format!("  instructions: {excerpt}"));
    }
    if let Some(tool_index) = server.get("tool_index").and_then(|v| v.as_array())
        && !tool_index.is_empty()
    {
        let summary = tool_index
            .iter()
            .filter_map(|tool| {
                let name = tool.get("name").and_then(|v| v.as_str())?;
                let hint = tool.get("summary").and_then(|v| v.as_str()).unwrap_or("");
                Some(format!("{name}: {hint}"))
            })
            .collect::<Vec<_>>()
            .join("; ");
        lines.push(format!("  tools: {summary}"));
    } else if let Some(tool_count) = server.get("tool_count").and_then(|v| v.as_u64()) {
        lines.push(format!("  tools: {tool_count} available"));
    }
    if let Some(policy_hint) = server.get("policy_hint").and_then(|v| v.as_str()) {
        lines.push(format!("  note: {policy_hint}"));
    }
    lines.join("\n")
}
