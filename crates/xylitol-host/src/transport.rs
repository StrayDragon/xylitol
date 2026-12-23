//! CS 传输层：本地 UDS（`0600` + 同 UID 校验）与回环 HTTP/WebSocket，以及多客户端事件广播。

use crate::assembly::{HostError, HostRuntime};
use crate::protocol::{
    AttachThreadResponse, CONTEXT_DELTA_NAMESPACE, HostFrame, HostRequest, HostRequestEnvelope,
    MCP_CONTEXT_DELTA_EXT_TYPE, Principal,
};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, Response, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::fs;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_core::{CreateThreadRequest, SubmitInputRequest};
use xylitol_sdk::*;

/// 客户端中立的请求分发器（UDS 与 HTTP/WS 共用同一语义逻辑）。
#[derive(Clone)]
pub struct HostDispatcher {
    runtime: Arc<HostRuntime>,
}

impl HostDispatcher {
    /// 构造请求分发器。
    pub fn new(runtime: Arc<HostRuntime>) -> Self {
        Self { runtime }
    }

    /// 访问底层 `HostRuntime`。
    pub fn runtime(&self) -> &Arc<HostRuntime> {
        &self.runtime
    }

    /// 以 V1 本地默认 `LocalAdmin` 主体处理单次非流式 RPC 请求。
    pub async fn handle_rpc(&self, env: HostRequestEnvelope) -> HostFrame {
        self.handle_rpc_as(env, &Principal::local_admin()).await
    }

    /// 以显式认证后的 `Principal` 身份处理单次非流式 RPC 请求。
    pub async fn handle_rpc_as(
        &self,
        env: HostRequestEnvelope,
        principal: &Principal,
    ) -> HostFrame {
        let req_id = env.request_id;
        match env.request {
            HostRequest::Health => HostFrame::ok(req_id, serde_json::json!({ "status": "ok" })),
            HostRequest::GetMcpStatus => {
                let statuses = self
                    .runtime
                    .mcp_bridge()
                    .map(|b| b.statuses())
                    .unwrap_or_default();
                HostFrame::ok(req_id, statuses)
            }
            HostRequest::OpenOrAttachThread {
                project_root,
                worktree_path,
                session_id,
                title,
                initial_goal,
            } => {
                let canonical = fs::canonicalize(&project_root).unwrap_or(project_root);
                let existing = self
                    .runtime
                    .engine()
                    .store()
                    .list_threads(ThreadFilter {
                        project_root: Some(canonical.clone()),
                        session_id: session_id.clone(),
                        include_archived: false,
                        limit: 1,
                    })
                    .await;
                let thread = match existing {
                    Ok(mut list) if !list.is_empty() && worktree_path.is_none() => list.remove(0),
                    Ok(_) => {
                        if !principal.can_mutate() {
                            return HostFrame::err(
                                req_id,
                                "forbidden: viewer principal cannot create a thread",
                            );
                        }
                        match self
                            .runtime
                            .engine()
                            .create_thread(CreateThreadRequest {
                                thread_id: None,
                                session_id,
                                project_root: canonical,
                                worktree_path,
                                parent_thread_id: None,
                                fork_at_seq: None,
                                title,
                                initial_goal,
                            })
                            .await
                        {
                            Ok(t) => t,
                            Err(e) => return HostFrame::err(req_id, e.to_string()),
                        }
                    }
                    Err(e) => return HostFrame::err(req_id, e.to_string()),
                };

                let active_epoch = self
                    .runtime
                    .engine()
                    .store()
                    .get_active_epoch(&thread.thread_id)
                    .await
                    .ok()
                    .flatten();
                let pending_decisions = self
                    .runtime
                    .engine()
                    .store()
                    .list_pending_decisions(Some(&thread.thread_id))
                    .await
                    .unwrap_or_default();

                HostFrame::ok(
                    req_id,
                    AttachThreadResponse {
                        thread,
                        active_epoch,
                        pending_decisions,
                    },
                )
            }
            HostRequest::SubmitInput {
                thread_id,
                content,
                attachments,
                source,
                idempotency_key,
            } => {
                if !principal.can_mutate() {
                    return HostFrame::err(req_id, "forbidden: viewer principal cannot submit");
                }
                // ~keep 同仓串行写保护：新轮次将写许可作为 TurnLease 移交至后台轮次全程持有；Running 态 steer 跳过加锁防止自死锁。
                let thread = match self.runtime.engine().store().get_thread(&thread_id).await {
                    Ok(Some(t)) => t,
                    Ok(None) => {
                        return HostFrame::err(req_id, format!("thread {thread_id} not found"));
                    }
                    Err(e) => return HostFrame::err(req_id, e.to_string()),
                };
                let is_running = thread.status == ThreadStatus::Running;
                let lease: Option<xylitol_core::TurnLease> = if is_running {
                    None
                } else {
                    let permit = self
                        .runtime
                        .write_coordinator()
                        .acquire_write_permit(thread.effective_local_dir())
                        .await;
                    Some(Box::new(permit))
                };

                // ~keep Turn 边界幂等 McpContextDelta：仅在非 Running 新轮次入口触发，严禁在 Running steer 或 Turn 中途注入。
                if !is_running
                    && let Err(e) = self.maybe_commit_mcp_context_delta(&thread, &content).await
                {
                    return HostFrame::err(req_id, e);
                }

                match self
                    .runtime
                    .engine()
                    .submit_input_with_lease(
                        SubmitInputRequest {
                            thread_id,
                            content,
                            attachments,
                            source,
                            idempotency_key,
                        },
                        lease,
                    )
                    .await
                {
                    Ok(outcome) => HostFrame::ok(
                        req_id,
                        serde_json::json!({ "outcome": format!("{outcome:?}") }),
                    ),
                    Err(e) => HostFrame::err(req_id, e.to_string()),
                }
            }
            HostRequest::CancelTurn { thread_id } => {
                if !principal.can_mutate() {
                    return HostFrame::err(req_id, "forbidden: viewer principal cannot cancel");
                }
                match self.runtime.engine().cancel_turn(&thread_id).await {
                    Ok(cancelled) => {
                        HostFrame::ok(req_id, serde_json::json!({ "cancelled": cancelled }))
                    }
                    Err(e) => HostFrame::err(req_id, e.to_string()),
                }
            }
            HostRequest::RewindProject {
                thread_id,
                target_checkpoint_id,
                scope,
            } => {
                if !principal.can_mutate() {
                    return HostFrame::err(req_id, "forbidden: viewer principal cannot rewind");
                }
                let effective_dir = match self.runtime.engine().store().get_thread(&thread_id).await
                {
                    Ok(Some(t)) => t.effective_local_dir().to_path_buf(),
                    Ok(None) => {
                        return HostFrame::err(req_id, format!("thread {thread_id} not found"));
                    }
                    Err(e) => return HostFrame::err(req_id, e.to_string()),
                };
                let _permit = self
                    .runtime
                    .write_coordinator()
                    .acquire_write_permit(&effective_dir)
                    .await;
                match self
                    .runtime
                    .engine()
                    .rewind_project(&thread_id, &target_checkpoint_id, scope)
                    .await
                {
                    Ok(diff) => HostFrame::ok(req_id, diff),
                    Err(e) => HostFrame::err(req_id, e.to_string()),
                }
            }
            HostRequest::ResolveDecision {
                decision_token,
                outcome,
                actor,
                reason,
                idempotency_key,
            } => {
                if !principal.can_mutate() {
                    return HostFrame::err(
                        req_id,
                        "forbidden: viewer principal cannot resolve decisions",
                    );
                }
                let lease: Option<xylitol_core::TurnLease> =
                    if matches!(outcome, DecisionOutcome::Approved { .. }) {
                        if let Ok(Some(pending)) = self
                            .runtime
                            .engine()
                            .store()
                            .get_pending_decision(&decision_token)
                            .await
                            && let Ok(Some(t)) = self
                                .runtime
                                .engine()
                                .store()
                                .get_thread(&pending.thread_id)
                                .await
                        {
                            let permit = self
                                .runtime
                                .write_coordinator()
                                .acquire_write_permit(t.effective_local_dir())
                                .await;
                            Some(Box::new(permit))
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                match self
                    .runtime
                    .engine()
                    .resolve_decision_with_lease(
                        &decision_token,
                        outcome,
                        actor.or_else(|| Some(principal.actor_id.clone())),
                        reason,
                        idempotency_key,
                        lease,
                    )
                    .await
                {
                    Ok(res) => {
                        HostFrame::ok(req_id, serde_json::json!({ "result": format!("{res:?}") }))
                    }
                    Err(e) => HostFrame::err(req_id, e.to_string()),
                }
            }
            HostRequest::GetSessionView { session_id } => {
                match self
                    .runtime
                    .engine()
                    .store()
                    .list_threads(ThreadFilter {
                        project_root: None,
                        session_id: Some(session_id.clone()),
                        include_archived: false,
                        limit: 128,
                    })
                    .await
                {
                    Ok(list) if !list.is_empty() => {
                        let primary = list[0].thread_id.clone();
                        let project_root = list[0].project_root.clone();
                        let title = list[0].title.clone();
                        let view = SessionView {
                            session_id,
                            primary_thread_id: primary,
                            thread_ids: list.into_iter().map(|t| t.thread_id).collect(),
                            project_root,
                            title,
                        };
                        HostFrame::ok(req_id, view)
                    }
                    Ok(_) => HostFrame::err(req_id, format!("session {session_id} not found")),
                    Err(e) => HostFrame::err(req_id, e.to_string()),
                }
            }
            HostRequest::SubscribeFacts { .. } => HostFrame::err(
                req_id,
                "SubscribeFacts requires a streaming transport (UDS or WS)",
            ),
        }
    }

    async fn maybe_commit_mcp_context_delta(
        &self,
        thread: &ThreadProjection,
        user_input: &str,
    ) -> Result<(), String> {
        let Some(bridge) = self.runtime.mcp_bridge() else {
            return Ok(());
        };
        let store = self.runtime.engine().store();
        let active_epoch = store
            .get_active_epoch(&thread.thread_id)
            .await
            .map_err(|e| e.to_string())?;
        let start_seq = active_epoch
            .as_ref()
            .map(|e| e.start_seq.saturating_sub(1))
            .unwrap_or(0);
        let facts = store
            .read_thread_facts(&thread.thread_id, start_seq, 4_096)
            .await
            .map_err(|e| e.to_string())?;

        let mut last_rev = 0_u64;
        let mut last_hash: Option<String> = None;
        for stored in facts.iter().rev() {
            if stored.fact_type != "extension.fact" {
                continue;
            }
            if stored
                .payload_json
                .get("namespace")
                .and_then(|v| v.as_str())
                == Some(CONTEXT_DELTA_NAMESPACE)
                && stored.payload_json.get("ext_type").and_then(|v| v.as_str())
                    == Some(MCP_CONTEXT_DELTA_EXT_TYPE)
                && let Some(data) = stored.payload_json.get("data")
            {
                last_rev = data.get("revision").and_then(|v| v.as_u64()).unwrap_or(0);
                last_hash = data
                    .get("content_hash")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned);
                break;
            }
        }

        let Some(delta_data) =
            bridge.next_context_delta(last_rev, last_hash.as_deref(), user_input)
        else {
            return Ok(());
        };

        let latest_thread = store
            .get_thread(&thread.thread_id)
            .await
            .map_err(|e| e.to_string())?
            .unwrap_or_else(|| thread.clone());
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);

        self.runtime
            .engine()
            .commit_fact(AppendFactCommand {
                thread_id: thread.thread_id.clone(),
                expected_thread_seq: latest_thread.head_thread_seq,
                fact_id: FactId::from(format!("fact_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id: CorrelationId::from(format!("corr_{}", Uuid::now_v7())),
                idempotency_key: None,
                created_at_ms: now_ms,
                payload: Fact::ExtensionFact {
                    namespace: CONTEXT_DELTA_NAMESPACE.into(),
                    ext_type: MCP_CONTEXT_DELTA_EXT_TYPE.into(),
                    critical: false,
                    cas_refs: vec![],
                    data: delta_data,
                },
            })
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// 本地 UDS 守护进程监听器。
#[cfg(unix)]
pub struct UdsServer {
    socket_path: PathBuf,
    cancel: CancellationToken,
}

#[cfg(unix)]
impl UdsServer {
    /// 绑定本地 UDS（强制设置 `0600` 权限）并在后台启动多客户端处理循环。
    pub async fn bind(
        socket_path: impl Into<PathBuf>,
        dispatcher: HostDispatcher,
    ) -> Result<Self, HostError> {
        let socket_path = socket_path.into();
        if let Some(parent) = socket_path.parent() {
            fs::create_dir_all(parent).map_err(|e| HostError::Transport(e.to_string()))?;
        }
        if socket_path.exists() {
            let _ = fs::remove_file(&socket_path);
        }

        let listener =
            UnixListener::bind(&socket_path).map_err(|e| HostError::Transport(e.to_string()))?;

        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))
            .map_err(|e| HostError::Transport(e.to_string()))?;

        let cancel = CancellationToken::new();
        let loop_cancel = cancel.clone();
        let my_uid = unsafe { libc::geteuid() };

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = loop_cancel.cancelled() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        // ~keep 仅放行同 UID 本机进程连接，杜绝同机其他用户窃听或操控 Host。
                        if let Ok(cred) = stream.peer_cred() && cred.uid() != my_uid {
                            continue;
                        }
                        let disp = dispatcher.clone();
                        let conn_cancel = loop_cancel.child_token();
                        tokio::spawn(handle_uds_connection(stream, disp, conn_cancel));
                    }
                }
            }
        });

        Ok(Self {
            socket_path,
            cancel,
        })
    }

    /// 返回监听的 UDS 路径。
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// 停止监听并清理 socket 文件。
    pub fn shutdown(&self) {
        self.cancel.cancel();
        let _ = fs::remove_file(&self.socket_path);
    }
}

#[cfg(unix)]
impl Drop for UdsServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[cfg(unix)]
async fn handle_uds_connection(
    stream: UnixStream,
    dispatcher: HostDispatcher,
    parent_cancel: CancellationToken,
) {
    let conn_cancel = parent_cancel.child_token();
    let _cancel_guard = CancelOnDrop(conn_cancel.clone());
    let (read_half, mut write_half) = stream.into_split();
    let (out_tx, mut out_rx) = mpsc::channel::<HostFrame>(256);

    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            let Ok(mut line) = serde_json::to_string(&frame) else {
                continue;
            };
            line.push('\n');
            if write_half.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });

    let mut lines = BufReader::new(read_half).lines();
    loop {
        let next_line = tokio::select! {
            _ = conn_cancel.cancelled() => break,
            res = lines.next_line() => res,
        };
        let Ok(Some(line)) = next_line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(env) = serde_json::from_str::<HostRequestEnvelope>(&line) else {
            let _ = out_tx
                .send(HostFrame::err("parse".into(), "invalid json request"))
                .await;
            continue;
        };

        if let HostRequest::SubscribeFacts {
            from_global_seq,
            thread_id,
            include_ephemeral,
        } = env.request
        {
            let _ = out_tx
                .send(HostFrame::ok(
                    env.request_id,
                    serde_json::json!({ "subscribed": true }),
                ))
                .await;
            spawn_client_stream_forwarder(
                dispatcher.runtime(),
                from_global_seq,
                thread_id,
                include_ephemeral,
                out_tx.clone(),
                conn_cancel.clone(),
            );
        } else {
            let resp = dispatcher.handle_rpc(env).await;
            if out_tx.send(resp).await.is_err() {
                break;
            }
        }
    }

    conn_cancel.cancel();
    drop(out_tx);
    let _ = writer.await;
}

#[derive(Clone)]
struct HttpState {
    dispatcher: HostDispatcher,
    auth_token: String,
    port: u16,
    web_dir: Option<PathBuf>,
    cancel: CancellationToken,
}

#[derive(Deserialize)]
struct WsQuery {
    token: Option<String>,
}

/// 回环 HTTP + WebSocket 守护进程服务（供 `xylitol web` / 浏览器端同源接入）。
pub struct LoopbackHttpServer {
    addr: SocketAddr,
    auth_token: String,
    cancel: CancellationToken,
}

impl LoopbackHttpServer {
    /// 绑定 `127.0.0.1:<port>`（传 `0` 分配临时端口），校验 Bearer Token。
    pub async fn bind(
        port: u16,
        auth_token: impl Into<String>,
        dispatcher: HostDispatcher,
    ) -> Result<Self, HostError> {
        Self::bind_with_web_dir(port, auth_token, dispatcher, None).await
    }

    /// 绑定 `127.0.0.1:<port>` 并可选在同源挂载 `app/` 的 Web 静态产物目录。
    pub async fn bind_with_web_dir(
        port: u16,
        auth_token: impl Into<String>,
        dispatcher: HostDispatcher,
        web_dir: Option<PathBuf>,
    ) -> Result<Self, HostError> {
        let auth_token = auth_token.into();
        let cancel = CancellationToken::new();

        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|e| HostError::Transport(e.to_string()))?;
        let addr = listener
            .local_addr()
            .map_err(|e| HostError::Transport(e.to_string()))?;

        let state = HttpState {
            dispatcher,
            auth_token: auth_token.clone(),
            port: addr.port(),
            web_dir: web_dir.map(|d| fs::canonicalize(&d).unwrap_or(d)),
            cancel: cancel.clone(),
        };

        let app = Router::new()
            .route("/health", get(http_health))
            .route("/api/bootstrap", get(http_bootstrap))
            .route("/rpc", post(http_rpc))
            .route("/ws", get(http_ws))
            .route("/", get(http_web_index))
            .route("/{*path}", get(http_web_asset))
            .with_state(state);

        let shutdown_signal = cancel.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    shutdown_signal.cancelled().await;
                })
                .await;
        });

        Ok(Self {
            addr,
            auth_token,
            cancel,
        })
    }

    /// 返回实际监听地址。
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// 返回鉴权 Token。
    pub fn auth_token(&self) -> &str {
        &self.auth_token
    }

    /// 优雅停止 HTTP/WS 服务。
    pub fn shutdown(&self) {
        self.cancel.cancel();
    }
}

impl Drop for LoopbackHttpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn check_bearer(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .is_some_and(|tok| tok == expected)
}

async fn http_health() -> impl IntoResponse {
    (StatusCode::OK, Json(serde_json::json!({ "status": "ok" })))
}

fn is_loopback_origin_or_host(value: &str, port: u16) -> bool {
    let normalized = value.trim_end_matches('/');
    normalized == format!("127.0.0.1:{port}")
        || normalized == format!("localhost:{port}")
        || normalized == format!("http://127.0.0.1:{port}")
        || normalized == format!("http://localhost:{port}")
}

/// 同源回环引导端点：校验回环 `Host`/`Origin` 与 `Sec-Fetch-Site`，向同源 Web 客户端下发本次会话 WS/RPC 连接参数。
async fn http_bootstrap(State(state): State<HttpState>, headers: HeaderMap) -> impl IntoResponse {
    let host_ok = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|h| is_loopback_origin_or_host(h, state.port));
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|o| is_loopback_origin_or_host(o, state.port));
    let fetch_site_ok = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .is_none_or(|site| site.eq_ignore_ascii_case("same-origin"));
    if !host_ok || !origin_ok || !fetch_site_ok {
        return (
            StatusCode::FORBIDDEN,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "forbidden origin" })),
        );
    }
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({
            "ws_url": format!("ws://127.0.0.1:{}/ws", state.port),
            "rpc_url": format!("http://127.0.0.1:{}/rpc", state.port),
            "token": state.auth_token,
        })),
    )
}

async fn http_web_index(State(state): State<HttpState>, headers: HeaderMap) -> Response<Body> {
    serve_web_file(&state, &headers, "index.html")
}

async fn http_web_asset(
    State(state): State<HttpState>,
    headers: HeaderMap,
    AxumPath(rel): AxumPath<String>,
) -> Response<Body> {
    serve_web_file(&state, &headers, &rel)
}

fn serve_web_file(state: &HttpState, headers: &HeaderMap, rel: &str) -> Response<Body> {
    let Some(root) = &state.web_dir else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::from("web static directory not configured"))
            .unwrap();
    };
    let clean_rel = rel.trim_start_matches('/');
    let rel_path = Path::new(if clean_rel.is_empty() {
        "index.html"
    } else {
        clean_rel
    });
    if rel_path.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .body(Body::from("invalid asset path"))
            .unwrap();
    }

    let base_file = root.join(rel_path);
    let is_index = rel_path == Path::new("index.html");
    let accept_encoding = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    let (disk_path, encoding) = if !is_index {
        let br_path = PathBuf::from(format!("{}.br", base_file.display()));
        let gz_path = PathBuf::from(format!("{}.gz", base_file.display()));
        if accept_encoding.contains("br") && br_path.is_file() {
            (br_path, Some("br"))
        } else if accept_encoding.contains("gzip") && gz_path.is_file() {
            (gz_path, Some("gzip"))
        } else {
            (base_file.clone(), None)
        }
    } else {
        (base_file.clone(), None)
    };

    let Ok(bytes) = fs::read(&disk_path) else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::from("not found"))
            .unwrap();
    };

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, guess_mime(&base_file));

    if is_index {
        let csp = format!(
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self' ws://127.0.0.1:{}; img-src 'self' blob: data:; frame-src 'none'",
            state.port
        );
        builder = builder
            .header(header::CACHE_CONTROL, "no-cache")
            .header("content-security-policy", csp);
    } else {
        builder = builder.header(header::CACHE_CONTROL, "public, max-age=31536000, immutable");
    }

    if let Some(enc) = encoding {
        builder = builder
            .header(header::CONTENT_ENCODING, HeaderValue::from_static(enc))
            .header(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    }

    builder.body(Body::from(bytes)).unwrap()
}

fn guess_mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") | Some("webmanifest") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("bin") => "application/octet-stream",
        _ => "application/octet-stream",
    }
}

async fn http_rpc(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Json(env): Json<HostRequestEnvelope>,
) -> impl IntoResponse {
    if !check_bearer(&headers, &state.auth_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(HostFrame::err(env.request_id, "unauthorized")),
        );
    }
    let frame = state.dispatcher.handle_rpc(env).await;
    (StatusCode::OK, Json(frame))
}

async fn http_ws(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|o| is_loopback_origin_or_host(o, state.port));
    if !origin_ok {
        return StatusCode::FORBIDDEN.into_response();
    }
    let authed = check_bearer(&headers, &state.auth_token)
        || query.token.as_deref() == Some(state.auth_token.as_str());
    if !authed {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ws.on_upgrade(move |socket| handle_ws_socket(socket, state))
        .into_response()
}

async fn handle_ws_socket(socket: WebSocket, state: HttpState) {
    let conn_cancel = state.cancel.child_token();
    let _cancel_guard = CancelOnDrop(conn_cancel.clone());
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<HostFrame>(256);

    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            let Ok(text) = serde_json::to_string(&frame) else {
                continue;
            };
            if ws_tx.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    loop {
        let next_msg = tokio::select! {
            _ = conn_cancel.cancelled() => break,
            msg = ws_rx.next() => msg,
        };
        let Some(Ok(msg)) = next_msg else { break };
        let Message::Text(text) = msg else { continue };
        let Ok(env) = serde_json::from_str::<HostRequestEnvelope>(&text) else {
            let _ = out_tx
                .send(HostFrame::err("parse".into(), "invalid json request"))
                .await;
            continue;
        };
        if let HostRequest::SubscribeFacts {
            from_global_seq,
            thread_id,
            include_ephemeral,
        } = env.request
        {
            let _ = out_tx
                .send(HostFrame::ok(
                    env.request_id,
                    serde_json::json!({ "subscribed": true }),
                ))
                .await;
            spawn_client_stream_forwarder(
                state.dispatcher.runtime(),
                from_global_seq,
                thread_id,
                include_ephemeral,
                out_tx.clone(),
                conn_cancel.clone(),
            );
        } else {
            let resp = state.dispatcher.handle_rpc(env).await;
            if out_tx.send(resp).await.is_err() {
                break;
            }
        }
    }

    conn_cancel.cancel();
    drop(out_tx);
    let _ = writer.await;
}

fn spawn_client_stream_forwarder(
    runtime: &Arc<HostRuntime>,
    from_global_seq: u64,
    thread_filter: Option<ThreadId>,
    include_ephemeral: bool,
    out_tx: mpsc::Sender<HostFrame>,
    cancel: CancellationToken,
) {
    let mut fact_rx = runtime.engine().subscribe_catchup_with_cancel(
        from_global_seq,
        thread_filter.clone(),
        256,
        cancel.clone(),
    );
    let fact_out = out_tx.clone();
    let fact_cancel = cancel.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = fact_cancel.cancelled() => break,
                maybe = fact_rx.recv() => {
                    let Some(env) = maybe else { break };
                    if fact_out.send(HostFrame::Fact { envelope: Box::new(env) }).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    if include_ephemeral {
        let mut delta_rx = runtime.engine().event_bus().subscribe_deltas();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    res = delta_rx.recv() => {
                        match res {
                            Ok(delta) => {
                                if thread_filter
                                    .as_ref()
                                    .is_some_and(|target| target != delta.thread_id())
                                {
                                    continue;
                                }
                                // ~keep 瞬态增量严禁阻塞事实流，通道满时直接丢弃。
                                let _ = out_tx.try_send(HostFrame::Delta { delta: Box::new(delta) });
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
        });
    }
}
