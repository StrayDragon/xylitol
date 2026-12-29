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
    HostConfig, HostFrame, HostLockInfo, HostRequest, HostRequestEnvelope, JsToolRegistry,
};
use xylitol_mcp::{ClientCapBuildOptions, McpConfig, McpHub, build_gateway_tools};
use xylitol_providers::{
    ModelCatalog, ProvidersConfigFile, apply_packages, discover_model_packages,
};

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
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    build_host_config_for_project(&cwd, data_dir, config_path, model_override)
}

/// 以显式项目根构造 `HostConfig`（当前目录作为配置查找的 cwd，项目根用于插件包发现）。
pub fn build_host_config_for_project(
    project_root: &Path,
    data_dir: &Path,
    config_path: Option<&Path>,
    model_override: Option<&str>,
) -> Result<HostConfig, String> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| project_root.to_path_buf());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg_config_home = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let env_config = std::env::var("XYLITOL_CONFIG").ok();
    build_host_config_injected(
        HostConfigInputs {
            data_dir,
            project_root,
            explicit_config: config_path,
            env_config: env_config.as_deref(),
            model_override,
            cwd: &cwd,
            xdg_config_home: xdg_config_home.as_deref(),
            home: home.as_deref(),
        },
        |key| std::env::var(key).ok(),
    )
}

/// 配置发现与装配的可注入输入（便于测试零 key、XDG、HOME 与项目包优先级）。
pub struct HostConfigInputs<'a> {
    pub data_dir: &'a Path,
    pub project_root: &'a Path,
    pub explicit_config: Option<&'a Path>,
    pub env_config: Option<&'a str>,
    pub model_override: Option<&'a str>,
    pub cwd: &'a Path,
    pub xdg_config_home: Option<&'a Path>,
    pub home: Option<&'a Path>,
}

/// 6 级配置查找：显式 `--config` → `$XYLITOL_CONFIG` → `./.xylitol/` → `$XDG_CONFIG_HOME/xylitol/` → `<data_dir>/` → `None`。
pub fn discover_config_path(
    explicit: Option<&Path>,
    env_var: Option<&str>,
    cwd: &Path,
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
    data_dir: &Path,
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit {
        return require_config_file(path, "--config").map(Some);
    }
    if let Some(value) = env_var.map(str::trim).filter(|value| !value.is_empty()) {
        let path = PathBuf::from(value);
        return require_config_file(&path, "XYLITOL_CONFIG").map(Some);
    }
    let cwd_dir = cwd.join(".xylitol");
    if let Some(path) = first_existing(&[cwd_dir.join("config.yaml"), cwd_dir.join("config.yml")]) {
        return Ok(Some(path));
    }
    let xdg_root = xdg_config_home
        .map(Path::to_path_buf)
        .or_else(|| home.map(|home| home.join(".config")));
    if let Some(root) = xdg_root {
        let dir = root.join("xylitol");
        if let Some(path) = first_existing(&[dir.join("config.yaml"), dir.join("config.yml")]) {
            return Ok(Some(path));
        }
    }
    if let Some(path) = first_existing(&[data_dir.join("config.yaml"), data_dir.join("config.yml")])
    {
        return Ok(Some(path));
    }
    Ok(None)
}

fn require_config_file(path: &Path, source: &str) -> Result<PathBuf, String> {
    if path.is_file() {
        Ok(path.to_path_buf())
    } else {
        Err(format!("{source} 指定的配置文件不存在: {}", path.display()))
    }
}

fn first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|path| path.is_file()).cloned()
}

/// 以注入路径与环境查询装配 Host 配置：合并插件包与配置层并用宽松路由启动。
pub fn build_host_config_injected<F>(
    inputs: HostConfigInputs<'_>,
    env_lookup: F,
) -> Result<HostConfig, String>
where
    F: Fn(&str) -> Option<String>,
{
    let discovered = discover_config_path(
        inputs.explicit_config,
        inputs.env_config,
        inputs.cwd,
        inputs.xdg_config_home,
        inputs.home,
        inputs.data_dir,
    )?;
    let packages = discover_model_packages(inputs.home, Some(inputs.project_root))
        .map_err(|err| err.to_string())?;
    let effective = match discovered {
        Some(path) => {
            let raw = fs::read_to_string(&path)
                .map_err(|e| format!("读取配置单 {} 失败: {e}", path.display()))?;
            let user_cfg = ProvidersConfigFile::from_yaml_str(&raw)
                .map_err(|e| format!("解析配置单 {} 失败: {e}", path.display()))?;
            let mut layered = ProvidersConfigFile::default();
            apply_packages(&mut layered, &packages);
            layered.merge_layer(&user_cfg);
            layered
        }
        None => {
            let mut effective =
                ProvidersConfigFile::zero_config_default(&env_lookup, inputs.model_override);
            apply_packages(&mut effective, &packages);
            effective
        }
    };
    let mut cfg = HostConfig::new(inputs.data_dir);
    let catalog = Arc::new(ModelCatalog::builtin());
    cfg.configure_providers(effective, inputs.model_override, catalog, &env_lookup)
        .map_err(|e| e.to_string())?;
    cfg.extensions.js_tools = Some(Arc::new(JsToolRegistry::with_roots(
        inputs.home.map(|home| home.join(".xylitol").join("tools")),
        Some(inputs.project_root.to_path_buf()),
    )));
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
        self,
        from_global_seq: u64,
        thread_id: Option<xylitol_sdk::ThreadId>,
        include_ephemeral: bool,
    ) -> Result<mpsc::Receiver<HostFrame>, String> {
        self.into_subscription_with_ack(from_global_seq, thread_id, include_ephemeral)
            .await
            .map(|(rx, _ack)| rx)
    }

    /// 与 `into_subscription` 相同，但同时返回服务端确认回执（含 `active_presences`）供桥接层原样转发。
    pub async fn into_subscription_with_ack(
        self,
        from_global_seq: u64,
        thread_id: Option<xylitol_sdk::ThreadId>,
        include_ephemeral: bool,
    ) -> Result<(mpsc::Receiver<HostFrame>, serde_json::Value), String> {
        self.into_subscription_with_ack_cancellable(
            from_global_seq,
            thread_id,
            include_ephemeral,
            tokio_util::sync::CancellationToken::new(),
        )
        .await
    }

    /// 可取消的流式订阅连接：取消令牌触发或接收端关闭时立刻退出读循环并关闭底层 UDS 连接。
    pub async fn into_subscription_with_ack_cancellable(
        mut self,
        from_global_seq: u64,
        thread_id: Option<xylitol_sdk::ThreadId>,
        include_ephemeral: bool,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<(mpsc::Receiver<HostFrame>, serde_json::Value), String> {
        let ack = self
            .rpc(HostRequest::SubscribeFacts {
                from_global_seq,
                thread_id,
                include_ephemeral,
            })
            .await?;
        let ack_result = match ack {
            HostFrame::Response {
                ok: true, result, ..
            } => result.unwrap_or_else(|| serde_json::json!({ "subscribed": true })),
            HostFrame::Response { error, .. } => {
                return Err(error.unwrap_or_else(|| "subscribe rejected".into()));
            }
            _ => return Err("unexpected subscribe ack".into()),
        };

        let (tx, rx) = mpsc::channel(256);
        let mut reader = self.reader;
        let _keep_writer_alive = self.writer;
        tokio::spawn(async move {
            let _writer_guard = _keep_writer_alive;
            let mut buf = String::new();
            loop {
                buf.clear();
                let read_res = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break,
                    _ = tx.closed() => break,
                    res = reader.read_line(&mut buf) => res,
                };
                let Ok(n) = read_res else {
                    break;
                };
                if n == 0 {
                    break;
                }
                let Ok(frame) = serde_json::from_str::<HostFrame>(&buf) else {
                    continue;
                };
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break,
                    send_res = tx.send(frame) => {
                        if send_res.is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Ok((rx, ack_result))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;
    use tokio_util::sync::CancellationToken;

    async fn spawn_subscription_server()
    -> (tempfile::TempDir, PathBuf, tokio::task::JoinHandle<usize>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket_path = dir.path().join("host.sock");
        let listener = UnixListener::bind(&socket_path).expect("bind");
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept");
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            let mut line = String::new();
            reader.read_line(&mut line).await.expect("read request");
            let envelope: HostRequestEnvelope =
                serde_json::from_str(&line).expect("parse envelope");
            let response = HostFrame::ok(
                envelope.request_id,
                serde_json::json!({ "subscribed": true }),
            );
            let mut payload = serde_json::to_string(&response).expect("serialize");
            payload.push('\n');
            write_half
                .write_all(payload.as_bytes())
                .await
                .expect("write ack");
            // ~keep 服务端继续等待对端关闭；读到 EOF 即证明客户端订阅已释放 UDS 连接。
            let mut rest = String::new();
            reader.read_line(&mut rest).await.unwrap_or(0)
        });
        (dir, socket_path, server)
    }

    #[tokio::test]
    async fn bridge_subscription_ack_forwards_active_presences() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket_path = dir.path().join("host.sock");
        let listener = UnixListener::bind(&socket_path).expect("bind");
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept");
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            let mut line = String::new();
            reader.read_line(&mut line).await.expect("read request");
            let envelope: HostRequestEnvelope =
                serde_json::from_str(&line).expect("parse envelope");
            assert!(matches!(
                envelope.request,
                HostRequest::SubscribeFacts { .. }
            ));
            let response = HostFrame::ok(
                envelope.request_id,
                serde_json::json!({
                    "subscribed": true,
                    "active_presences": [{
                        "client_id": "cli-1",
                        "client_kind": "tui",
                        "status": "attached"
                    }]
                }),
            );
            let mut payload = serde_json::to_string(&response).expect("serialize");
            payload.push('\n');
            write_half
                .write_all(payload.as_bytes())
                .await
                .expect("write ack");
        });

        let client = UdsClient::connect(&socket_path).await.expect("connect");
        let (_rx, ack) = client
            .into_subscription_with_ack(0, None, false)
            .await
            .expect("subscribe");
        server.await.expect("server join");
        assert_eq!(ack["subscribed"], true);
        assert_eq!(ack["active_presences"][0]["client_id"], "cli-1");
        assert_eq!(ack["active_presences"][0]["status"], "attached");
    }

    #[tokio::test]
    async fn cancelling_subscription_closes_uds_connection() {
        let (_dir, socket_path, server) = spawn_subscription_server().await;
        let client = UdsClient::connect(&socket_path).await.expect("connect");
        let cancel = CancellationToken::new();
        let (_rx, _ack) = client
            .into_subscription_with_ack_cancellable(0, None, false, cancel.clone())
            .await
            .expect("subscribe");
        cancel.cancel();
        let closed = tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("server timed out waiting for UDS close")
            .expect("server join");
        assert_eq!(
            closed, 0,
            "cancelled subscription must close the UDS connection"
        );
    }

    #[tokio::test]
    async fn dropping_subscription_receiver_closes_uds_connection() {
        let (_dir, socket_path, server) = spawn_subscription_server().await;
        let client = UdsClient::connect(&socket_path).await.expect("connect");
        let (rx, _ack) = client
            .into_subscription_with_ack_cancellable(0, None, false, CancellationToken::new())
            .await
            .expect("subscribe");
        drop(rx);
        let closed = tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("server timed out waiting for UDS close")
            .expect("server join");
        assert_eq!(closed, 0, "dropped receiver must close the UDS connection");
    }
}
