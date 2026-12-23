//! `xylitol mcp` 子命令与 `McpHub` → `xylitol_host::McpHostBridge` 适配层。

use crate::client::{probe_existing_host, resolve_data_dir};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use xylitol_host::{McpHostBridge, McpServerPhase, McpServerStatus};
use xylitol_mcp::{
    McpHub, McpPhase, McpServerStateSummary, render_capabilities_json, render_capabilities_markdown,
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
