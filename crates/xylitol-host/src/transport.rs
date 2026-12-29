//! CS 传输层：本地 UDS（`0600` + 同 UID 校验）与回环 HTTP/WebSocket，以及多客户端事件广播。

use crate::assembly::{HostError, HostRuntime};
use crate::handoff::{
    build_compaction_handoff, build_fork_handoff, collect_workspace_anchors_with_facts,
    estimate_facts_tokens, execute_explicit_handoff, recent_transcript,
};
use crate::protocol::{
    AttachThreadResponse, CompactEpochResponse, HostFrame, HostRequest, HostRequestEnvelope,
    LIST_PROJECT_FILES_HARD_CAP, ListModelsResponse, ListSkillsResponse, ListThreadsResponse,
    ModelCatalogView, PUT_CAS_BLOB_MAX_BYTES, PendingThreadSwitch, Principal, PrincipalRole,
    PrincipalScope, ProjectFilesResponse, PutCasBlobResponse, READ_CAS_BLOB_MAX_BYTES,
    ReadCasBlobResponse, SUBMIT_MAX_ATTACHMENTS, SkillSummary, SwitchMode, SwitchModelResponse,
    ThreadSummary,
};
use crate::sensors::SensorContext;
use crate::skills::discover_skills;
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, Response, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use walkdir::WalkDir;
use xylitol_core::{CreateThreadRequest, SubmitInputRequest};
use xylitol_providers::{
    COMPACTION_METADATA_KEY, COMPACTION_POLICY_ID, COMPACTION_POLICY_VERSION,
    CompactionPolicyConfig, CompactionTrigger, FRONTIER_MINIMAL_PROFILE_NAME,
    NEUTRAL_PROFILE_ALIAS, SUMMARY_PREVIEW_MAX_CHARS, UNIVERSAL_PROFILE_NAME, canonical_json_bytes,
    configured_context_window, configured_profile_tools, configured_reasoning_effort,
    unavailable_provider_hint,
};
use xylitol_sdk::*;

fn compaction_context_window(
    runtime: &HostRuntime,
    config: &HarnessConfigSnapshot,
    model_id: &str,
) -> u64 {
    runtime
        .catalog()
        .effective_window(model_id, configured_context_window(config))
}

fn preview_summary(summary: &str) -> String {
    let chars: Vec<char> = summary.trim().chars().collect();
    if chars.len() <= SUMMARY_PREVIEW_MAX_CHARS {
        return chars.into_iter().collect();
    }
    let head: String = chars.into_iter().take(SUMMARY_PREVIEW_MAX_CHARS).collect();
    format!("{head}...")
}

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

struct CreateThreadArgs {
    project_root: PathBuf,
    worktree_path: Option<PathBuf>,
    session_id: Option<SessionId>,
    parent_thread_id: Option<ThreadId>,
    fork_at_seq: Option<u64>,
    title: Option<String>,
    initial_goal: Option<String>,
    model_id: Option<String>,
    profile_name: Option<String>,
}

struct ModelSwitchPreview {
    target: xylitol_providers::ResolvedModelConfig,
    target_wire_names: BTreeSet<String>,
    tool_manifest_changed: bool,
    cold_cache_est_tokens: u64,
    active_epoch: Option<ContextEpochProjection>,
    active_facts: Vec<FactEnvelope>,
    active_tool_calls: BTreeSet<String>,
    old_model_id: String,
    recommended_mode: &'static str,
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
                thread_id,
                title,
                initial_goal,
            } => {
                let project_root_is_dot = project_root == Path::new(".");
                let canonical = fs::canonicalize(&project_root).unwrap_or(project_root);
                let store = self.runtime.engine().store();
                let thread = if let Some(requested_thread_id) = thread_id {
                    // ~keep Thread 作用域须在查库前短路拒绝，防存在性探测。
                    if let PrincipalScope::Thread { thread_id: scoped } = &principal.scope
                        && requested_thread_id != *scoped
                    {
                        return HostFrame::err(req_id, "forbidden: thread out of principal scope");
                    }
                    let thread = match self.authorize_thread(principal, &requested_thread_id).await
                    {
                        Ok(thread) => thread,
                        Err(err) => return HostFrame::err(req_id, err),
                    };
                    if session_id
                        .as_ref()
                        .is_some_and(|requested| thread.session_id.as_ref() != Some(requested))
                    {
                        return HostFrame::err(req_id, "forbidden: session out of principal scope");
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
                    if let Some(requested_wt) = worktree_path.as_ref() {
                        let req_wt =
                            fs::canonicalize(requested_wt).unwrap_or_else(|_| requested_wt.clone());
                        let actual_wt = thread
                            .worktree_path
                            .as_ref()
                            .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
                        if actual_wt.as_ref() != Some(&req_wt) {
                            return HostFrame::err(
                                req_id,
                                "forbidden: worktree_path does not match thread",
                            );
                        }
                    }
                    thread
                } else {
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
                    match resolved {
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
                    }
                };

                if let Err(err) = self
                    .runtime
                    .restore_thread_config_on_first_touch(&thread.thread_id)
                    .await
                {
                    return HostFrame::err(req_id, err.to_string());
                }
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

                let active_reasoning_effort = configured_reasoning_effort(
                    &self.runtime.engine().effective_config(&thread.thread_id),
                );

                HostFrame::ok(
                    req_id,
                    AttachThreadResponse {
                        thread,
                        active_epoch,
                        pending_decisions,
                        active_reasoning_effort,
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
                let engine = self.runtime.engine();
                if attachments.len() > SUBMIT_MAX_ATTACHMENTS {
                    return HostFrame::err(
                        req_id,
                        format!(
                            "invalid attachments: {} exceeds limit {}",
                            attachments.len(),
                            SUBMIT_MAX_ATTACHMENTS
                        ),
                    );
                }
                let mut attachments = attachments;
                for attachment in &mut attachments {
                    attachment.content_type =
                        match normalize_attachment_content_type(&attachment.content_type) {
                            Ok(mime) => mime,
                            Err(err) => return HostFrame::err(req_id, err),
                        };
                    let existing = match engine.cas().get_bytes(&attachment.blake3).await {
                        Ok(bytes) => bytes,
                        Err(err) => return HostFrame::err(req_id, err.to_string()),
                    };
                    let Some(bytes) = existing else {
                        return HostFrame::err(
                            req_id,
                            format!("attachment cas `{}` not found", attachment.blake3),
                        );
                    };
                    if !matches!(principal.scope, PrincipalScope::All)
                        && !self
                            .runtime
                            .is_attachment_staged_by(&attachment.blake3, &principal.actor_id)
                    {
                        let owned = match verify_thread_cas_ownership(
                            engine.store(),
                            &thread_id,
                            &attachment.blake3,
                        )
                        .await
                        {
                            Ok(owned) => owned,
                            Err(err) => return HostFrame::err(req_id, err),
                        };
                        if !owned {
                            return HostFrame::err(
                                req_id,
                                "forbidden: attachment not staged by principal or owned by thread",
                            );
                        }
                    }
                    // ~keep 以 CAS 真实字节长度覆写客户端声明值，阻断长度字段伪造。
                    attachment.byte_len = bytes.len() as u64;
                }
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
            HostRequest::ListThreads {
                project_root,
                session_id,
                include_archived,
                limit,
            } => match self
                .list_threads_as(principal, project_root, session_id, include_archived, limit)
                .await
            {
                Ok(response) => HostFrame::ok(req_id, response),
                Err(err) => HostFrame::err(req_id, err),
            },
            HostRequest::CreateThread {
                project_root,
                worktree_path,
                session_id,
                parent_thread_id,
                fork_at_seq,
                title,
                initial_goal,
                model_id,
                profile_name,
            } => match self
                .create_thread_as(
                    principal,
                    CreateThreadArgs {
                        project_root,
                        worktree_path,
                        session_id,
                        parent_thread_id,
                        fork_at_seq,
                        title,
                        initial_goal,
                        model_id,
                        profile_name,
                    },
                )
                .await
            {
                Ok(response) => HostFrame::ok(req_id, response),
                Err(err) => HostFrame::err(req_id, err),
            },
            HostRequest::ListModels { thread_id } => {
                match self.list_models_as(principal, thread_id).await {
                    Ok(response) => HostFrame::ok(req_id, response),
                    Err(err) => HostFrame::err(req_id, err),
                }
            }
            HostRequest::SwitchModel {
                thread_id,
                model_id,
                profile_name,
                reasoning_effort,
                mode,
                dry_run,
            } => {
                match self
                    .switch_model_as(
                        principal,
                        &thread_id,
                        &model_id,
                        profile_name.as_deref(),
                        reasoning_effort.as_deref(),
                        mode.unwrap_or(SwitchMode::Auto),
                        dry_run,
                    )
                    .await
                {
                    Ok(response) => HostFrame::ok(req_id, response),
                    Err(err) => HostFrame::err(req_id, err),
                }
            }
            HostRequest::CompactEpoch {
                thread_id,
                instructions,
            } => {
                match self
                    .compact_epoch_as(principal, &thread_id, instructions.as_deref())
                    .await
                {
                    Ok(response) => HostFrame::ok(req_id, response),
                    Err(err) => HostFrame::err(req_id, err),
                }
            }
            HostRequest::RenderMermaid {
                source,
                width,
                channel,
            } => {
                let width = usize::try_from(width).unwrap_or(usize::MAX);
                match crate::mermaid::render_mermaid_async(
                    source,
                    width,
                    channel.unwrap_or_default(),
                )
                .await
                {
                    Ok(rendered) => HostFrame::ok(req_id, rendered),
                    Err(err) => HostFrame::err(req_id, err),
                }
            }
            HostRequest::ListProjectFiles {
                thread_id,
                project_root,
                query,
                limit,
            } => match self
                .list_project_files_as(principal, thread_id, project_root, query, limit)
                .await
            {
                Ok(response) => HostFrame::ok(req_id, response),
                Err(err) => HostFrame::err(req_id, err),
            },
            HostRequest::ListSkills {
                thread_id,
                project_root,
            } => match self
                .list_skills_as(principal, thread_id, project_root)
                .await
            {
                Ok(response) => HostFrame::ok(req_id, response),
                Err(err) => HostFrame::err(req_id, err),
            },
            HostRequest::ReadCasBlob {
                blake3,
                thread_id,
                offset,
                tail_bytes,
                max_bytes,
            } => {
                match self
                    .read_cas_blob_as(principal, &blake3, thread_id, offset, tail_bytes, max_bytes)
                    .await
                {
                    Ok(response) => HostFrame::ok(req_id, response),
                    Err(err) => HostFrame::err(req_id, err),
                }
            }
            HostRequest::PutCasBlob {
                data_base64,
                content_type,
                filename: _,
            } => match self
                .put_cas_blob_as(principal, &data_base64, &content_type)
                .await
            {
                Ok(response) => HostFrame::ok(req_id, response),
                Err(err) => HostFrame::err(req_id, err),
            },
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

    async fn list_threads_as(
        &self,
        principal: &Principal,
        project_root: Option<PathBuf>,
        session_id: Option<SessionId>,
        include_archived: bool,
        limit: Option<u32>,
    ) -> Result<ListThreadsResponse, String> {
        let store = self.runtime.engine().store();
        let limit = limit.unwrap_or(100).clamp(1, 200) as usize;
        let filter = ThreadFilter {
            project_root: project_root.map(canonicalize_or_self),
            session_id,
            include_archived,
            limit: 100_000,
        };
        let mut threads = store
            .list_threads(filter)
            .await
            .map_err(|err| err.to_string())?;
        match &principal.scope {
            PrincipalScope::All => {}
            PrincipalScope::Session { session_id } => {
                threads.retain(|thread| thread.session_id.as_ref() == Some(session_id));
            }
            PrincipalScope::Thread { thread_id } => {
                threads.retain(|thread| &thread.thread_id == thread_id);
            }
        }
        threads.truncate(limit);
        let mut summaries = Vec::with_capacity(threads.len());
        for thread in threads {
            let active_model_id = store
                .get_active_epoch(&thread.thread_id)
                .await
                .map_err(|err| err.to_string())?
                .map(|epoch| epoch.model_id);
            summaries.push(ThreadSummary {
                thread_id: thread.thread_id,
                session_id: thread.session_id,
                project_root: thread.project_root,
                parent_thread_id: thread.parent_thread_id,
                status: thread.status,
                head_thread_seq: thread.head_thread_seq,
                active_model_id,
                title: thread.title,
                updated_at_ms: thread.updated_at_ms,
            });
        }
        Ok(ListThreadsResponse { threads: summaries })
    }

    async fn create_thread_as(
        &self,
        principal: &Principal,
        args: CreateThreadArgs,
    ) -> Result<AttachThreadResponse, String> {
        if !matches!(principal.role, PrincipalRole::Admin) {
            return Err("forbidden: admin principal required to create threads".into());
        }
        let engine = self.runtime.engine();
        let parent = match &args.parent_thread_id {
            Some(parent_id) => Some(self.authorize_thread(principal, parent_id).await?),
            None => None,
        };
        let project_root = canonicalize_or_self(args.project_root);
        let fork_at_seq = match &parent {
            Some(parent) => Some(args.fork_at_seq.unwrap_or(parent.head_thread_seq)),
            None => args.fork_at_seq,
        };
        let child = engine
            .create_thread(CreateThreadRequest {
                thread_id: None,
                session_id: args
                    .session_id
                    .clone()
                    .or_else(|| parent.as_ref().and_then(|p| p.session_id.clone())),
                project_root,
                worktree_path: args
                    .worktree_path
                    .clone()
                    .or_else(|| parent.as_ref().and_then(|p| p.worktree_path.clone())),
                parent_thread_id: args.parent_thread_id.clone(),
                fork_at_seq,
                title: args
                    .title
                    .clone()
                    .or_else(|| parent.as_ref().and_then(|p| p.title.clone())),
                initial_goal: args.initial_goal.clone(),
            })
            .await
            .map_err(|err| err.to_string())?;

        let explicit_target = match &args.model_id {
            Some(model_id) => Some(
                self.runtime
                    .resolve_target_config(model_id, args.profile_name.as_deref())
                    .map_err(|err| err.to_string())?
                    .snapshot,
            ),
            None => match &args.profile_name {
                Some(profile) => {
                    let base_model = engine.effective_config(&child.thread_id).model_id;
                    Some(
                        self.runtime
                            .resolve_target_config(&base_model, Some(profile))
                            .map_err(|err| err.to_string())?
                            .snapshot,
                    )
                }
                None => None,
            },
        };

        match (&parent, explicit_target) {
            (Some(parent), explicit) => {
                let target_snapshot = match explicit {
                    Some(explicit) => explicit,
                    None => {
                        self.runtime
                            .restore_thread_config_on_first_touch(&parent.thread_id)
                            .await
                            .map_err(|err| err.to_string())?;
                        engine.effective_config(&parent.thread_id)
                    }
                };
                let fork_seq = fork_at_seq.unwrap_or(parent.head_thread_seq);
                self.seed_forked_thread(&child, parent, fork_seq, &target_snapshot)
                    .await?;
            }
            (None, Some(target_snapshot)) => {
                engine.set_thread_config(&child.thread_id, target_snapshot.clone());
                self.runtime.mark_thread_restored(&child.thread_id);
                self.runtime
                    .plugin_mount()
                    .sync_turn_boundary(&child, &target_snapshot, engine)
                    .await
                    .map_err(|err| err.to_string())?;
                self.open_aligned_epoch(&child, None).await?;
            }
            (None, None) => {}
        }
        self.runtime.mark_thread_restored(&child.thread_id);
        self.attach_response(&child.thread_id).await
    }

    async fn attach_response(&self, thread_id: &ThreadId) -> Result<AttachThreadResponse, String> {
        let store = self.runtime.engine().store();
        let thread = store
            .get_thread(thread_id)
            .await
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("thread {thread_id} not found"))?;
        let active_epoch = store
            .get_active_epoch(thread_id)
            .await
            .map_err(|err| err.to_string())?;
        let pending_decisions = store
            .list_pending_decisions(Some(thread_id))
            .await
            .unwrap_or_default();
        let active_reasoning_effort =
            configured_reasoning_effort(&self.runtime.engine().effective_config(thread_id));
        Ok(AttachThreadResponse {
            thread,
            active_epoch,
            pending_decisions,
            active_reasoning_effort,
        })
    }

    async fn open_aligned_epoch(
        &self,
        thread: &ThreadProjection,
        preserved_start_seq: Option<u64>,
    ) -> Result<(), String> {
        let engine = self.runtime.engine();
        let store = engine.store();
        let active_epoch = store
            .get_active_epoch(&thread.thread_id)
            .await
            .map_err(|err| err.to_string())?;
        let (epoch_index, start_seq, rollup, handoff) = match active_epoch {
            Some(epoch) => {
                let handoff = epoch.handoff_cas_hash.clone().map(|hash| CasRef {
                    blake3: hash,
                    byte_len: 0,
                    preview: String::new(),
                    content_type: "text/markdown".into(),
                    truncated: false,
                });
                (
                    epoch.epoch_index + 1,
                    preserved_start_seq.unwrap_or(thread.head_thread_seq + 1),
                    epoch.rollup,
                    handoff,
                )
            }
            None => (
                1,
                preserved_start_seq.unwrap_or(thread.head_thread_seq + 1),
                EpochRollup::default(),
                None,
            ),
        };
        let correlation_id = CorrelationId::from(format!("corr_{}", Uuid::now_v7()));
        engine
            .open_new_epoch(
                &thread.thread_id,
                &correlation_id,
                None,
                epoch_index,
                start_seq,
                rollup,
                handoff,
                EpochOpenReason::ModelOrConfigSwitch,
            )
            .await
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    async fn seed_forked_thread(
        &self,
        child: &ThreadProjection,
        parent: &ThreadProjection,
        fork_at_seq: u64,
        target_snapshot: &HarnessConfigSnapshot,
    ) -> Result<(), String> {
        let engine = self.runtime.engine();
        engine.set_thread_config(&child.thread_id, target_snapshot.clone());
        self.runtime.mark_thread_restored(&child.thread_id);
        self.runtime
            .plugin_mount()
            .sync_turn_boundary(child, target_snapshot, engine)
            .await
            .map_err(|err| err.to_string())?;
        let store = engine.store();
        let parent_epoch = store
            .get_active_epoch(&parent.thread_id)
            .await
            .map_err(|err| err.to_string())?;
        let mut parent_facts = match &parent_epoch {
            Some(epoch) => read_epoch_facts(store, &parent.thread_id, epoch).await?,
            None => Vec::new(),
        };
        parent_facts.retain(|fact| fact.thread_seq <= fork_at_seq);
        let anchors = collect_workspace_anchors_with_facts(
            parent.effective_local_dir(),
            parent_epoch.as_ref(),
            &parent_facts,
        )
        .await;
        let transcript = recent_transcript(&parent_facts);
        let tokens_before = estimate_facts_tokens(&parent_facts);
        let handoff = build_fork_handoff(
            &parent.thread_id,
            fork_at_seq,
            &anchors,
            &transcript,
            parent_epoch.as_ref(),
            tokens_before,
        );
        execute_explicit_handoff(engine, &child.thread_id, handoff)
            .await
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    async fn preview_model_switch(
        &self,
        thread: &ThreadProjection,
        model_id: &str,
        profile_name: Option<&str>,
        reasoning_effort: Option<&str>,
    ) -> Result<ModelSwitchPreview, String> {
        let target = self
            .runtime
            .resolve_target_config_with_effort(model_id, profile_name, reasoning_effort)
            .map_err(|err| err.to_string())?;
        let profile_tools =
            configured_profile_tools(&target.snapshot).map_err(|err| err.to_string())?;
        let target_manifest = self
            .runtime
            .plugin_mount()
            .preview_thread_manifest(
                &thread.thread_id,
                thread.effective_local_dir(),
                &profile_tools,
            )
            .map_err(|err| err.to_string())?;
        let target_manifest_hash = blake3::hash(&canonical_json_bytes(&target_manifest))
            .to_hex()
            .to_string();
        let target_wire_names: BTreeSet<String> = target_manifest
            .tools
            .iter()
            .map(|descriptor| descriptor.wire_name.clone())
            .collect();
        let store = self.runtime.engine().store();
        let active_epoch = store
            .get_active_epoch(&thread.thread_id)
            .await
            .map_err(|err| err.to_string())?;
        let active_facts = match &active_epoch {
            Some(epoch) => read_epoch_facts(store, &thread.thread_id, epoch).await?,
            None => Vec::new(),
        };
        let active_tool_calls: BTreeSet<String> = active_facts
            .iter()
            .filter_map(|fact| match &fact.payload {
                Fact::ToolCallPlanned { wire_name, .. } => Some(wire_name.clone()),
                _ => None,
            })
            .collect();
        let tool_manifest_changed = active_epoch
            .as_ref()
            .map(|epoch| epoch.manifest.tool_manifest_hash != target_manifest_hash)
            .unwrap_or(true);
        let old_model_id = active_epoch
            .as_ref()
            .map(|epoch| epoch.model_id.clone())
            .unwrap_or_else(|| {
                self.runtime
                    .engine()
                    .effective_config(&thread.thread_id)
                    .model_id
            });
        let recommended_mode = if tool_manifest_changed {
            "handoff"
        } else {
            "in_place"
        };
        Ok(ModelSwitchPreview {
            cold_cache_est_tokens: estimate_facts_tokens(&active_facts),
            target,
            target_wire_names,
            tool_manifest_changed,
            active_epoch,
            active_facts,
            active_tool_calls,
            old_model_id,
            recommended_mode,
        })
    }

    fn missing_tools_for_in_place(&self, preview: &ModelSwitchPreview) -> Vec<String> {
        let mut missing: Vec<String> = preview
            .active_tool_calls
            .iter()
            .filter(|wire_name| !preview.target_wire_names.contains(*wire_name))
            .cloned()
            .collect();
        missing.sort();
        missing
    }

    async fn list_models_as(
        &self,
        principal: &Principal,
        thread_id: Option<ThreadId>,
    ) -> Result<ListModelsResponse, String> {
        let thread = match thread_id {
            Some(thread_id) => Some(self.authorize_thread(principal, &thread_id).await?),
            None => None,
        };
        let engine = self.runtime.engine();
        let catalog = self.runtime.catalog();
        let cfg = self.runtime.providers_config();
        let default_model_id = cfg
            .default_model
            .clone()
            .unwrap_or_else(|| engine.default_config().model_id);
        let mut model_ids: BTreeSet<String> = cfg.models.keys().cloned().collect();
        model_ids.insert(default_model_id.clone());
        let mut profiles: BTreeSet<String> = cfg.profiles.keys().cloned().collect();
        profiles.insert(UNIVERSAL_PROFILE_NAME.into());
        profiles.insert(FRONTIER_MINIMAL_PROFILE_NAME.into());
        profiles.insert(NEUTRAL_PROFILE_ALIAS.into());
        let active_reasoning_effort = match &thread {
            Some(thread) => {
                self.runtime
                    .restore_thread_config_on_first_touch(&thread.thread_id)
                    .await
                    .map_err(|err| err.to_string())?;
                configured_reasoning_effort(&engine.effective_config(&thread.thread_id))
            }
            None => configured_reasoning_effort(&engine.default_config()),
        };
        let active_epoch = match &thread {
            Some(thread) => engine
                .store()
                .get_active_epoch(&thread.thread_id)
                .await
                .map_err(|err| err.to_string())?,
            None => None,
        };
        let mut models = Vec::with_capacity(model_ids.len());
        for model_id in model_ids {
            let display_name = cfg.resolve_model_display_name(&model_id, catalog);
            let reasoning_levels = cfg.resolve_model_reasoning_levels(&model_id, catalog);
            let modalities = cfg.resolve_model_modalities(&model_id, catalog);
            match cfg.resolve_model(&model_id, catalog) {
                Ok(resolved) => {
                    let provider_name = resolved.provider_name.clone();
                    let availability = self.runtime.provider_availability().get(&provider_name);
                    let available = availability.is_none_or(|availability| availability.is_ready());
                    let unavailable_reason = availability.and_then(|availability| {
                        unavailable_provider_hint(&provider_name, availability)
                    });
                    let context_window = resolved
                        .context_window
                        .or_else(|| Some(catalog.effective_window(&model_id, None)));
                    let matches_active_tool_manifest = match (&thread, &active_epoch) {
                        (Some(thread), Some(epoch)) => configured_profile_tools(&resolved.snapshot)
                            .ok()
                            .and_then(|profile_tools| {
                                self.runtime
                                    .plugin_mount()
                                    .preview_thread_manifest(
                                        &thread.thread_id,
                                        thread.effective_local_dir(),
                                        &profile_tools,
                                    )
                                    .ok()
                            })
                            .map(|manifest| {
                                let hash = blake3::hash(&canonical_json_bytes(&manifest))
                                    .to_hex()
                                    .to_string();
                                hash == epoch.manifest.tool_manifest_hash
                            }),
                        _ => None,
                    };
                    models.push(ModelCatalogView {
                        model_id,
                        display_name,
                        provider_name: (!provider_name.is_empty()).then_some(provider_name),
                        profile_name: resolved.profile_name,
                        context_window,
                        max_output_tokens: resolved.max_output_tokens,
                        reasoning_levels,
                        available,
                        unavailable_reason,
                        matches_active_tool_manifest,
                        modalities: modalities.clone(),
                    });
                }
                Err(_) => models.push(ModelCatalogView {
                    max_output_tokens: catalog.get(&model_id).and_then(|c| c.max_output_tokens),
                    model_id,
                    display_name,
                    provider_name: None,
                    profile_name: String::new(),
                    context_window: None,
                    reasoning_levels,
                    available: true,
                    unavailable_reason: None,
                    matches_active_tool_manifest: None,
                    modalities,
                }),
            }
        }
        Ok(ListModelsResponse {
            default_model_id,
            active_reasoning_effort,
            profiles: profiles.into_iter().collect(),
            models,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn switch_model_as(
        &self,
        principal: &Principal,
        thread_id: &ThreadId,
        model_id: &str,
        profile_name: Option<&str>,
        reasoning_effort: Option<&str>,
        mode: SwitchMode,
        dry_run: bool,
    ) -> Result<SwitchModelResponse, String> {
        match mode {
            SwitchMode::Fork => {
                if !matches!(principal.role, PrincipalRole::Admin) {
                    return Err("forbidden: admin principal required for fork mode".into());
                }
            }
            _ => {
                if !can_edit(principal.role) {
                    return Err(
                        "forbidden: editor or admin principal required to switch models".into(),
                    );
                }
            }
        }
        let thread = self.authorize_thread(principal, thread_id).await?;
        let preview = self
            .preview_model_switch(&thread, model_id, profile_name, reasoning_effort)
            .await?;
        let active_reasoning_effort = configured_reasoning_effort(&preview.target.snapshot);
        if dry_run {
            return Ok(SwitchModelResponse {
                thread_id: thread.thread_id.clone(),
                forked_thread_id: None,
                previous_model_id: preview.old_model_id.clone(),
                target_model_id: preview.target.model_id.clone(),
                profile_name: preview.target.profile_name.clone(),
                active_reasoning_effort,
                recommended_mode: preview.recommended_mode.to_owned(),
                resolved_mode: preview.recommended_mode.to_owned(),
                dry_run: true,
                applied_immediately: false,
                effective_at: "none".into(),
                tool_manifest_changed: preview.tool_manifest_changed,
                cold_cache_est_tokens: preview.cold_cache_est_tokens,
            });
        }
        if mode == SwitchMode::InPlace {
            let missing = self.missing_tools_for_in_place(&preview);
            if !missing.is_empty() {
                return Err(format!(
                    "cannot switch in place: current epoch tool call(s) {} are not provided by the target tool manifest; use mode `handoff` or `fork`",
                    missing.join(", ")
                ));
            }
        }
        let resolved_mode = match mode {
            SwitchMode::Auto => preview.recommended_mode,
            SwitchMode::InPlace => "in_place",
            SwitchMode::Handoff => "handoff",
            SwitchMode::Fork => "fork",
        };
        if thread.status == ThreadStatus::Running && mode != SwitchMode::Fork {
            self.runtime.queue_pending_switch(
                thread.thread_id.clone(),
                PendingThreadSwitch {
                    model_id: model_id.to_owned(),
                    profile_name: profile_name.map(ToOwned::to_owned),
                    reasoning_effort: reasoning_effort.map(ToOwned::to_owned),
                    mode,
                    dry_run: false,
                },
            );
            return Ok(SwitchModelResponse {
                thread_id: thread.thread_id.clone(),
                forked_thread_id: None,
                previous_model_id: preview.old_model_id.clone(),
                target_model_id: preview.target.model_id.clone(),
                profile_name: preview.target.profile_name.clone(),
                active_reasoning_effort,
                recommended_mode: preview.recommended_mode.to_owned(),
                resolved_mode: resolved_mode.to_owned(),
                dry_run: false,
                applied_immediately: false,
                effective_at: "next_turn".into(),
                tool_manifest_changed: preview.tool_manifest_changed,
                cold_cache_est_tokens: preview.cold_cache_est_tokens,
            });
        }
        self.apply_model_switch(&thread, preview, mode).await
    }

    async fn apply_model_switch(
        &self,
        thread: &ThreadProjection,
        preview: ModelSwitchPreview,
        mode: SwitchMode,
    ) -> Result<SwitchModelResponse, String> {
        let engine = self.runtime.engine();
        let active_reasoning_effort = configured_reasoning_effort(&preview.target.snapshot);
        let resolved_mode = match mode {
            SwitchMode::Auto => preview.recommended_mode,
            SwitchMode::InPlace => "in_place",
            SwitchMode::Handoff => "handoff",
            SwitchMode::Fork => "fork",
        };
        if resolved_mode == "fork" {
            let child = engine
                .create_thread(CreateThreadRequest {
                    thread_id: None,
                    session_id: thread.session_id.clone(),
                    project_root: thread.project_root.clone(),
                    worktree_path: thread.worktree_path.clone(),
                    parent_thread_id: Some(thread.thread_id.clone()),
                    fork_at_seq: Some(thread.head_thread_seq),
                    title: thread.title.clone(),
                    initial_goal: None,
                })
                .await
                .map_err(|err| err.to_string())?;
            self.seed_forked_thread(
                &child,
                thread,
                thread.head_thread_seq,
                &preview.target.snapshot,
            )
            .await?;
            return Ok(SwitchModelResponse {
                thread_id: thread.thread_id.clone(),
                forked_thread_id: Some(child.thread_id),
                previous_model_id: preview.old_model_id.clone(),
                target_model_id: preview.target.model_id.clone(),
                profile_name: preview.target.profile_name.clone(),
                active_reasoning_effort,
                recommended_mode: preview.recommended_mode.to_owned(),
                resolved_mode: "fork".into(),
                dry_run: false,
                applied_immediately: true,
                effective_at: "immediate".into(),
                tool_manifest_changed: preview.tool_manifest_changed,
                cold_cache_est_tokens: preview.cold_cache_est_tokens,
            });
        }
        if resolved_mode == "in_place" {
            let missing = self.missing_tools_for_in_place(&preview);
            if !missing.is_empty() {
                return Err(format!(
                    "cannot switch in place: current epoch tool call(s) {} are not provided by the target tool manifest; use mode `handoff` or `fork`",
                    missing.join(", ")
                ));
            }
            engine.set_thread_config(&thread.thread_id, preview.target.snapshot.clone());
            self.runtime.mark_thread_restored(&thread.thread_id);
            self.runtime
                .plugin_mount()
                .sync_turn_boundary(thread, &preview.target.snapshot, engine)
                .await
                .map_err(|err| err.to_string())?;
            let preserved_start = preview.active_epoch.as_ref().map(|epoch| epoch.start_seq);
            self.open_aligned_epoch(thread, preserved_start).await?;
        } else {
            let Some(active_epoch) = &preview.active_epoch else {
                return Err("thread has no active epoch to hand off from".into());
            };
            let anchors = collect_workspace_anchors_with_facts(
                thread.effective_local_dir(),
                Some(active_epoch),
                &preview.active_facts,
            )
            .await;
            let prefix_request = engine
                .project_active_request(&thread.thread_id)
                .await
                .map_err(|err| err.to_string())?;
            let current_config = engine.effective_config(&thread.thread_id);
            let context_window = compaction_context_window(
                &self.runtime,
                &current_config,
                &prefix_request.fingerprint.model_id,
            );
            let handoff = build_compaction_handoff(
                self.runtime.compaction_runtime(),
                CompactionTrigger::ModelHandoff,
                prefix_request,
                &CompactionPolicyConfig::from_snapshot(&current_config),
                &preview.target.model_id,
                active_epoch,
                &preview.active_facts,
                &anchors,
                None,
                context_window,
                CancellationToken::new(),
            )
            .await
            .map_err(|err| format!("{}: {}", err.code(), err))?;
            engine.set_thread_config(&thread.thread_id, preview.target.snapshot.clone());
            self.runtime.mark_thread_restored(&thread.thread_id);
            self.runtime
                .plugin_mount()
                .sync_turn_boundary(thread, &preview.target.snapshot, engine)
                .await
                .map_err(|err| err.to_string())?;
            execute_explicit_handoff(engine, &thread.thread_id, handoff)
                .await
                .map_err(|err| err.to_string())?;
        }
        Ok(SwitchModelResponse {
            thread_id: thread.thread_id.clone(),
            forked_thread_id: None,
            previous_model_id: preview.old_model_id,
            target_model_id: preview.target.model_id,
            profile_name: preview.target.profile_name,
            active_reasoning_effort,
            recommended_mode: preview.recommended_mode.to_owned(),
            resolved_mode: resolved_mode.into(),
            dry_run: false,
            applied_immediately: true,
            effective_at: "immediate".into(),
            tool_manifest_changed: preview.tool_manifest_changed,
            cold_cache_est_tokens: preview.cold_cache_est_tokens,
        })
    }

    async fn compact_epoch_as(
        &self,
        principal: &Principal,
        thread_id: &ThreadId,
        instructions: Option<&str>,
    ) -> Result<CompactEpochResponse, String> {
        if !can_edit(principal.role) {
            return Err("forbidden: editor or admin principal required to compact epochs".into());
        }
        let thread = self.authorize_thread(principal, thread_id).await?;
        if thread.status == ThreadStatus::Running {
            return Err(
                "thread is running; wait for the current turn to finish or cancel it before compacting"
                    .into(),
            );
        }
        self.runtime
            .restore_thread_config_on_first_touch(&thread.thread_id)
            .await
            .map_err(|err| err.to_string())?;
        let engine = self.runtime.engine();
        let effective_config = engine.effective_config(&thread.thread_id);
        self.runtime
            .plugin_mount()
            .sync_turn_boundary(&thread, &effective_config, engine)
            .await
            .map_err(|err| err.to_string())?;
        let store = engine.store();
        let active_epoch = store
            .get_active_epoch(&thread.thread_id)
            .await
            .map_err(|err| err.to_string())?
            .ok_or_else(|| "thread has no active epoch to compact".to_owned())?;
        let facts = read_epoch_facts(store, &thread.thread_id, &active_epoch).await?;
        let anchors = collect_workspace_anchors_with_facts(
            thread.effective_local_dir(),
            Some(&active_epoch),
            &facts,
        )
        .await;
        let prefix_request = engine
            .project_active_request(&thread.thread_id)
            .await
            .map_err(|err| err.to_string())?;
        let context_window = compaction_context_window(
            &self.runtime,
            &effective_config,
            &prefix_request.fingerprint.model_id,
        );
        let handoff = build_compaction_handoff(
            self.runtime.compaction_runtime(),
            CompactionTrigger::Manual,
            prefix_request,
            &CompactionPolicyConfig::from_snapshot(&effective_config),
            &active_epoch.model_id,
            &active_epoch,
            &facts,
            &anchors,
            instructions,
            context_window,
            CancellationToken::new(),
        )
        .await
        .map_err(|err| format!("{}: {}", err.code(), err))?;
        let tokens_before = handoff.tokens_before;
        let policy_id = handoff
            .policy_id
            .clone()
            .unwrap_or_else(|| COMPACTION_POLICY_ID.to_owned());
        let policy_version = handoff
            .policy_version
            .clone()
            .unwrap_or_else(|| COMPACTION_POLICY_VERSION.to_owned());
        let summary_preview = preview_summary(&handoff.summary_text);
        let summary_truncated = handoff.summary_truncated;
        let ratio = handoff.ratio;
        let retained_user_turns = handoff.retained_user_turns;
        let usage = handoff.usage.clone();
        let tokens_after = handoff.tokens_after;
        let latest = self.authorize_thread(principal, thread_id).await?;
        let latest_epoch = store
            .get_active_epoch(thread_id)
            .await
            .map_err(|err| err.to_string())?;
        if latest.status == ThreadStatus::Running
            || latest.head_thread_seq != thread.head_thread_seq
            || latest_epoch.as_ref().map(|epoch| &epoch.epoch_id) != Some(&active_epoch.epoch_id)
        {
            return Err(
                "compaction_stale: thread changed while the summary was generated; current epoch kept, retry /compact"
                    .into(),
            );
        }
        let new_epoch = execute_explicit_handoff(engine, &thread.thread_id, handoff)
            .await
            .map_err(|err| err.to_string())?;
        let audit_cas_ref = new_epoch
            .rollup
            .extensions
            .get(COMPACTION_METADATA_KEY)
            .and_then(|metadata| metadata.get("audit_cas_ref"))
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned);
        Ok(CompactEpochResponse {
            closed_epoch_id: active_epoch.epoch_id,
            new_epoch_id: new_epoch.epoch_id,
            tokens_before,
            tokens_after,
            tokens_approximate: true,
            ratio,
            retained_user_turns,
            summary_preview,
            summary_truncated,
            usage,
            plugin_id: policy_id,
            plugin_version: policy_version,
            handoff_cas_ref: new_epoch.handoff_cas_hash,
            audit_cas_ref,
        })
    }

    async fn resolve_project_scope(
        &self,
        principal: &Principal,
        thread_id: Option<ThreadId>,
        project_root: Option<PathBuf>,
    ) -> Result<PathBuf, String> {
        match thread_id {
            Some(thread_id) => {
                let thread = self.authorize_thread(principal, &thread_id).await?;
                let thread_root = canonicalize_or_self(thread.project_root.clone());
                let effective_dir =
                    canonicalize_or_self(thread.effective_local_dir().to_path_buf());
                match (&principal.scope, project_root) {
                    (PrincipalScope::All, Some(root)) => Ok(canonicalize_or_self(root)),
                    (PrincipalScope::All, None) => Ok(effective_dir),
                    (_, Some(root)) => {
                        let root = canonicalize_or_self(root);
                        if root != thread_root && root != effective_dir {
                            return Err("forbidden: project_root outside thread scope".into());
                        }
                        Ok(root)
                    }
                    (_, None) => Ok(effective_dir),
                }
            }
            None => {
                if !matches!(principal.scope, PrincipalScope::All) {
                    return Err("forbidden: thread_id required for scoped principal".into());
                }
                let root =
                    project_root.ok_or_else(|| "project_root or thread_id required".to_owned())?;
                Ok(canonicalize_or_self(root))
            }
        }
    }

    async fn list_project_files_as(
        &self,
        principal: &Principal,
        thread_id: Option<ThreadId>,
        project_root: Option<PathBuf>,
        query: Option<String>,
        limit: Option<u32>,
    ) -> Result<ProjectFilesResponse, String> {
        let root = self
            .resolve_project_scope(principal, thread_id, project_root)
            .await?;
        let mut files = match git_ls_files(&root).await {
            Some(files) => files,
            None => walk_project_files(&root),
        };
        if let Some(query) = query.filter(|query| !query.is_empty()) {
            let needle = query.to_lowercase();
            files.retain(|file| file.to_lowercase().contains(&needle));
        }
        files.sort();
        files.dedup();
        let cap = LIST_PROJECT_FILES_HARD_CAP;
        let requested = limit.unwrap_or(cap as u32).clamp(1, cap as u32) as usize;
        let truncated = files.len() > requested;
        files.truncate(requested);
        Ok(ProjectFilesResponse {
            project_root: root,
            files,
            truncated,
        })
    }

    async fn list_skills_as(
        &self,
        principal: &Principal,
        thread_id: Option<ThreadId>,
        project_root: Option<PathBuf>,
    ) -> Result<ListSkillsResponse, String> {
        let root = self
            .resolve_project_scope(principal, thread_id, project_root)
            .await?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let skills: Vec<SkillSummary> = discover_skills(&root, home.as_deref());
        Ok(ListSkillsResponse { skills })
    }

    async fn put_cas_blob_as(
        &self,
        principal: &Principal,
        data_base64: &str,
        content_type: &str,
    ) -> Result<PutCasBlobResponse, String> {
        if !principal.can_mutate() {
            return Err("forbidden: principal role cannot stage attachments".into());
        }
        let mime = normalize_attachment_content_type(content_type)?;
        // ~keep 解码前先按 base64 膨胀比粗检长度，防止超限载荷在解码阶段撑爆内存。
        let rough_limit = (PUT_CAS_BLOB_MAX_BYTES / 3 + 2) * 4;
        if data_base64.len() > rough_limit {
            return Err(format!(
                "attachment exceeds {} bytes",
                PUT_CAS_BLOB_MAX_BYTES
            ));
        }
        let raw = base64::engine::general_purpose::STANDARD
            .decode(data_base64)
            .map_err(|err| format!("invalid base64 payload: {err}"))?;
        if raw.is_empty() {
            return Err("attachment payload is empty".into());
        }
        if raw.len() > PUT_CAS_BLOB_MAX_BYTES {
            return Err(format!(
                "attachment exceeds {} bytes",
                PUT_CAS_BLOB_MAX_BYTES
            ));
        }
        let cas_ref = self
            .runtime
            .engine()
            .cas()
            .put_bytes(&raw, &mime)
            .await
            .map_err(|err| err.to_string())?;
        self.runtime
            .record_staged_attachment(&cas_ref.blake3, &principal.actor_id);
        Ok(PutCasBlobResponse { cas_ref })
    }

    async fn read_cas_blob_as(
        &self,
        principal: &Principal,
        blake3: &str,
        thread_id: Option<ThreadId>,
        offset: Option<u64>,
        tail_bytes: Option<u64>,
        max_bytes: Option<u64>,
    ) -> Result<ReadCasBlobResponse, String> {
        if offset.is_some() && tail_bytes.is_some() {
            return Err("offset and tail_bytes are mutually exclusive".into());
        }
        let engine = self.runtime.engine();
        if !matches!(principal.scope, PrincipalScope::All) {
            let Some(thread_id) = thread_id else {
                return Err("forbidden: thread_id required for scoped principal".into());
            };
            self.authorize_thread(principal, &thread_id).await?;
            if !verify_thread_cas_ownership(engine.store(), &thread_id, blake3).await? {
                return Err("forbidden: cas blob not owned by thread".into());
            }
        } else if let Some(thread_id) = &thread_id {
            self.authorize_thread(principal, thread_id).await?;
        }
        let bytes = engine
            .cas()
            .get_bytes(blake3)
            .await
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("cas blob `{blake3}` not found"))?;
        let byte_len = bytes.len() as u64;
        let cap = max_bytes
            .unwrap_or(READ_CAS_BLOB_MAX_BYTES as u64)
            .clamp(1, READ_CAS_BLOB_MAX_BYTES as u64) as usize;
        let start = if let Some(offset) = offset {
            offset.min(byte_len) as usize
        } else if let Some(tail) = tail_bytes {
            let tail = tail.min(cap as u64).min(byte_len) as usize;
            bytes.len() - tail
        } else {
            0
        };
        let mut start = start;
        let mut end = (start + cap).min(bytes.len());
        // ~keep 文本 CAS 的分页边界落在 UTF-8 字符边界上，避免客户端按解码文本长度推进 offset 时跳字。
        if end < bytes.len()
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            while start < bytes.len() && !text.is_char_boundary(start) {
                start += 1;
            }
            while end > start && !text.is_char_boundary(end) {
                end -= 1;
            }
        }
        let slice = &bytes[start..end];
        let is_utf8 = std::str::from_utf8(slice).is_ok();
        let content = String::from_utf8_lossy(slice).into_owned();
        Ok(ReadCasBlobResponse {
            blake3: blake3.to_owned(),
            content,
            is_utf8,
            byte_len,
            offset: start as u64,
            truncated: if tail_bytes.is_some() {
                start > 0
            } else {
                end < bytes.len()
            },
        })
    }

    async fn apply_pending_switch(
        &self,
        thread: &ThreadProjection,
        pending: PendingThreadSwitch,
    ) -> Result<(), String> {
        let preview = self
            .preview_model_switch(
                thread,
                &pending.model_id,
                pending.profile_name.as_deref(),
                pending.reasoning_effort.as_deref(),
            )
            .await?;
        self.apply_model_switch(thread, preview, pending.mode)
            .await
            .map(|_| ())
    }

    async fn prepare_turn(
        &self,
        thread: &ThreadProjection,
        user_input: &str,
    ) -> Result<(), String> {
        let engine = self.runtime.engine();
        self.runtime
            .restore_thread_config_on_first_touch(&thread.thread_id)
            .await
            .map_err(|err| err.to_string())?;
        if let Some(pending) = self.runtime.take_pending_switch(&thread.thread_id) {
            self.apply_pending_switch(thread, pending).await?;
        }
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

fn canonicalize_or_self(path: PathBuf) -> PathBuf {
    fs::canonicalize(&path).unwrap_or(path)
}

fn normalize_attachment_content_type(raw: &str) -> Result<String, String> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.len() > 128
        || normalized
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(format!("invalid content_type: {raw}"));
    }
    let allowed = matches!(
        normalized.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "application/pdf"
    ) || normalized.starts_with("audio/")
        || normalized.starts_with("video/")
        || normalized.starts_with("text/");
    if !allowed {
        return Err(format!("invalid content_type: {raw}"));
    }
    Ok(normalized)
}

async fn read_epoch_facts(
    store: &Arc<dyn FactStore>,
    thread_id: &ThreadId,
    epoch: &ContextEpochProjection,
) -> Result<Vec<FactEnvelope>, String> {
    let stored = store
        .read_thread_facts(thread_id, epoch.start_seq.saturating_sub(1), 4_096)
        .await
        .map_err(|err| err.to_string())?;
    Ok(stored
        .into_iter()
        .filter_map(stored_fact_to_envelope)
        .collect())
}

/// 校验指定 CAS 对象是否归属该线程：命中任一事实的 `cas_refs` 或活跃纪元清单哈希。
pub(crate) async fn verify_thread_cas_ownership(
    store: &Arc<dyn FactStore>,
    thread_id: &ThreadId,
    blake3: &str,
) -> Result<bool, String> {
    let mut after = 0u64;
    loop {
        let page = store
            .read_thread_facts(thread_id, after, 512)
            .await
            .map_err(|err| err.to_string())?;
        if page.is_empty() {
            break;
        }
        for fact in &page {
            if fact.cas_refs.iter().any(|hash| hash == blake3) {
                return Ok(true);
            }
        }
        let Some(last) = page.last().map(|fact| fact.thread_seq) else {
            break;
        };
        if last <= after {
            break;
        }
        after = last;
        if page.len() < 512 {
            break;
        }
    }
    if let Some(epoch) = store
        .get_active_epoch(thread_id)
        .await
        .map_err(|err| err.to_string())?
        && (epoch.manifest.harness_config_hash == blake3
            || epoch.manifest.tool_manifest_hash == blake3
            || epoch.handoff_cas_hash.as_deref() == Some(blake3))
    {
        return Ok(true);
    }
    Ok(false)
}

async fn git_ls_files(root: &Path) -> Option<Vec<String>> {
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    match tokio::time::timeout(Duration::from_secs(3), command.output()).await {
        Ok(Ok(output)) if output.status.success() => Some(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
        ),
        _ => None,
    }
}

fn walk_project_files(root: &Path) -> Vec<String> {
    WalkDir::new(root)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            !matches!(name.as_ref(), ".git" | "target" | "node_modules")
        })
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| {
            entry
                .path()
                .strip_prefix(root)
                .ok()
                .map(|path| path.to_string_lossy().replace('\\', "/"))
        })
        .collect()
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
