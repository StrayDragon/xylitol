//! `xylitol mcp` 子命令与 `McpHub` → `xylitol_host::McpHostBridge` 适配层。

use crate::client::{probe_existing_host, resolve_data_dir};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use xylitol_host::{
    McpBridgeError, McpBridgeToolSpec, McpHostBridge, McpServerPhase, McpServerStatus,
};
use xylitol_mcp::{
    McpError, McpHub, McpPhase, McpServerStateSummary, render_capabilities_json,
    render_capabilities_markdown,
};

/// `xylitol mcp capabilities` 输出格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum CapabilitiesFormat {
    Markdown,
    Json,
}

/// `McpHub` 到 `xylitol-host` 的零泄漏适配器（不向 `xylitol-host` 暴露 `xylitol-mcp` 内部类型）。
pub struct McpHubHostBridge {
    hub: Arc<McpHub>,
}

impl McpHubHostBridge {
    pub fn new(hub: Arc<McpHub>) -> Self {
        Self { hub }
    }
}

impl McpHostBridge for McpHubHostBridge {
    fn statuses(&self) -> Vec<McpServerStatus> {
        self.hub
            .statuses()
            .into_iter()
            .map(|s| McpServerStatus {
                server_id: s.server_id,
                phase: match s.phase {
                    McpPhase::Connecting => McpServerPhase::Connecting,
                    McpPhase::Ready => McpServerPhase::Ready,
                    McpPhase::NeedsAuth => McpServerPhase::NeedsAuth,
                    McpPhase::Failed => McpServerPhase::Failed,
                    McpPhase::Disabled => McpServerPhase::Disabled,
                },
                tool_count: s.tool_count,
                generation: s.generation,
                last_error: s.last_error,
            })
            .collect()
    }

    fn next_context_delta(
        &self,
        last_injected_rev: u64,
        last_injected_hash: Option<&str>,
        user_input: &str,
    ) -> Option<serde_json::Value> {
        self.hub
            .next_context_delta(last_injected_rev, last_injected_hash, user_input)
            .and_then(|d| serde_json::to_value(d).ok())
    }

    fn start_warmup(&self) {
        self.hub.start_warmup();
    }

    fn wait_settled(
        &self,
        timeout: std::time::Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        let hub = Arc::clone(&self.hub);
        Box::pin(async move {
            hub.wait_settled(timeout).await;
        })
    }

    fn ready_tool_catalog(&self) -> Vec<McpBridgeToolSpec> {
        let mut catalog = Vec::new();
        for snapshot in self.hub.server_snapshots() {
            if snapshot.phase != McpPhase::Ready {
                continue;
            }
            for tool in snapshot.tools {
                catalog.push(McpBridgeToolSpec {
                    server_id: snapshot.server_id.clone(),
                    tool_name: tool.name,
                    description: tool.description,
                    input_schema: tool.input_schema,
                });
            }
        }
        catalog
    }

    fn call_tool<'life0, 'life1, 'life2, 'async_trait>(
        &'life0 self,
        server_id: &'life1 str,
        tool_name: &'life2 str,
        arguments: serde_json::Value,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<serde_json::Value, McpBridgeError>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        Self: 'async_trait,
    {
        let hub = Arc::clone(&self.hub);
        let server_id = server_id.to_owned();
        let tool_name = tool_name.to_owned();
        Box::pin(async move {
            hub.call_tool(&server_id, &tool_name, arguments)
                .await
                .map_err(|error| map_mcp_error(&server_id, error))
        })
    }
}

fn map_mcp_error(server_id: &str, error: McpError) -> McpBridgeError {
    let bridge_error = |code: &str, message: String| McpBridgeError {
        code: code.into(),
        server_id: server_id.to_owned(),
        message,
        status_code: None,
        resource_metadata_url: None,
        rpc_code: None,
    };
    match error {
        McpError::AuthRequired { server_id, info } => McpBridgeError {
            code: "AUTH_REQUIRED".into(),
            server_id,
            message: info.detail,
            status_code: Some(info.status_code),
            resource_metadata_url: info.resource_metadata_url,
            rpc_code: None,
        },
        McpError::NotReady { server_id, phase } => bridge_error(
            "TOOL_NOT_READY",
            format!("mcp server `{server_id}` not ready (phase={phase})"),
        ),
        McpError::UnknownServer(server_id) => bridge_error(
            "UNKNOWN_SERVER",
            format!("mcp server `{server_id}` not found"),
        ),
        McpError::Protocol { code, message } => {
            let mut mapped = bridge_error("MCP_PROTOCOL_ERROR", message);
            mapped.rpc_code = Some(code);
            mapped
        }
        McpError::Transport(message) => bridge_error("MCP_TRANSPORT_ERROR", message),
    }
}

/// 渲染 `xylitol mcp capabilities` 文本输出（单测与 CLI 共用）。
pub fn format_capabilities(
    format: CapabilitiesFormat,
    live: Option<&[McpServerStateSummary]>,
) -> String {
    match format {
        CapabilitiesFormat::Markdown => render_capabilities_markdown(live),
        CapabilitiesFormat::Json => {
            serde_json::to_string_pretty(&render_capabilities_json(live)).unwrap_or_default()
        }
    }
}

/// 执行 `xylitol mcp capabilities [--format markdown|json] [--live]`。
pub fn run_capabilities(
    format: CapabilitiesFormat,
    live: bool,
    data_dir: Option<PathBuf>,
) -> ExitCode {
    let live_statuses = if live {
        fetch_live_statuses(data_dir.as_deref())
    } else {
        None
    };
    let rendered = format_capabilities(format, live_statuses.as_deref());
    println!("{rendered}");
    ExitCode::SUCCESS
}

#[cfg(unix)]
fn fetch_live_statuses(data_dir: Option<&std::path::Path>) -> Option<Vec<McpServerStateSummary>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let dir = resolve_data_dir(data_dir);
    rt.block_on(async move {
        let lock = probe_existing_host(&dir).await?;
        let mut client = crate::client::UdsClient::connect(&lock.uds_path)
            .await
            .ok()?;
        match client
            .rpc(xylitol_host::HostRequest::GetMcpStatus)
            .await
            .ok()?
        {
            xylitol_host::HostFrame::Response {
                ok: true,
                result: Some(v),
                ..
            } => serde_json::from_value::<Vec<McpServerStateSummary>>(v).ok(),
            _ => None,
        }
    })
}

#[cfg(not(unix))]
fn fetch_live_statuses(_data_dir: Option<&std::path::Path>) -> Option<Vec<McpServerStateSummary>> {
    None
}
