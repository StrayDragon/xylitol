//! `McpHub`：configured-only 零阻塞后台并发预热、`generation: u64` 世代号保护重连与单调 `revision`。

use crate::capabilities::ClientCapBuildOptions;
use crate::transport::{
    McpConnection, McpDiscoverySnapshot, McpError, McpPromptInfo, McpResourceInfo, McpServerCaps,
    McpToolInfo, McpTransportConfig, StdioMcpConnection, StreamableHttpMcpConnection,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::Notify;

/// MCP Server 运行态阶段（与 `xylitol-host` 的 `McpServerPhase` 字段名对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpPhase {
    Connecting,
    Ready,
    NeedsAuth,
    Failed,
    Disabled,
}

/// 单台 MCP Server 的只读运行态摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerStateSummary {
    pub server_id: String,
    pub phase: McpPhase,
    pub tool_count: usize,
    pub generation: u64,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// 单台 MCP Server 的静态配置项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub transport: McpTransportConfig,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default = "default_connect_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_connect_timeout_ms() -> u64 {
    10_000
}

/// 顶层 MCP 配置集合（空配置时不装配、不拉任何子进程）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct McpConfig {
    #[serde(default)]
    pub servers: BTreeMap<String, McpServerConfig>,
}

/// 单台 Server 的内部快照视图（供 `delta.rs` 与 `gateway.rs` 只读访问）。
#[derive(Debug, Clone)]
pub struct ServerRecordSnapshot {
    pub server_id: String,
    pub phase: McpPhase,
    pub generation: u64,
    pub instructions: Option<String>,
    pub server_caps: McpServerCaps,
    pub tools: Vec<McpToolInfo>,
    pub resources: Vec<McpResourceInfo>,
    pub prompts: Vec<McpPromptInfo>,
    pub last_error: Option<String>,
}

struct ServerEntry {
    config: McpServerConfig,
    phase: McpPhase,
    generation: u64,
    connection: Option<Arc<dyn McpConnection>>,
    instructions: Option<String>,
    server_caps: McpServerCaps,
    tools: Vec<McpToolInfo>,
    resources: Vec<McpResourceInfo>,
    prompts: Vec<McpPromptInfo>,
    last_error: Option<String>,
}

struct HubState {
    revision: u64,
    servers: BTreeMap<String, ServerEntry>,
}

/// 精简 MCP 宿主中心：零阻塞并发预热 + 世代号防旧回调污染 + 结构化未就绪错误。
pub struct McpHub {
    state: RwLock<HubState>,
    cap_opts: ClientCapBuildOptions,
    changed: Notify,
}

impl McpHub {
    /// 构造 `McpHub`；若 `config.servers` 为空则零后台任务、零子进程。
    pub fn new(config: McpConfig, cap_opts: ClientCapBuildOptions) -> Arc<Self> {
        let mut servers = BTreeMap::new();
        for (id, srv) in config.servers {
            let phase = if srv.disabled {
                McpPhase::Disabled
            } else {
                McpPhase::Connecting
            };
            servers.insert(
                id,
                ServerEntry {
                    config: srv,
                    phase,
                    generation: 1,
                    connection: None,
                    instructions: None,
                    server_caps: McpServerCaps::default(),
                    tools: vec![],
                    resources: vec![],
                    prompts: vec![],
                    last_error: None,
                },
            );
        }
        Arc::new(Self {
            state: RwLock::new(HubState {
                revision: if servers.is_empty() { 0 } else { 1 },
                servers,
            }),
            cap_opts,
            changed: Notify::new(),
        })
    }

    /// 是否未配置任何 MCP Server（configured-only 判定）。
    pub fn is_empty(&self) -> bool {
        self.state.read().unwrap().servers.is_empty()
    }

    /// 返回单调递增的全局目录修订号。
    pub fn revision(&self) -> u64 {
        self.state.read().unwrap().revision
    }

    /// 返回全部已配置 Server 的只读状态摘要。
    pub fn statuses(&self) -> Vec<McpServerStateSummary> {
        let guard = self.state.read().unwrap();
        guard
            .servers
            .iter()
            .map(|(id, entry)| McpServerStateSummary {
                server_id: id.clone(),
                phase: entry.phase,
                tool_count: entry.tools.len(),
                generation: entry.generation,
                last_error: entry.last_error.clone(),
            })
            .collect()
    }

    /// 导出全部 Server 的只读快照（按 `server_id` 字典序确定性排列）。
    pub fn server_snapshots(&self) -> Vec<ServerRecordSnapshot> {
        let guard = self.state.read().unwrap();
        guard
            .servers
            .iter()
            .map(|(id, e)| ServerRecordSnapshot {
                server_id: id.clone(),
                phase: e.phase,
                generation: e.generation,
                instructions: e.instructions.clone(),
                server_caps: e.server_caps.clone(),
                tools: e.tools.clone(),
                resources: e.resources.clone(),
                prompts: e.prompts.clone(),
                last_error: e.last_error.clone(),
            })
            .collect()
    }

    /// 是否存在任一已就绪 Server 声明了 `resources` 能力。
    pub fn any_has_resources(&self) -> bool {
        self.state
            .read()
            .unwrap()
            .servers
            .values()
            .any(|e| e.server_caps.has_resources)
    }

    /// 是否存在任一已就绪 Server 声明了 `prompts` 能力。
    pub fn any_has_prompts(&self) -> bool {
        self.state
            .read()
            .unwrap()
            .servers
            .values()
            .any(|e| e.server_caps.has_prompts)
    }

    /// 零阻塞并发启动所有非禁用 Server 的后台连接与发现。
    pub fn start_warmup(self: &Arc<Self>) {
        let targets: Vec<(String, McpServerConfig, u64)> = {
            let guard = self.state.read().unwrap();
            guard
                .servers
                .iter()
                .filter(|(_, e)| !e.config.disabled)
                .map(|(id, e)| (id.clone(), e.config.clone(), e.generation))
                .collect()
        };

        for (server_id, cfg, generation) in targets {
            let hub = Arc::clone(self);
            tokio::spawn(async move {
                hub.connect_one(server_id, cfg, generation).await;
            });
        }
    }

    /// 递增指定 Server 的世代号并触发受保护重连（旧代在途回调写回将被静默丢弃）。
    pub fn reconnect_server(self: &Arc<Self>, server_id: &str) -> Result<u64, McpError> {
        let (cfg, next_gen) = {
            let mut guard = self.state.write().unwrap();
            let Some(entry) = guard.servers.get_mut(server_id) else {
                return Err(McpError::UnknownServer(server_id.to_owned()));
            };
            entry.generation += 1;
            entry.phase = McpPhase::Connecting;
            entry.connection = None;
            entry.last_error = None;
            let cfg = entry.config.clone();
            let gen_no = entry.generation;
            guard.revision += 1;
            (cfg, gen_no)
        };
        self.changed.notify_waiters();

        let hub = Arc::clone(self);
        let id = server_id.to_owned();
        tokio::spawn(async move {
            hub.connect_one(id, cfg, next_gen).await;
        });
        Ok(next_gen)
    }

    /// 仅递增指定 Server 的世代号（供配置重载、OAuth 刷新与世代号单测使用）。
    pub fn bump_generation(&self, server_id: &str) -> Result<u64, McpError> {
        let mut guard = self.state.write().unwrap();
        let Some(entry) = guard.servers.get_mut(server_id) else {
            return Err(McpError::UnknownServer(server_id.to_owned()));
        };
        entry.generation += 1;
        entry.phase = McpPhase::Connecting;
        let g = entry.generation;
        guard.revision += 1;
        drop(guard);
        self.changed.notify_waiters();
        Ok(g)
    }

    /// 受世代号保护的状态提交入口：若 `expected_generation != current_generation` 则静默丢弃并返回 `false`。
    pub fn apply_generation_guarded_ready(
        &self,
        server_id: &str,
        expected_generation: u64,
        connection: Arc<dyn McpConnection>,
        snapshot: McpDiscoverySnapshot,
    ) -> bool {
        let mut guard = self.state.write().unwrap();
        let Some(entry) = guard.servers.get_mut(server_id) else {
            return false;
        };
        if entry.generation != expected_generation {
            return false;
        }
        entry.phase = McpPhase::Ready;
        entry.connection = Some(connection);
        entry.instructions = snapshot.instructions;
        entry.server_caps = snapshot.server_caps;
        entry.tools = snapshot.tools;
        entry.resources = snapshot.resources;
        entry.prompts = snapshot.prompts;
        entry.last_error = None;
        guard.revision += 1;
        drop(guard);
        self.changed.notify_waiters();
        true
    }

    /// 受世代号保护的失败 / `NeedsAuth` 状态写回入口。
    pub fn apply_generation_guarded_error(
        &self,
        server_id: &str,
        expected_generation: u64,
        err: &McpError,
    ) -> bool {
        let mut guard = self.state.write().unwrap();
        let Some(entry) = guard.servers.get_mut(server_id) else {
            return false;
        };
        if entry.generation != expected_generation {
            return false;
        }
        match err {
            McpError::AuthRequired { info, .. } => {
                entry.phase = McpPhase::NeedsAuth;
                entry.last_error = Some(info.detail.clone());
            }
            other => {
                entry.phase = McpPhase::Failed;
                entry.last_error = Some(other.to_string());
            }
        }
        entry.connection = None;
        guard.revision += 1;
        drop(guard);
        self.changed.notify_waiters();
        true
    }

    /// 处理 `notifications/tools/list_changed`：在当前连接上刷新工具目录并推进 `revision`。
    pub async fn handle_tools_list_changed(&self, server_id: &str) -> Result<usize, McpError> {
        let (conn, gen_no) = {
            let guard = self.state.read().unwrap();
            let Some(entry) = guard.servers.get(server_id) else {
                return Err(McpError::UnknownServer(server_id.to_owned()));
            };
            let Some(conn) = entry.connection.clone() else {
                return Err(McpError::NotReady {
                    server_id: server_id.to_owned(),
                    phase: format!("{:?}", entry.phase),
                });
            };
            (conn, entry.generation)
        };
        let tools = conn.list_tools().await?;
        let count = tools.len();
        let mut guard = self.state.write().unwrap();
        if let Some(entry) = guard.servers.get_mut(server_id)
            && entry.generation == gen_no
        {
            entry.tools = tools;
            guard.revision += 1;
        }
        drop(guard);
        self.changed.notify_waiters();
        Ok(count)
    }

    /// 有界等待全部非禁用 Server 离开 `Connecting` 态（供 `xylitol print --wait-mcp` 使用）。
    pub async fn wait_settled(&self, timeout: Duration) {
        if timeout.is_zero() {
            return;
        }
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let any_connecting = self
                .state
                .read()
                .unwrap()
                .servers
                .values()
                .any(|e| e.phase == McpPhase::Connecting);
            if !any_connecting {
                return;
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return;
            }
            if tokio::time::timeout(remaining, self.changed.notified())
                .await
                .is_err()
            {
                return;
            }
        }
    }

    /// 检索已就绪 Server 下的匹配工具（按 `server_id` 与 `name` 字典序返回）。
    pub fn search_tools(
        &self,
        query: &str,
        server_filter: Option<&str>,
    ) -> Vec<(String, String, String)> {
        let q = query.trim().to_ascii_lowercase();
        let guard = self.state.read().unwrap();
        let mut hits = Vec::new();
        for (server_id, entry) in &guard.servers {
            if entry.phase != McpPhase::Ready {
                continue;
            }
            if let Some(target) = server_filter
                && target != server_id
            {
                continue;
            }
            for tool in &entry.tools {
                let hay_name = tool.name.to_ascii_lowercase();
                let hay_desc = tool.description.to_ascii_lowercase();
                if q.is_empty() || hay_name.contains(&q) || hay_desc.contains(&q) {
                    hits.push((
                        server_id.clone(),
                        tool.name.clone(),
                        tool.description.clone(),
                    ));
                }
            }
        }
        hits
    }

    /// 按需获取单工具完整 JSON Schema 描述。
    pub fn describe_tool(&self, server_id: &str, tool_name: &str) -> Result<McpToolInfo, McpError> {
        let guard = self.state.read().unwrap();
        let Some(entry) = guard.servers.get(server_id) else {
            return Err(McpError::UnknownServer(server_id.to_owned()));
        };
        if entry.phase != McpPhase::Ready {
            return Err(Self::not_ready_error(server_id, entry));
        }
        entry
            .tools
            .iter()
            .find(|t| t.name == tool_name)
            .cloned()
            .ok_or_else(|| McpError::Protocol {
                code: -32601,
                message: format!("tool `{tool_name}` not found on server `{server_id}`"),
            })
    }

    /// 调用已就绪 Server 上的目标工具；未就绪或需鉴权时立即返回结构化错误，绝不阻塞等待。
    pub async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: Value,
    ) -> Result<Value, McpError> {
        let conn = self.ready_connection(server_id)?;
        conn.call_tool(tool_name, arguments).await
    }

    /// 读取指定 Server 的资源内容。
    pub async fn read_resource(&self, server_id: &str, uri: &str) -> Result<Value, McpError> {
        let conn = self.ready_connection(server_id)?;
        conn.read_resource(uri).await
    }

    /// 获取指定 Server 的提示模板内容。
    pub async fn get_prompt(
        &self,
        server_id: &str,
        name: &str,
        arguments: Option<Value>,
    ) -> Result<Value, McpError> {
        let conn = self.ready_connection(server_id)?;
        conn.get_prompt(name, arguments).await
    }

    fn ready_connection(&self, server_id: &str) -> Result<Arc<dyn McpConnection>, McpError> {
        let guard = self.state.read().unwrap();
        let Some(entry) = guard.servers.get(server_id) else {
            return Err(McpError::UnknownServer(server_id.to_owned()));
        };
        if entry.phase != McpPhase::Ready {
            return Err(Self::not_ready_error(server_id, entry));
        }
        entry
            .connection
            .clone()
            .ok_or_else(|| Self::not_ready_error(server_id, entry))
    }

    fn not_ready_error(server_id: &str, entry: &ServerEntry) -> McpError {
        if entry.phase == McpPhase::NeedsAuth {
            return McpError::AuthRequired {
                server_id: server_id.to_owned(),
                info: crate::oauth::AuthRequiredInfo {
                    status_code: 401,
                    resource_metadata_url: None,
                    detail: entry
                        .last_error
                        .clone()
                        .unwrap_or_else(|| format!("run `xylitol mcp auth {server_id}`")),
                },
            };
        }
        McpError::NotReady {
            server_id: server_id.to_owned(),
            phase: format!("{:?}", entry.phase),
        }
    }

    async fn connect_one(&self, server_id: String, cfg: McpServerConfig, generation: u64) {
        let timeout = Duration::from_millis(cfg.timeout_ms);
        let res: Result<(Arc<dyn McpConnection>, McpDiscoverySnapshot), McpError> =
            match &cfg.transport {
                McpTransportConfig::Stdio { command, args, env } => {
                    StdioMcpConnection::connect(command, args, env, self.cap_opts, timeout)
                        .await
                        .map(|(c, s)| (Arc::new(c) as Arc<dyn McpConnection>, s))
                }
                McpTransportConfig::StreamableHttp {
                    url,
                    bearer_token,
                    headers,
                } => StreamableHttpMcpConnection::connect(
                    &server_id,
                    url,
                    bearer_token.clone(),
                    headers.clone(),
                    self.cap_opts,
                    timeout,
                )
                .await
                .map(|(c, s)| (Arc::new(c) as Arc<dyn McpConnection>, s)),
            };

        match res {
            Ok((conn, snap)) => {
                let _ = self.apply_generation_guarded_ready(&server_id, generation, conn, snap);
            }
            Err(err) => {
                let _ = self.apply_generation_guarded_error(&server_id, generation, &err);
            }
        }
    }
}
