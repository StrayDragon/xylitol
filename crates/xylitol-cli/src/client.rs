//! 本地 UDS CS 客户端、默认数据目录解析与配置单加载辅助。

use crate::mcp_cmd::McpHubHostBridge;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use uuid::Uuid;
use xylitol_host::{
    HostConfig, HostFrame, HostLockInfo, HostRequest, HostRequestEnvelope, ShellTool,
};
use xylitol_mcp::{ClientCapBuildOptions, McpConfig, McpHub, build_gateway_tools};
use xylitol_providers::ModelCatalog;

/// 解析默认数据目录（`$XYLITOL_DATA_DIR` → `$HOME/.xylitol` → 当前目录下 `.xylitol`）。
pub fn resolve_data_dir(explicit: Option<&Path>) -> PathBuf {
    if let Some(dir) = explicit {
        return dir.to_path_buf();
    }
    if let Some(dir) = std::env::var_os("XYLITOL_DATA_DIR") {
        return PathBuf::from(dir);
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".xylitol");
    }
    PathBuf::from(".xylitol")
}

/// 返回指定数据目录下的默认 UDS 套接字路径。
pub fn default_socket_path(data_dir: &Path) -> PathBuf {
    data_dir.join("host.sock")
}

/// 返回指定数据目录下的默认锁文件路径。
pub fn default_lock_path(data_dir: &Path) -> PathBuf {
    data_dir.join("host.lock.json")
}

/// 构造 `HostConfig`，并在提供 YAML 路径或默认配置文件存在时装配 `ProviderRouter`。
pub fn build_host_config(
    data_dir: &Path,
    config_path: Option<&Path>,
    model_override: Option<&str>,
) -> Result<HostConfig, String> {
    let mut cfg = HostConfig::new(data_dir);
    let candidate = config_path
        .map(Path::to_path_buf)
        .or_else(|| {
            let p = data_dir.join("config.yaml");
            p.is_file().then_some(p)
        })
        .or_else(|| {
            let p = data_dir.join("config.yml");
            p.is_file().then_some(p)
        });
    if let Some(path) = candidate {
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("读取配置单 {} 失败: {e}", path.display()))?;
        let catalog = Arc::new(ModelCatalog::builtin());
        cfg.configure_providers_yaml(&raw, model_override, catalog, |key| std::env::var(key).ok())
            .map_err(|e| format!("解析配置单 {} 失败: {e}", path.display()))?;
    } else if let Some(model) = model_override {
        cfg.default_config.model_id = model.to_owned();
    }
    cfg.extensions.tools.push(Arc::new(ShellTool::new()));
    mount_mcp_extensions(&mut cfg)?;
    Ok(cfg)
}

/// Configured-only MCP 装配（纯配置构造，零后台副作用；预热统一在 `HostRuntime::boot` 触发）。
fn mount_mcp_extensions(cfg: &mut HostConfig) -> Result<(), String> {
    let Some(raw) = cfg.default_config.extensions.get("mcp") else {
        return Ok(());
    };
    let mcp_cfg = serde_json::from_value::<McpConfig>(raw.clone())
        .map_err(|e| format!("解析 extensions.mcp 配置失败: {e}"))?;
    if mcp_cfg.servers.is_empty() {
        return Ok(());
    }
    let hub = McpHub::new(mcp_cfg, ClientCapBuildOptions::default());
    cfg.extensions.mcp_bridge = Some(Arc::new(McpHubHostBridge::new(Arc::clone(&hub))));
    // ~keep 默认仅挂载核心 3 个常驻 Gateway 元工具，避免未就绪前盲开 resources/prompts 占用模型工具槽。
    cfg.extensions
        .tools
        .extend(build_gateway_tools(hub, false, false));
    Ok(())
}

/// 尝试读取已有活跃的 `host.lock.json` 并通过 UDS `Health` 探活。
#[cfg(unix)]
pub async fn probe_existing_host(data_dir: &Path) -> Option<HostLockInfo> {
    let lock_path = default_lock_path(data_dir);
    let info = HostLockInfo::read(&lock_path).ok().flatten()?;
    if !info.uds_path.exists() {
        return None;
    }
    let mut client = UdsClient::connect(&info.uds_path).await.ok()?;
    match client.rpc(HostRequest::Health).await {
        Ok(HostFrame::Response { ok: true, .. }) => Some(info),
        _ => None,
    }
}

/// 本地 UDS 换行 JSON RPC 客户端。
#[cfg(unix)]
pub struct UdsClient {
    reader: BufReader<tokio::net::unix::OwnedReadHalf>,
    writer: tokio::net::unix::OwnedWriteHalf,
}

#[cfg(unix)]
impl UdsClient {
    /// 连接到本机 `xylitol-host` UDS。
    pub async fn connect(socket_path: &Path) -> Result<Self, String> {
        let stream = UnixStream::connect(socket_path)
            .await
            .map_err(|e| format!("连接 UDS {} 失败: {e}", socket_path.display()))?;
        let (read_half, write_half) = stream.into_split();
        Ok(Self {
            reader: BufReader::new(read_half),
            writer: write_half,
        })
    }

    /// 发送单次非流式 RPC 并等待匹配的 `HostFrame::Response`。
    pub async fn rpc(&mut self, request: HostRequest) -> Result<HostFrame, String> {
        let req_id = format!("req_{}", Uuid::now_v7());
        let env = HostRequestEnvelope {
            request_id: req_id.clone(),
            request,
        };
        let mut line = serde_json::to_string(&env).map_err(|e| e.to_string())?;
        line.push('\n');
        self.writer
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("写入 UDS 失败: {e}"))?;

        let mut buf = String::new();
        loop {
            buf.clear();
            let n = self
                .reader
                .read_line(&mut buf)
                .await
                .map_err(|e| format!("读取 UDS 失败: {e}"))?;
            if n == 0 {
                return Err("UDS 连接意外关闭".into());
            }
            let frame: HostFrame =
                serde_json::from_str(&buf).map_err(|e| format!("解析 HostFrame 失败: {e}"))?;
            if let HostFrame::Response { request_id, .. } = &frame
                && request_id == &req_id
            {
                return Ok(frame);
            }
        }
    }

    /// 转为流式订阅连接：发送 `SubscribeFacts`，确认回执后持续通过通道转发 `Fact` / `Delta`。
    pub async fn into_subscription(
        mut self,
        from_global_seq: u64,
        thread_id: Option<xylitol_sdk::ThreadId>,
        include_ephemeral: bool,
    ) -> Result<mpsc::Receiver<HostFrame>, String> {
        let ack = self
            .rpc(HostRequest::SubscribeFacts {
                from_global_seq,
                thread_id,
                include_ephemeral,
            })
            .await?;
        match ack {
            HostFrame::Response { ok: true, .. } => {}
            HostFrame::Response { error, .. } => {
                return Err(error.unwrap_or_else(|| "subscribe rejected".into()));
            }
            _ => return Err("unexpected subscribe ack".into()),
        }

        let (tx, rx) = mpsc::channel(256);
        let mut reader = self.reader;
        let _keep_writer_alive = self.writer;
        tokio::spawn(async move {
            let _writer_guard = _keep_writer_alive;
            let mut buf = String::new();
            loop {
                buf.clear();
                let Ok(n) = reader.read_line(&mut buf).await else {
                    break;
                };
                if n == 0 {
                    break;
                }
                let Ok(frame) = serde_json::from_str::<HostFrame>(&buf) else {
                    continue;
                };
                if tx.send(frame).await.is_err() {
                    break;
                }
            }
        });
        Ok(rx)
    }
}
