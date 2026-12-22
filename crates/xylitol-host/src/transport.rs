//! CS 传输层：本地 UDS（`0600` + 同 UID 校验）与回环 HTTP/WebSocket，以及多客户端事件广播。

use crate::assembly::{HostError, HostRuntime};
use crate::protocol::{AttachThreadResponse, HostFrame, HostRequest, HostRequestEnvelope};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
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

    /// 处理单次非流式 RPC 请求。
    pub async fn handle_rpc(&self, env: HostRequestEnvelope) -> HostFrame {
        let req_id = env.request_id;
        match env.request {
            HostRequest::Health => HostFrame::ok(req_id, serde_json::json!({ "status": "ok" })),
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
                    Ok(_) => match self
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
                    },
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
                // ~keep 同仓串行写保护：新轮次将写许可作为 TurnLease 移交至后台轮次全程持有；Running 态 steer 跳过加锁防止自死锁。
                let thread = match self.runtime.engine().store().get_thread(&thread_id).await {
                    Ok(Some(t)) => t,
                    Ok(None) => {
                        return HostFrame::err(req_id, format!("thread {thread_id} not found"));
                    }
                    Err(e) => return HostFrame::err(req_id, e.to_string()),
                };
                let lease: Option<xylitol_core::TurnLease> =
                    if thread.status == ThreadStatus::Running {
                        None
                    } else {
                        let permit = self
                            .runtime
                            .write_coordinator()
                            .acquire_write_permit(thread.effective_local_dir())
                            .await;
                        Some(Box::new(permit))
                    };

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
                        actor,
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
        let auth_token = auth_token.into();
        let cancel = CancellationToken::new();
        let state = HttpState {
            dispatcher,
            auth_token: auth_token.clone(),
            cancel: cancel.clone(),
        };

        let app = Router::new()
            .route("/health", get(http_health))
            .route("/rpc", post(http_rpc))
            .route("/ws", get(http_ws))
            .with_state(state);

        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|e| HostError::Transport(e.to_string()))?;
        let addr = listener
            .local_addr()
            .map_err(|e| HostError::Transport(e.to_string()))?;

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
