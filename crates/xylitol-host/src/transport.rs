//! CS 传输层：本地 UDS（`0600` + 同 UID 校验）与回环 HTTP/WebSocket，以及多客户端事件广播。

use crate::assembly::{HostError, HostRuntime};
use crate::protocol::{
    AttachThreadResponse, HostFrame, HostRequest, HostRequestEnvelope, Principal, PrincipalRole,
    PrincipalScope,
};
use crate::sensors::SensorContext;
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, Response, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_core::{CreateThreadRequest, SubmitInputRequest};
use xylitol_sdk::*;

fn role_label(role: PrincipalRole) -> &'static str {
    match role {
        PrincipalRole::Viewer => "viewer",
        PrincipalRole::Participant => "participant",
        PrincipalRole::Editor => "editor",
        PrincipalRole::Admin => "admin",
    }
}

fn can_submit(role: PrincipalRole) -> bool {
    matches!(
        role,
        PrincipalRole::Participant | PrincipalRole::Editor | PrincipalRole::Admin
    )
}

fn can_edit(role: PrincipalRole) -> bool {
    matches!(role, PrincipalRole::Editor | PrincipalRole::Admin)
}

fn scope_permits_thread(principal: &Principal, thread: &ThreadProjection) -> bool {
    match &principal.scope {
        PrincipalScope::All => true,
        PrincipalScope::Session { session_id } => thread.session_id.as_ref() == Some(session_id),
        PrincipalScope::Thread { thread_id } => &thread.thread_id == thread_id,
    }
}

/// 单个 `[[Thread]]` 在线订阅者的可见快照。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PresenceEntry {
    pub client_id: String,
    pub client_kind: String,
    pub actor_id: String,
    pub role: PrincipalRole,
}

/// 跨连接共享的在线订阅注册表（仅内存）。
#[derive(Default)]
pub struct PresenceRegistry {
    by_thread: RwLock<HashMap<ThreadId, Vec<PresenceEntry>>>,
}

impl PresenceRegistry {
    /// 构造空的在线注册表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回指定 `[[Thread]]` 当前在线订阅快照。
    pub fn snapshot(&self, thread_id: &ThreadId) -> Vec<PresenceEntry> {
        self.by_thread
            .read()
            .unwrap()
            .get(thread_id)
            .cloned()
            .unwrap_or_default()
    }

    fn register(&self, thread_id: &ThreadId, entry: PresenceEntry) {
        let mut guard = self.by_thread.write().unwrap();
        let rows = guard.entry(thread_id.clone()).or_default();
        rows.retain(|existing| existing.client_id != entry.client_id);
        rows.push(entry);
    }

    fn remove(&self, thread_id: &ThreadId, client_id: &str) {
        let mut guard = self.by_thread.write().unwrap();
        if let Some(rows) = guard.get_mut(thread_id) {
            rows.retain(|entry| entry.client_id != client_id);
            if rows.is_empty() {
                guard.remove(thread_id);
            }
        }
    }
}

/// RAII 在线订阅守卫：注册即广播 `Attached`，drop 时注销并广播 `Detached`。
pub struct PresenceGuard {
    runtime: Arc<HostRuntime>,
    thread_id: ThreadId,
    entry: PresenceEntry,
}

impl PresenceGuard {
    /// 为一次 `SubscribeFacts` 注册在线者并立即发布 `Attached` 增量。
    pub fn attach(
        runtime: &Arc<HostRuntime>,
        thread_id: ThreadId,
        actor_id: &str,
        role: PrincipalRole,
        transport_kind: &str,
    ) -> Self {
        let short_conn: String = Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(8)
            .collect();
        let entry = PresenceEntry {
            client_id: format!("{actor_id}@{short_conn}"),
            client_kind: format!("{transport_kind}:{}", role_label(role)),
            actor_id: actor_id.to_owned(),
            role,
        };
        runtime.presence().register(&thread_id, entry.clone());
        runtime
            .engine()
            .event_bus()
            .publish_delta(EphemeralDelta::ClientPresence {
                thread_id: thread_id.clone(),
                client_id: entry.client_id.clone(),
                client_kind: entry.client_kind.clone(),
                status: PresenceStatus::Attached,
            });
        Self {
            runtime: Arc::clone(runtime),
            thread_id,
            entry,
        }
    }
}

impl Drop for PresenceGuard {
    fn drop(&mut self) {
        self.runtime
            .presence()
            .remove(&self.thread_id, &self.entry.client_id);
        self.runtime
            .engine()
            .event_bus()
            .publish_delta(EphemeralDelta::ClientPresence {
                thread_id: self.thread_id.clone(),
                client_id: self.entry.client_id.clone(),
                client_kind: self.entry.client_kind.clone(),
                status: PresenceStatus::Detached,
            });
    }
}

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
            HostRequest::Authenticate { token } => {
                match self.runtime.invites().authenticate(&token) {
                    Some(principal) => {
                        HostFrame::ok(req_id, serde_json::json!({ "principal": principal }))
                    }
                    None => HostFrame::err(req_id, "unauthorized: invalid or expired invite token"),
                }
            }
            HostRequest::CreateInvite {
                label,
                role,
                scope,
                ttl_secs,
            } => {
                if !matches!(principal.role, PrincipalRole::Admin) {
                    return HostFrame::err(
                        req_id,
                        "forbidden: admin principal required to create invites",
                    );
                }
                match self
                    .runtime
                    .invites()
                    .create_invite(label, role, scope, ttl_secs)
                {
                    Ok(created) => HostFrame::ok(req_id, created),
                    Err(err) => HostFrame::err(req_id, err),
                }
            }
            HostRequest::ListInvites => {
                if !matches!(principal.role, PrincipalRole::Admin) {
                    return HostFrame::err(
                        req_id,
                        "forbidden: admin principal required to list invites",
                    );
                }
                HostFrame::ok(req_id, self.runtime.invites().list_invites())
            }
            HostRequest::RevokeInvite { invite_id } => {
                if !matches!(principal.role, PrincipalRole::Admin) {
                    return HostFrame::err(
                        req_id,
                        "forbidden: admin principal required to revoke invites",
                    );
                }
                match self.runtime.invites().revoke_invite(&invite_id) {
                    Ok(summary) => HostFrame::ok(req_id, summary),
                    Err(err) => HostFrame::err(req_id, err),
                }
            }
            HostRequest::OpenOrAttachThread {
                project_root,
                worktree_path,
                session_id,
                title,
                initial_goal,
            } => {
                let project_root_is_dot = project_root == Path::new(".");
                let canonical = fs::canonicalize(&project_root).unwrap_or(project_root);
                let store = self.runtime.engine().store();
                let resolved: Option<ThreadProjection> =
                    match (&principal.scope, worktree_path.is_none()) {
                        (PrincipalScope::Thread { thread_id: scoped }, true) => {
                            let thread = match store.get_thread(scoped).await {
                                Ok(Some(thread)) => thread,
                                Ok(None) => {
                                    return HostFrame::err(
                                        req_id,
                                        "forbidden: thread out of principal scope",
                                    );
                                }
                                Err(e) => return HostFrame::err(req_id, e.to_string()),
                            };
                            if session_id.as_ref().is_some_and(|requested| {
                                thread.session_id.as_ref() != Some(requested)
                            }) {
                                return HostFrame::err(
                                    req_id,
                                    "forbidden: session out of principal scope",
                                );
                            }
                            if !project_root_is_dot {
                                let thread_root = fs::canonicalize(&thread.project_root)
                                    .unwrap_or_else(|_| thread.project_root.clone());
                                if canonical != thread_root {
                                    return HostFrame::err(
                                        req_id,
                                        "forbidden: thread out of principal scope",
                                    );
                                }
                            }
                            Some(thread)
                        }
                        (PrincipalScope::Session { session_id: scoped }, true) => {
                            if session_id
                                .as_ref()
                                .is_some_and(|requested| requested != scoped)
                            {
                                return HostFrame::err(
                                    req_id,
                                    "forbidden: session out of principal scope",
                                );
                            }
                            let filter = ThreadFilter {
                                project_root: if project_root_is_dot {
                                    None
                                } else {
                                    Some(canonical.clone())
                                },
                                session_id: Some(scoped.clone()),
                                include_archived: false,
                                limit: 1,
                            };
                            match store.list_threads(filter).await {
                                Ok(mut list) => list.drain(..).next(),
                                Err(e) => return HostFrame::err(req_id, e.to_string()),
                            }
                        }
                        _ => {
                            if worktree_path.is_none() {
                                let filter = ThreadFilter {
                                    project_root: Some(canonical.clone()),
                                    session_id: session_id.clone(),
                                    include_archived: false,
                                    limit: 1,
                                };
                                match store.list_threads(filter).await {
                                    Ok(mut list) => list.drain(..).next(),
                                    Err(e) => return HostFrame::err(req_id, e.to_string()),
                                }
                            } else {
                                None
                            }
                        }
                    };
                let thread = match resolved {
                    Some(thread) => thread,
                    None => {
                        if !matches!(principal.role, PrincipalRole::Admin) {
                            return HostFrame::err(
                                req_id,
                                "forbidden: admin principal required to create a thread",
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
                if !can_submit(principal.role) {
                    return HostFrame::err(req_id, "forbidden: principal role cannot submit input");
                }
                // ~keep 同仓串行写保护：新轮次将写许可作为 TurnLease 移交至后台轮次全程持有；Running 态 steer 跳过加锁防止自死锁。
                let thread = match self.authorize_thread(principal, &thread_id).await {
                    Ok(t) => t,
                    Err(err) => return HostFrame::err(req_id, err),
                };
                let source = if matches!(principal.role, PrincipalRole::Admin) {
                    source
                } else {
                    format!("principal:{}", principal.actor_id)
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

                // ~keep Turn 边界统一准备：先同步插件挂载与 Ephemeral TTL，再统一采样全部环境传感器。
                if !is_running && let Err(e) = self.prepare_turn(&thread, &content).await {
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
                if !can_edit(principal.role) {
                    return HostFrame::err(req_id, "forbidden: principal role cannot cancel turns");
                }
                if let Err(err) = self.authorize_thread(principal, &thread_id).await {
                    return HostFrame::err(req_id, err);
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
                if !can_edit(principal.role) {
                    return HostFrame::err(
                        req_id,
                        "forbidden: principal role cannot rewind project",
                    );
                }
                let thread = match self.authorize_thread(principal, &thread_id).await {
                    Ok(t) => t,
                    Err(err) => return HostFrame::err(req_id, err),
                };
                let effective_dir = thread.effective_local_dir().to_path_buf();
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
                if !can_edit(principal.role) {
                    return HostFrame::err(
                        req_id,
                        "forbidden: principal role cannot resolve decisions",
                    );
                }
                match self
                    .runtime
                    .engine()
                    .store()
                    .get_pending_decision(&decision_token)
                    .await
                {
                    Ok(Some(pending)) => {
                        if let Err(err) = self.authorize_thread(principal, &pending.thread_id).await
                        {
                            return HostFrame::err(req_id, err);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => return HostFrame::err(req_id, e.to_string()),
                }
                let actor = if matches!(principal.role, PrincipalRole::Admin) {
                    actor.or_else(|| Some(principal.actor_id.clone()))
                } else {
                    Some(principal.actor_id.clone())
                };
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
                    Ok(mut list) if !list.is_empty() => {
                        match &principal.scope {
                            PrincipalScope::All => {}
                            PrincipalScope::Session {
                                session_id: allowed,
                            } => {
                                if &session_id != allowed {
                                    return HostFrame::err(
                                        req_id,
                                        "forbidden: session out of principal scope",
                                    );
                                }
                                list.retain(|t| t.session_id.as_ref() == Some(allowed));
                            }
                            PrincipalScope::Thread { thread_id: allowed } => {
                                let Some(thread) =
                                    list.into_iter().find(|t| &t.thread_id == allowed)
                                else {
                                    return HostFrame::err(
                                        req_id,
                                        "forbidden: thread out of principal scope",
                                    );
                                };
                                if thread.session_id.as_ref() != Some(&session_id) {
                                    return HostFrame::err(
                                        req_id,
                                        "forbidden: thread out of principal scope",
                                    );
                                }
                                list = vec![thread];
                            }
                        }
                        if list.is_empty() {
                            return HostFrame::err(
                                req_id,
                                format!("session {session_id} not found"),
                            );
                        }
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
            HostRequest::SurfacePatch {
                thread_id,
                surface_id,
                expected_revision,
                patch,
            } => {
                if !can_submit(principal.role) {
                    return HostFrame::err(
                        req_id,
                        "forbidden: principal role cannot patch surfaces",
                    );
                }
                if let Err(err) = self.authorize_thread(principal, &thread_id).await {
                    return HostFrame::err(req_id, err);
                }
                let updated_by = format!("principal:{}", principal.actor_id);
                match crate::surface::apply_surface_patch(
                    self.runtime.engine(),
                    &thread_id,
                    &surface_id,
                    expected_revision,
                    patch,
                    &updated_by,
                )
                .await
                {
                    Ok(payload) => HostFrame::ok(req_id, payload),
                    Err(err) => HostFrame::err(req_id, err),
                }
            }
            HostRequest::SubscribeFacts { thread_id, .. } => {
                if let Err(err) = self
                    .check_subscribe_scope(principal, thread_id.as_ref())
                    .await
                {
                    return HostFrame::err(req_id, err);
                }
                HostFrame::err(
                    req_id,
                    "SubscribeFacts requires a streaming transport (UDS or WS)",
                )
            }
        }
    }

    /// 校验 `SubscribeFacts` 是否落在当前主体的作用域内；越界或通配订阅一律 `forbidden:`。
    pub async fn check_subscribe_scope(
        &self,
        principal: &Principal,
        thread_id: Option<&ThreadId>,
    ) -> Result<(), String> {
        match &principal.scope {
            PrincipalScope::All => Ok(()),
            PrincipalScope::Thread { thread_id: allowed } => match thread_id {
                Some(requested) if requested == allowed => Ok(()),
                _ => Err("forbidden: subscription out of principal scope".into()),
            },
            PrincipalScope::Session { session_id } => {
                let Some(requested) = thread_id else {
                    return Err(
                        "forbidden: wildcard subscription not allowed for scoped principal".into(),
                    );
                };
                let thread = self
                    .runtime
                    .engine()
                    .store()
                    .get_thread(requested)
                    .await
                    .map_err(|e| e.to_string())?;
                match thread {
                    Some(thread) if thread.session_id.as_ref() == Some(session_id) => Ok(()),
                    _ => Err("forbidden: thread out of principal scope".into()),
                }
            }
        }
    }

    async fn authorize_thread(
        &self,
        principal: &Principal,
        thread_id: &ThreadId,
    ) -> Result<ThreadProjection, String> {
        let thread = self
            .runtime
            .engine()
            .store()
            .get_thread(thread_id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("thread {thread_id} not found"))?;
        if !scope_permits_thread(principal, &thread) {
            return Err("forbidden: thread out of principal scope".into());
        }
        Ok(thread)
    }

    async fn prepare_turn(
        &self,
        thread: &ThreadProjection,
        user_input: &str,
    ) -> Result<(), String> {
        let engine = self.runtime.engine();
        let effective_config = engine.effective_config(&thread.thread_id);
        self.runtime
            .plugin_mount()
            .sync_turn_boundary(thread, &effective_config, engine)
            .await
            .map_err(|e| e.to_string())?;

        let store = engine.store();
        let active_epoch = store
            .get_active_epoch(&thread.thread_id)
            .await
            .map_err(|e| e.to_string())?;
        let start_seq = active_epoch
            .as_ref()
            .map(|e| e.start_seq.saturating_sub(1))
            .unwrap_or(0);
        let stored_facts = store
            .read_thread_facts(&thread.thread_id, start_seq, 4_096)
            .await
            .map_err(|e| e.to_string())?;
        let epoch_facts: Vec<FactEnvelope> = stored_facts
            .into_iter()
            .filter_map(stored_fact_to_envelope)
            .collect();
        let project_root = thread.effective_local_dir().to_path_buf();
        let sensor_ctx = SensorContext {
            thread,
            active_epoch: active_epoch.as_ref(),
            effective_project_root: &project_root,
            epoch_facts: &epoch_facts,
            user_input,
            cas: engine.cas(),
            clock: self.runtime.clock(),
            config: &effective_config,
        };
        self.runtime
            .sensors()
            .sample_turn_prepare(&sensor_ctx, engine)
            .await
            .map_err(|err| err.to_string())?;
        Ok(())
    }
}

fn stored_fact_to_envelope(stored: StoredFact) -> Option<FactEnvelope> {
    let payload = serde_json::from_value::<Fact>(stored.payload_json).ok()?;
    Some(FactEnvelope {
        global_seq: stored.global_seq,
        thread_id: stored.thread_id,
        thread_seq: stored.thread_seq,
        fact_id: stored.fact_id,
        fact_type: stored.fact_type,
        schema_version: stored.schema_version,
        causation_id: stored.causation_id,
        correlation_id: stored.correlation_id,
        idempotency_key: stored.idempotency_key,
        created_at_ms: stored.created_at_ms,
        payload,
    })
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
    let principal = Principal::local_admin();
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
            subscribe_client(
                &dispatcher,
                &principal,
                env.request_id,
                from_global_seq,
                thread_id,
                include_ephemeral,
                "uds",
                out_tx.clone(),
                conn_cancel.clone(),
            )
            .await;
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

#[derive(Deserialize)]
struct FrameQuery {
    ticket: Option<String>,
}

const WEB_INDEX_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; img-src 'self' blob: data:; frame-src 'self'";
const THING_FRAME_CSP: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'";
const OVERLAY_SNIPPET: &str = "<div id=\"xylitol-thing-overlay\" hidden></div><script src=\"/overlay/thing-overlay.js\"></script>";
const OVERLAY_SCRIPT: &str = include_str!("overlay.js");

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
        Self::bind_with_addr(
            SocketAddr::from(([127, 0, 0, 1], port)),
            auth_token,
            dispatcher,
            web_dir,
        )
        .await
    }

    /// 绑定显式监听地址（供 `--bind` 指定非回环网卡或测试注入）。
    pub async fn bind_with_addr(
        addr: SocketAddr,
        auth_token: impl Into<String>,
        dispatcher: HostDispatcher,
        web_dir: Option<PathBuf>,
    ) -> Result<Self, HostError> {
        let auth_token = auth_token.into();
        let cancel = CancellationToken::new();

        let listener = TcpListener::bind(addr)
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
            .route("/api/auth/exchange", post(http_auth_exchange))
            .route(
                "/api/surfaces/{thread_id}/{surface_id}/frame-ticket",
                post(http_surface_frame_ticket),
            )
            .route(
                "/api/surfaces/{thread_id}/{surface_id}/frame",
                get(http_surface_frame),
            )
            .route("/overlay/thing-overlay.js", get(http_overlay_js))
            .route("/rpc", post(http_rpc))
            .route("/ws", get(http_ws))
            .route("/", get(http_web_index))
            .route("/{*path}", get(http_web_asset))
            .with_state(state);

        let shutdown_signal = cancel.clone();
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move {
            let _ = axum::serve(listener, service)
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

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

fn authenticate_token(state: &HttpState, token: &str) -> Option<Principal> {
    if token == state.auth_token {
        return Some(Principal::local_admin());
    }
    state.dispatcher.runtime().invites().authenticate(token)
}

async fn http_health() -> impl IntoResponse {
    (StatusCode::OK, Json(serde_json::json!({ "status": "ok" })))
}

fn is_loopback_host(value: &str, port: u16) -> bool {
    let trimmed = value.trim();
    trimmed == format!("127.0.0.1:{port}") || trimmed == format!("localhost:{port}")
}

fn is_loopback_origin(value: &str, port: u16) -> bool {
    let normalized = value.trim().trim_end_matches('/');
    normalized == format!("http://127.0.0.1:{port}")
        || normalized == format!("http://localhost:{port}")
}

fn has_proxy_headers(headers: &HeaderMap) -> bool {
    [
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-real-ip",
        "cf-connecting-ip",
    ]
    .iter()
    .any(|name| headers.contains_key(*name))
}

/// 同源回环引导端点：仅当回环直连、回环 `Host`/`Origin` 且零转发头时下发本机会话参数，封死反代提权。
async fn http_bootstrap(
    State(state): State<HttpState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let peer_ok = peer.ip().is_loopback();
    let host_ok = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|h| is_loopback_host(h, state.port));
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|o| is_loopback_origin(o, state.port));
    let fetch_site_ok = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .is_none_or(|site| site.eq_ignore_ascii_case("same-origin"));
    if !peer_ok || !host_ok || !origin_ok || !fetch_site_ok || has_proxy_headers(&headers) {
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
            "principal": Principal::local_admin(),
            "scope": PrincipalScope::All,
        })),
    )
}

/// 邀请/管理令牌换取连接参数：令牌放 `Authorization` 头，绝不出现在 URL 或 HTML 中。
async fn http_auth_exchange(State(state): State<HttpState>, headers: HeaderMap) -> Response<Body> {
    let Some(token) = bearer_token(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "unauthorized: missing bearer token" })),
        )
            .into_response();
    };
    let Some(principal) = authenticate_token(&state, token) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "unauthorized: invalid or expired token" })),
        )
            .into_response();
    };
    let scope = principal.scope.clone();
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({
            "principal": principal,
            "scope": scope,
            "ws_path": "/ws",
            "rpc_path": "/rpc",
        })),
    )
        .into_response()
}

fn percent_encode_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// 签发 30 秒单次 HTML 帧票证；Bearer 与 `PrincipalScope` 双重校验，票证不可用于 `/rpc` 或 `/ws`。
async fn http_surface_frame_ticket(
    State(state): State<HttpState>,
    AxumPath((thread_id, surface_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response<Body> {
    let Some(token) = bearer_token(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "unauthorized: missing bearer token" })),
        )
            .into_response();
    };
    let Some(principal) = authenticate_token(&state, token) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "unauthorized: invalid or expired token" })),
        )
            .into_response();
    };
    let tid = ThreadId::from(thread_id.clone());
    if let PrincipalScope::Thread { thread_id: allowed } = &principal.scope
        && allowed != &tid
    {
        return (
            StatusCode::FORBIDDEN,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "forbidden: thread out of principal scope" })),
        )
            .into_response();
    }
    let thread = match state
        .dispatcher
        .runtime()
        .engine()
        .store()
        .get_thread(&tid)
        .await
    {
        Ok(Some(thread)) => thread,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                [(header::CACHE_CONTROL, "no-store")],
                Json(serde_json::json!({ "error": "not found" })),
            )
                .into_response();
        }
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CACHE_CONTROL, "no-store")],
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };
    if !scope_permits_thread(&principal, &thread) {
        return (
            StatusCode::FORBIDDEN,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "forbidden: thread out of principal scope" })),
        )
            .into_response();
    }
    let ticket = state
        .dispatcher
        .runtime()
        .frame_tickets()
        .issue(&tid, &surface_id);
    let frame_url = format!(
        "/api/surfaces/{}/{}/frame?ticket={}",
        percent_encode_segment(&thread_id),
        percent_encode_segment(&surface_id),
        ticket
    );
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "frame_url": frame_url })),
    )
        .into_response()
}

/// 单次消费票证并返回带双重沙箱 CSP 的 Surface HTML；响应头不可被账本内容覆盖。
async fn http_surface_frame(
    State(state): State<HttpState>,
    AxumPath((thread_id, surface_id)): AxumPath<(String, String)>,
    Query(query): Query<FrameQuery>,
) -> Response<Body> {
    let Some(ticket) = query.ticket.as_deref().filter(|ticket| !ticket.is_empty()) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "unauthorized: missing frame ticket" })),
        )
            .into_response();
    };
    let tid = ThreadId::from(thread_id);
    let runtime = state.dispatcher.runtime();
    if !runtime
        .frame_tickets()
        .consume_once(ticket, &tid, &surface_id)
    {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "error": "unauthorized: invalid or expired frame ticket" })),
        )
            .into_response();
    }
    let payload = match crate::surface::load_latest_surface(
        runtime.engine().store(),
        &tid,
        &surface_id,
    )
    .await
    {
        Ok(Some(payload)) => payload,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                [(header::CACHE_CONTROL, "no-store")],
                Json(serde_json::json!({ "error": "not found" })),
            )
                .into_response();
        }
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CACHE_CONTROL, "no-store")],
                Json(serde_json::json!({ "error": err })),
            )
                .into_response();
        }
    };
    let html = match payload.html {
        Some(PayloadOrCas::Inline { text }) => text.into_bytes(),
        Some(PayloadOrCas::Cas(cas_ref)) => {
            match runtime.engine().cas().get_bytes(&cas_ref.blake3).await {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    return (
                        StatusCode::NOT_FOUND,
                        [(header::CACHE_CONTROL, "no-store")],
                        Json(serde_json::json!({ "error": "surface html blob not found" })),
                    )
                        .into_response();
                }
                Err(err) => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        [(header::CACHE_CONTROL, "no-store")],
                        Json(serde_json::json!({ "error": err.to_string() })),
                    )
                        .into_response();
                }
            }
        }
        None => {
            return (
                StatusCode::NOT_FOUND,
                [(header::CACHE_CONTROL, "no-store")],
                Json(serde_json::json!({ "error": "surface has no html" })),
            )
                .into_response();
        }
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header("content-security-policy", THING_FRAME_CSP)
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "no-referrer")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(html))
        .unwrap()
}

async fn http_overlay_js() -> Response<Body> {
    Response::builder()
        .status(StatusCode::OK)
        .header(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-content-type-options", "nosniff")
        .body(Body::from(OVERLAY_SCRIPT))
        .unwrap()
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

    let Ok(mut bytes) = fs::read(&disk_path) else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::from("not found"))
            .unwrap();
    };

    if is_index {
        let mut html = String::from_utf8_lossy(&bytes).into_owned();
        if let Some(pos) = html.rfind("</body>") {
            html.insert_str(pos, OVERLAY_SNIPPET);
        } else {
            html.push_str(OVERLAY_SNIPPET);
        }
        bytes = html.into_bytes();
    }

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, guess_mime(&base_file));

    if is_index {
        builder = builder
            .header(header::CACHE_CONTROL, "no-cache")
            .header("content-security-policy", WEB_INDEX_CSP);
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
) -> Response<Body> {
    let request_id = env.request_id.clone();
    let Some(token) = bearer_token(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(HostFrame::err(
                request_id,
                "unauthorized: missing bearer token",
            )),
        )
            .into_response();
    };
    let Some(principal) = authenticate_token(&state, token) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(HostFrame::err(
                request_id,
                "unauthorized: invalid or expired token",
            )),
        )
            .into_response();
    };
    let frame = state.dispatcher.handle_rpc_as(env, &principal).await;
    let status = match &frame {
        HostFrame::Response {
            ok: false,
            error: Some(err),
            ..
        } if err.starts_with("forbidden:") => StatusCode::FORBIDDEN,
        HostFrame::Response {
            ok: false,
            error: Some(err),
            ..
        } if err.starts_with("unauthorized:") => StatusCode::UNAUTHORIZED,
        _ => StatusCode::OK,
    };
    (status, Json(frame)).into_response()
}

async fn http_ws(
    State(state): State<HttpState>,
    headers: HeaderMap,
    Query(query): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|origin| origin_matches_host(origin, host));
    if !origin_ok {
        return StatusCode::FORBIDDEN.into_response();
    }
    let supplied = bearer_token(&headers).or(query.token.as_deref());
    let pre_authed = match supplied {
        Some(token) => match authenticate_token(&state, token) {
            Some(principal) => Some(principal),
            None => return StatusCode::UNAUTHORIZED.into_response(),
        },
        None => None,
    };
    ws.on_upgrade(move |socket| handle_ws_socket(socket, state, pre_authed))
        .into_response()
}

fn origin_matches_host(origin: &str, host: Option<&str>) -> bool {
    let Some(host) = host else {
        return false;
    };
    let Some(authority) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return false;
    };
    if authority.is_empty()
        || authority.contains('/')
        || authority.contains('@')
        || authority.chars().any(char::is_whitespace)
    {
        return false;
    }
    authority.eq_ignore_ascii_case(host.trim())
}

async fn authenticate_ws_first_frame(
    socket: &mut WebSocket,
    state: &HttpState,
) -> Option<Principal> {
    let msg = tokio::time::timeout(Duration::from_secs(3), socket.recv()).await;
    let Ok(Some(Ok(Message::Text(text)))) = msg else {
        return None;
    };
    let env = serde_json::from_str::<HostRequestEnvelope>(&text).ok()?;
    let HostRequestEnvelope {
        request_id,
        request,
    } = env;
    let HostRequest::Authenticate { token } = request else {
        return None;
    };
    let principal = authenticate_token(state, &token)?;
    let reply = HostFrame::ok(request_id, serde_json::json!({ "principal": &principal }));
    let text = serde_json::to_string(&reply).ok()?;
    if socket.send(Message::Text(text.into())).await.is_err() {
        return None;
    }
    Some(principal)
}

async fn handle_ws_socket(mut socket: WebSocket, state: HttpState, pre_authed: Option<Principal>) {
    let principal = match pre_authed {
        Some(principal) => principal,
        None => match authenticate_ws_first_frame(&mut socket, &state).await {
            Some(principal) => principal,
            None => {
                let _ = socket
                    .send(Message::Close(Some(CloseFrame {
                        code: 4401,
                        reason: "unauthorized".into(),
                    })))
                    .await;
                return;
            }
        },
    };
    let conn_cancel = state.cancel.child_token();
    if let Some(invite_id) = principal.invite_id.as_deref() {
        state
            .dispatcher
            .runtime()
            .invites()
            .register_connection(invite_id, conn_cancel.clone());
    }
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
        let text = match msg {
            Message::Text(text) => text,
            Message::Close(_) => break,
            _ => continue,
        };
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
            subscribe_client(
                &state.dispatcher,
                &principal,
                env.request_id,
                from_global_seq,
                thread_id,
                include_ephemeral,
                "web",
                out_tx.clone(),
                conn_cancel.clone(),
            )
            .await;
        } else {
            let resp = state.dispatcher.handle_rpc_as(env, &principal).await;
            if out_tx.send(resp).await.is_err() {
                break;
            }
        }
    }

    conn_cancel.cancel();
    drop(out_tx);
    let _ = writer.await;
}

#[allow(clippy::too_many_arguments)]
async fn subscribe_client(
    dispatcher: &HostDispatcher,
    principal: &Principal,
    request_id: String,
    from_global_seq: u64,
    thread_id: Option<ThreadId>,
    include_ephemeral: bool,
    transport_kind: &str,
    out_tx: mpsc::Sender<HostFrame>,
    cancel: CancellationToken,
) {
    if let Err(err) = dispatcher
        .check_subscribe_scope(principal, thread_id.as_ref())
        .await
    {
        let _ = out_tx.send(HostFrame::err(request_id, err)).await;
        return;
    }
    let mut active_presences = Vec::new();
    let presence_guard = if let Some(target) = thread_id.clone() {
        let guard = PresenceGuard::attach(
            dispatcher.runtime(),
            target.clone(),
            &principal.actor_id,
            principal.role,
            transport_kind,
        );
        active_presences = dispatcher.runtime().presence().snapshot(&target);
        Some(guard)
    } else {
        None
    };
    let _ = out_tx
        .send(HostFrame::ok(
            request_id,
            serde_json::json!({
                "subscribed": true,
                "active_presences": active_presences,
            }),
        ))
        .await;
    spawn_client_stream_forwarder(
        dispatcher.runtime(),
        from_global_seq,
        thread_id,
        include_ephemeral,
        out_tx,
        cancel,
        presence_guard,
    );
}

#[allow(clippy::too_many_arguments)]
fn spawn_client_stream_forwarder(
    runtime: &Arc<HostRuntime>,
    from_global_seq: u64,
    thread_filter: Option<ThreadId>,
    include_ephemeral: bool,
    out_tx: mpsc::Sender<HostFrame>,
    cancel: CancellationToken,
    presence_guard: Option<PresenceGuard>,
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
        let _presence_guard = presence_guard;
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
