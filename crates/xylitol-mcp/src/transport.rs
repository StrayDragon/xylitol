//! 精简 MCP 双传输实现：Stdio 与 Streamable HTTP（彻底舍弃旧 SSE、`roots` 与 `sampling`）。

use crate::capabilities::{ClientCapBuildOptions, build_wire_client_capabilities};
use crate::oauth::{AuthRequiredInfo, parse_www_authenticate_resource_metadata};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

/// MCP 规范协商版本号（Streamable HTTP 世代）。
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// MCP 客户端统一错误类型。
#[derive(Debug, Error)]
pub enum McpError {
    #[error("mcp server `{server_id}` requires authentication (HTTP {})", info.status_code)]
    AuthRequired {
        server_id: String,
        info: AuthRequiredInfo,
    },
    #[error("mcp transport error: {0}")]
    Transport(String),
    #[error("mcp protocol error ({code}): {message}")]
    Protocol { code: i64, message: String },
    #[error("mcp server `{0}` not found")]
    UnknownServer(String),
    #[error("mcp server `{server_id}` not ready (phase={phase})")]
    NotReady { server_id: String, phase: String },
}

/// 单台 MCP Server 的传输配置（仅支持 Stdio 与 Streamable HTTP）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpTransportConfig {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    StreamableHttp {
        url: String,
        #[serde(default)]
        bearer_token: Option<String>,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

/// 从远端/本地 MCP Server 发现的单个工具元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_object_schema")]
    pub input_schema: Value,
}

fn default_object_schema() -> Value {
    json!({ "type": "object" })
}

/// 从 MCP Server 发现的资源摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpResourceInfo {
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
}

/// 从 MCP Server 发现的提示模板摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpPromptInfo {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// 握手响应中解析出的 Server 能力位。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerCaps {
    pub has_tools: bool,
    pub tools_list_changed: bool,
    pub has_resources: bool,
    pub has_prompts: bool,
}

/// 单次连接与发现完成后的全量快照。
#[derive(Debug, Clone, Default)]
pub struct McpDiscoverySnapshot {
    pub instructions: Option<String>,
    pub server_caps: McpServerCaps,
    pub tools: Vec<McpToolInfo>,
    pub resources: Vec<McpResourceInfo>,
    pub prompts: Vec<McpPromptInfo>,
}

/// 统一 MCP 传输连接抽象（Stdio 与 Streamable HTTP 共用，也便于单测注入内存伪连接）。
#[async_trait]
pub trait McpConnection: Send + Sync {
    async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value, McpError>;
    async fn list_tools(&self) -> Result<Vec<McpToolInfo>, McpError>;
    async fn read_resource(&self, uri: &str) -> Result<Value, McpError>;
    async fn get_prompt(&self, name: &str, arguments: Option<Value>) -> Result<Value, McpError>;
}

/// Stdio 子进程 JSON-RPC 2.0 传输连接（Drop 时 kill_on_drop 回收子进程）。
pub struct StdioMcpConnection {
    io: Mutex<StdioIo>,
    next_id: AtomicU64,
}

struct StdioIo {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl StdioMcpConnection {
    /// 拉起 Stdio 子进程并执行标准 `initialize` → `notifications/initialized` → 目录发现。
    pub async fn connect(
        command: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        cap_opts: ClientCapBuildOptions,
        timeout: Duration,
    ) -> Result<(Self, McpDiscoverySnapshot), McpError> {
        let mut cmd = Command::new(command);
        cmd.args(args)
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| McpError::Transport(format!("spawn stdio mcp `{command}`: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::Transport("missing child stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpError::Transport("missing child stdout".into()))?;

        let conn = Self {
            io: Mutex::new(StdioIo {
                _child: child,
                stdin,
                stdout: BufReader::new(stdout),
            }),
            next_id: AtomicU64::new(1),
        };

        let snapshot = tokio::time::timeout(timeout, conn.handshake_and_discover(cap_opts))
            .await
            .map_err(|_| McpError::Transport("stdio mcp initialize timed out".into()))??;
        Ok((conn, snapshot))
    }

    async fn send_rpc(&self, method: &str, params: Value) -> Result<Value, McpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut guard = self.io.lock().await;
        let mut line =
            serde_json::to_string(&req).map_err(|e| McpError::Transport(e.to_string()))?;
        line.push('\n');
        guard
            .stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| McpError::Transport(format!("stdio write: {e}")))?;
        guard
            .stdin
            .flush()
            .await
            .map_err(|e| McpError::Transport(format!("stdio flush: {e}")))?;

        let mut buf = String::new();
        loop {
            buf.clear();
            let n = guard
                .stdout
                .read_line(&mut buf)
                .await
                .map_err(|e| McpError::Transport(format!("stdio read: {e}")))?;
            if n == 0 {
                return Err(McpError::Transport("stdio mcp closed stdout".into()));
            }
            let trimmed = buf.trim();
            if trimmed.is_empty() {
                continue;
            }
            let msg: Value = serde_json::from_str(trimmed)
                .map_err(|e| McpError::Transport(format!("stdio parse json: {e}")))?;
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                return unwrap_jsonrpc_result(msg);
            }
        }
    }

    async fn send_notification(&self, method: &str, params: Value) -> Result<(), McpError> {
        let req = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let mut guard = self.io.lock().await;
        let mut line =
            serde_json::to_string(&req).map_err(|e| McpError::Transport(e.to_string()))?;
        line.push('\n');
        guard
            .stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| McpError::Transport(format!("stdio notify write: {e}")))?;
        guard
            .stdin
            .flush()
            .await
            .map_err(|e| McpError::Transport(format!("stdio notify flush: {e}")))
    }

    async fn handshake_and_discover(
        &self,
        cap_opts: ClientCapBuildOptions,
    ) -> Result<McpDiscoverySnapshot, McpError> {
        let caps = build_wire_client_capabilities(cap_opts);
        let init_res = self
            .send_rpc(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": caps,
                    "clientInfo": {
                        "name": "xylitol",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
            )
            .await?;
        self.send_notification("notifications/initialized", json!({}))
            .await?;
        let mut snap = parse_initialize_result(&init_res);
        if snap.server_caps.has_tools {
            snap.tools = self.list_tools().await?;
        }
        if snap.server_caps.has_resources
            && let Ok(val) = self.send_rpc("resources/list", json!({})).await
        {
            snap.resources = parse_resources_list(&val);
        }
        if snap.server_caps.has_prompts
            && let Ok(val) = self.send_rpc("prompts/list", json!({})).await
        {
            snap.prompts = parse_prompts_list(&val);
        }
        Ok(snap)
    }
}

#[async_trait]
impl McpConnection for StdioMcpConnection {
    async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value, McpError> {
        self.send_rpc(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
        .await
    }

    async fn list_tools(&self) -> Result<Vec<McpToolInfo>, McpError> {
        let val = self.send_rpc("tools/list", json!({})).await?;
        Ok(parse_tools_list(&val))
    }

    async fn read_resource(&self, uri: &str) -> Result<Value, McpError> {
        self.send_rpc("resources/read", json!({ "uri": uri })).await
    }

    async fn get_prompt(&self, name: &str, arguments: Option<Value>) -> Result<Value, McpError> {
        self.send_rpc(
            "prompts/get",
            json!({ "name": name, "arguments": arguments.unwrap_or_else(|| json!({})) }),
        )
        .await
    }
}

/// Streamable HTTP（JSON + 可选 SSE 响应体 + `Mcp-Session-Id` + 401/403 `NeedsAuth`）连接。
pub struct StreamableHttpMcpConnection {
    server_id: String,
    url: String,
    bearer_token: Option<String>,
    headers: BTreeMap<String, String>,
    client: reqwest::Client,
    session_id: Mutex<Option<String>>,
    next_id: AtomicU64,
}

impl StreamableHttpMcpConnection {
    /// 连接 Streamable HTTP MCP Server 并完成握手与目录发现。
    pub async fn connect(
        server_id: impl Into<String>,
        url: impl Into<String>,
        bearer_token: Option<String>,
        headers: BTreeMap<String, String>,
        cap_opts: ClientCapBuildOptions,
        timeout: Duration,
    ) -> Result<(Self, McpDiscoverySnapshot), McpError> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| McpError::Transport(format!("build http client: {e}")))?;
        let conn = Self {
            server_id: server_id.into(),
            url: url.into(),
            bearer_token,
            headers,
            client,
            session_id: Mutex::new(None),
            next_id: AtomicU64::new(1),
        };
        let caps = build_wire_client_capabilities(cap_opts);
        let init_res = conn
            .send_rpc(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": caps,
                    "clientInfo": {
                        "name": "xylitol",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
            )
            .await?;
        let _ = conn
            .send_notification("notifications/initialized", json!({}))
            .await;

        let mut snap = parse_initialize_result(&init_res);
        if snap.server_caps.has_tools {
            snap.tools = conn.list_tools().await?;
        }
        if snap.server_caps.has_resources
            && let Ok(val) = conn.send_rpc("resources/list", json!({})).await
        {
            snap.resources = parse_resources_list(&val);
        }
        if snap.server_caps.has_prompts
            && let Ok(val) = conn.send_rpc("prompts/list", json!({})).await
        {
            snap.prompts = parse_prompts_list(&val);
        }
        Ok((conn, snap))
    }

    async fn send_rpc(&self, method: &str, params: Value) -> Result<Value, McpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let resp = self.post_json(&body).await?;
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let text = resp
            .text()
            .await
            .map_err(|e| McpError::Transport(format!("read http body: {e}")))?;

        let msg: Value = if content_type.contains("text/event-stream") {
            extract_sse_jsonrpc(&text, id)?
        } else {
            serde_json::from_str(&text)
                .map_err(|e| McpError::Transport(format!("parse http json: {e}")))?
        };
        unwrap_jsonrpc_result(msg)
    }

    async fn send_notification(&self, method: &str, params: Value) -> Result<(), McpError> {
        let body = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let _ = self.post_json(&body).await?;
        Ok(())
    }

    async fn post_json(&self, body: &Value) -> Result<reqwest::Response, McpError> {
        let mut req = self
            .client
            .post(&self.url)
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/event-stream",
            )
            .header("MCP-Protocol-Version", MCP_PROTOCOL_VERSION)
            .json(body);

        if let Some(tok) = &self.bearer_token {
            req = req.bearer_auth(tok);
        }
        if let Some(sid) = self.session_id.lock().await.as_deref() {
            req = req.header("Mcp-Session-Id", sid);
        }
        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }

        let resp = req
            .send()
            .await
            .map_err(|e| McpError::Transport(format!("http post `{}`: {e}", self.url)))?;

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            *self.session_id.lock().await = Some(sid.to_owned());
        }

        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            let www = resp
                .headers()
                .get(reqwest::header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let metadata = parse_www_authenticate_resource_metadata(www);
            return Err(McpError::AuthRequired {
                server_id: self.server_id.clone(),
                info: AuthRequiredInfo {
                    status_code: status.as_u16(),
                    resource_metadata_url: metadata,
                    detail: format!("HTTP {status}; run `xylitol mcp auth {}`", self.server_id),
                },
            });
        }
        if !status.is_success() {
            let err_body = resp.text().await.unwrap_or_default();
            return Err(McpError::Transport(format!(
                "http status {status}: {err_body}"
            )));
        }
        Ok(resp)
    }
}

#[async_trait]
impl McpConnection for StreamableHttpMcpConnection {
    async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value, McpError> {
        self.send_rpc(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
        .await
    }

    async fn list_tools(&self) -> Result<Vec<McpToolInfo>, McpError> {
        let val = self.send_rpc("tools/list", json!({})).await?;
        Ok(parse_tools_list(&val))
    }

    async fn read_resource(&self, uri: &str) -> Result<Value, McpError> {
        self.send_rpc("resources/read", json!({ "uri": uri })).await
    }

    async fn get_prompt(&self, name: &str, arguments: Option<Value>) -> Result<Value, McpError> {
        self.send_rpc(
            "prompts/get",
            json!({ "name": name, "arguments": arguments.unwrap_or_else(|| json!({})) }),
        )
        .await
    }
}

fn extract_sse_jsonrpc(sse: &str, expected_id: u64) -> Result<Value, McpError> {
    let mut last_json = None;
    for line in sse.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let trimmed = data.trim();
            if trimmed.is_empty() || trimmed == "[DONE]" {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                if val.get("id").and_then(Value::as_u64) == Some(expected_id) {
                    return Ok(val);
                }
                last_json = Some(val);
            }
        }
    }
    last_json.ok_or_else(|| McpError::Transport("empty SSE response stream".into()))
}

fn unwrap_jsonrpc_result(msg: Value) -> Result<Value, McpError> {
    if let Some(err) = msg.get("error") {
        let code = err.get("code").and_then(Value::as_i64).unwrap_or(-32000);
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown jsonrpc error")
            .to_owned();
        return Err(McpError::Protocol { code, message });
    }
    Ok(msg.get("result").cloned().unwrap_or(Value::Null))
}

fn parse_initialize_result(result: &Value) -> McpDiscoverySnapshot {
    let caps = result.get("capabilities").unwrap_or(&Value::Null);
    let has_tools = caps.get("tools").is_some() && !caps["tools"].is_null();
    let tools_list_changed = caps
        .get("tools")
        .and_then(|t| t.get("listChanged"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_resources = caps.get("resources").is_some() && !caps["resources"].is_null();
    let has_prompts = caps.get("prompts").is_some() && !caps["prompts"].is_null();
    let instructions = result
        .get("instructions")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    McpDiscoverySnapshot {
        instructions,
        server_caps: McpServerCaps {
            has_tools,
            tools_list_changed,
            has_resources,
            has_prompts,
        },
        tools: vec![],
        resources: vec![],
        prompts: vec![],
    }
}

fn parse_tools_list(val: &Value) -> Vec<McpToolInfo> {
    let mut tools: Vec<McpToolInfo> = val
        .get("tools")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let name = item.get("name")?.as_str()?.to_owned();
                    let description = item
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let input_schema = item
                        .get("inputSchema")
                        .or_else(|| item.get("input_schema"))
                        .cloned()
                        .unwrap_or_else(default_object_schema);
                    Some(McpToolInfo {
                        name,
                        description,
                        input_schema,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    tools
}

fn parse_resources_list(val: &Value) -> Vec<McpResourceInfo> {
    let mut items: Vec<McpResourceInfo> = val
        .get("resources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(McpResourceInfo {
                        uri: item.get("uri")?.as_str()?.to_owned(),
                        name: item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                        description: item
                            .get("description")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                        mime_type: item
                            .get("mimeType")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    items.sort_by(|a, b| a.uri.cmp(&b.uri));
    items
}

fn parse_prompts_list(val: &Value) -> Vec<McpPromptInfo> {
    let mut items: Vec<McpPromptInfo> = val
        .get("prompts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(McpPromptInfo {
                        name: item.get("name")?.as_str()?.to_owned(),
                        description: item
                            .get("description")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items
}
