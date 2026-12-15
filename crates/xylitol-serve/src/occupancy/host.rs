use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use chrono::Local;
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::occupancy::engine::{OccupancyEngine, OccupancyFactory, SessionDriver};
use crate::occupancy::envelope;
use crate::occupancy::idempotency::{Admission, IdempotencyLedger, conflict_result};
use crate::occupancy::oauth::HostOAuthGateway;
use crate::occupancy::rpc_module::describe_value;
use crate::occupancy::ws::{
    EventJournal, ReverseRpcGateway, ReverseRpcResult, downlink_notification,
};
use crate::wire::Reply;
#[cfg(test)]
use crate::workspaces::replace_workspaces_block;
use crate::workspaces::{
    config_file_in, global_config_dir, normalize_workspaces, read_profile_workspaces_at,
    read_workspaces_file, write_project_workspaces_at,
};
use crate::{MUX_CHAN_CAP, MuxSink, OccupiedHost};
use xylitol_plugin_sdk::ask::{AskArgs, AskModeArg, AskOptionArg, AskQuestionArg, AskUserGateway};
use xylitol_plugin_sdk::error::{XySessionStoreError, XyToolError};
use xylitol_plugin_sdk::lifecycle::XyEvent;
use xylitol_plugin_sdk::mcp::McpResourceContext;
use xylitol_plugin_sdk::mcp::{
    McpElicitationAction, McpElicitationGateway, McpElicitationRequest, McpElicitationResponse,
};
use xylitol_plugin_sdk::session::{RunOutcome, SessionEntry};
use xylitol_protocol::Command;
use xylitol_protocol::method::{
    BASH_OUTPUT, QUESTION_REQUESTED, SESSION_EVENT, SESSION_MODEL, SESSION_RESOURCES,
    SESSION_RESYNC_REQUIRED, SESSION_SUBSCRIBED, is_unary_method,
};
use xylitol_protocol::registry::parse_command;
use xylitol_protocol::registry::{
    METHOD_ABORT, METHOD_ARM_TOOL_FREEZE, METHOD_CONFIG_WORKSPACES, METHOD_EXPORT_JSONL,
    METHOD_GENERATE_SESSION_NAME, METHOD_GET_AVAILABLE_MODELS, METHOD_GET_STATE,
    METHOD_HOST_DESCRIBE, METHOD_IMPORT_JSONL, METHOD_LOADED_RESOURCES, METHOD_MCP_CATALOG,
    METHOD_MCP_OAUTH_CANCEL, METHOD_MCP_OAUTH_START, METHOD_MCP_OAUTH_STATUS,
    METHOD_MCP_PROMPT_GET, METHOD_MCP_RESOURCE_READ, METHOD_PERSIST_TRUST, METHOD_PROMPT,
    METHOD_RELOAD, METHOD_SESSION_DETACH, METHOD_SESSION_TREE, METHOD_SET_WORKSPACES,
    METHOD_SUBSCRIBE,
};
use xylitol_protocol::{
    BashOutputPayload, Notification, QuestionRequestedPayload, RpcResult, SessionEventPayload,
    SessionModelPayload, SessionResourcesPayload, SessionResyncRequiredPayload,
    SessionSubscribedPayload,
};
use xylitol_runtime::XyDriverError;
use xylitol_runtime::agent::RuntimeBaseline;
use xylitol_runtime::agent::automation::{AutomationAction, AutomationEngine};
use xylitol_runtime::driver::{
    LoadedResourcesSnapshot, ModelInfo, ProjectTrustMode, RuntimeReloadReport,
};

pub struct HostState {
    pub ports: RuntimeBaseline,
    pub reload: ReloadBaseline,
    pub factory: Arc<dyn OccupancyFactory>,
    pub sessions: RwLock<HashMap<String, Arc<SessionSlot>>>,
    pub unbound_mux: Mutex<Vec<(u64, MuxSink)>>,
    next_mux_id: AtomicU64,
    pub resource_driver: Mutex<Option<Box<dyn OccupancyEngine>>>,
    pub in_process_downlink: broadcast::Sender<Notification>,
    pub reload_cancel: Mutex<Option<CancellationToken>>,
    pub shutting_down: AtomicBool,
    pub fallback_session: String,
    pub write_lock_linger: std::sync::Mutex<Duration>,
    pub sessions_dir: std::sync::Mutex<PathBuf>,
    seq_watermarks: std::sync::Mutex<HashMap<String, u64>>,
}

#[derive(Default)]
struct PendingRuntimeSetting {
    model: std::sync::Mutex<Option<String>>,
    thinking: std::sync::Mutex<Option<String>>,
}

impl PendingRuntimeSetting {
    fn new() -> Self {
        Self {
            model: std::sync::Mutex::new(None),
            thinking: std::sync::Mutex::new(None),
        }
    }

    fn set_model(&self, id: String) {
        if let Ok(mut pending) = self.model.lock() {
            *pending = Some(id);
        }
    }

    fn set_thinking(&self, level: String) {
        if let Ok(mut pending) = self.thinking.lock() {
            *pending = Some(level);
        }
    }

    fn take_all(&self) -> (Option<String>, Option<String>) {
        let model = self.model.lock().ok().and_then(|mut g| g.take());
        let thinking = self.thinking.lock().ok().and_then(|mut g| g.take());
        (model, thinking)
    }

    fn clear(&self) {
        if let Ok(mut g) = self.model.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.thinking.lock() {
            *g = None;
        }
    }
}

#[derive(Clone)]
pub struct ReloadBaseline {
    pub cwd: PathBuf,
    pub agent_dir: PathBuf,
    pub project_trusted: bool,
    pub default_model_id: Option<String>,
    pub trust_audit: xylitol_runtime::TrustAuditConfig,
}

pub struct SessionSlot {
    pub session_id: String,
    pub journal: Mutex<EventJournal>,
    pub driver: SessionDriver,
    pub subscribers: Mutex<HashMap<u64, MuxSink>>,
    observing: Mutex<HashSet<u64>>,
    linger_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    eviction_gate: Mutex<()>,
    pub gateway: Arc<ReverseRpcGateway>,
    pub in_process_downlink: broadcast::Sender<Notification>,
    next_conn: AtomicU64,
    resync_offered: AtomicBool,
    turn_inflight: AtomicBool,
    queued_wake_pending: AtomicBool,
    pending_runtime: PendingRuntimeSetting,
    pub latest_tape: std::sync::Mutex<Option<xylitol_plugin_sdk::message::AgentMessage>>,
    mcp_watch_started: AtomicBool,
    pub bash_run_cancel: std::sync::Mutex<Option<CancellationToken>>,
    pub idempotency: IdempotencyLedger,
    pub loop_registry: Option<Arc<xylitol_plugin_sdk::LoopMiddlewareRegistry>>,
    pub workspaces: std::sync::Mutex<WorkspaceSet>,
    automation: Mutex<Option<Arc<Mutex<AutomationEngine>>>>,
    automation_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[derive(Clone, Debug, Default)]
pub struct WorkspaceSet {
    pub primary: PathBuf,
    pub additional: Vec<PathBuf>,
}

impl HostState {
    pub fn new(
        ports: RuntimeBaseline,
        reload: ReloadBaseline,
        factory: Arc<dyn OccupancyFactory>,
        fallback_session: String,
    ) -> Arc<Self> {
        let (in_process_downlink, _) = broadcast::channel(MUX_CHAN_CAP);
        Arc::new(Self {
            ports,
            reload,
            factory,
            sessions: RwLock::new(HashMap::new()),
            unbound_mux: Mutex::new(Vec::new()),
            next_mux_id: AtomicU64::new(1),
            resource_driver: Mutex::new(None),
            in_process_downlink,
            reload_cancel: Mutex::new(None),
            shutting_down: AtomicBool::new(false),
            fallback_session,
            write_lock_linger: std::sync::Mutex::new(Duration::from_secs(60)),
            sessions_dir: std::sync::Mutex::new(PathBuf::new()),
            seq_watermarks: std::sync::Mutex::new(HashMap::new()),
        })
    }

    pub fn remember_sessions_dir(self: Arc<Self>, sessions_dir: PathBuf) -> Arc<Self> {
        if let Ok(mut g) = self.sessions_dir.lock() {
            *g = sessions_dir;
        }
        self
    }

    pub fn from_bootstrap(
        ports: RuntimeBaseline,
        reload: ReloadBaseline,
        factory: Arc<dyn OccupancyFactory>,
        fallback_session: String,
    ) -> Arc<Self> {
        Self::new(ports, reload, factory, fallback_session)
    }

    pub fn arm_test_linger(self: Arc<Self>) -> Arc<Self> {
        if let Ok(mut g) = self.write_lock_linger.lock() {
            *g = Duration::from_millis(80);
        }
        self
    }

    pub async fn slot(&self, session_id: &str) -> Arc<SessionSlot> {
        {
            let map = self.sessions.read().await;
            if let Some(s) = map.get(session_id) {
                return s.clone();
            }
        }
        let watermark = self.seq_watermark(session_id);
        let mut map = self.sessions.write().await;
        map.entry(session_id.to_string())
            .or_insert_with(|| {
                SessionSlot::with_seq(
                    session_id,
                    self.in_process_downlink.clone(),
                    self.factory.loop_registry(),
                    watermark,
                )
            })
            .clone()
    }

    async fn existing_slot(&self, session_id: &str) -> Option<Arc<SessionSlot>> {
        self.sessions.read().await.get(session_id).cloned()
    }

    fn seq_watermark(&self, session_id: &str) -> u64 {
        self.seq_watermarks
            .lock()
            .ok()
            .and_then(|g| g.get(session_id).copied())
            .unwrap_or(1)
    }

    fn remember_seq_watermark(&self, session_id: &str, next_seq: u64) {
        if let Ok(mut g) = self.seq_watermarks.lock() {
            g.insert(session_id.to_string(), next_seq.max(1));
        }
    }

    pub async fn evict_slot(&self, slot: &Arc<SessionSlot>) {
        let next_seq = slot.journal.lock().await.next_seq();
        self.remember_seq_watermark(&slot.session_id, next_seq);
        if let Some(task) = slot.automation_task.lock().await.take() {
            task.abort();
        }
        *slot.automation.lock().await = None;
        self.factory.release_session(&slot.session_id);
        slot.driver.release_and_join().await;
        self.sessions.write().await.remove(&slot.session_id);
    }

    pub fn session_id_from_payload(&self, payload: &Value) -> String {
        serde_json::from_value::<SessionIdPayload>(payload.clone())
            .unwrap_or_default()
            .session_id
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.fallback_session.clone())
    }

    pub async fn register_unbound_mux(&self, tx: MuxSink) -> u64 {
        let id = self.next_mux_id.fetch_add(1, Ordering::Relaxed);
        self.unbound_mux.lock().await.push((id, tx));
        id
    }

    pub async fn bind_mux_to_session(
        &self,
        slot: &SessionSlot,
        last_seq: u64,
        mux_id: Option<u64>,
    ) -> RpcResult {
        let bound = match mux_id {
            Some(id) => self.bind_single_mux(slot, id).await,
            None => self.bind_all_unbound_muxes(slot).await,
        };
        Self::cancel_write_linger(slot).await;
        let inflight = slot.turn_inflight_active();
        let observe = inflight && last_seq == 0;
        if observe {
            slot.observe(bound.iter().copied()).await;
        }
        let result = slot
            .replay_or_resync(&bound, observe, inflight, last_seq)
            .await;
        slot.sync_model_downlink().await;
        result
    }

    async fn bind_single_mux(&self, slot: &SessionSlot, id: u64) -> Vec<u64> {
        let tx = {
            let mut unbound = self.unbound_mux.lock().await;
            unbound
                .iter()
                .position(|(other, _)| *other == id)
                .map(|pos| unbound.swap_remove(pos).1)
        };
        if let Some(tx) = tx {
            slot.subscribers.lock().await.entry(id).or_insert(tx);
        }
        vec![id]
    }

    async fn bind_all_unbound_muxes(&self, slot: &SessionSlot) -> Vec<u64> {
        let pending = {
            let mut unbound = self.unbound_mux.lock().await;
            std::mem::take(&mut *unbound)
        };
        let mut bound = Vec::new();
        for (id, tx) in pending {
            slot.subscribers.lock().await.insert(id, tx);
            bound.push(id);
        }
        bound
    }

    async fn cancel_write_linger(slot: &SessionSlot) {
        if let Some(task) = slot.linger_task.lock().await.take() {
            task.abort();
        }
    }

    fn linger_duration(&self) -> Duration {
        *self
            .write_lock_linger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    pub fn occupancy_lock_path(&self, session_id: &str) -> PathBuf {
        self.sessions_dir
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join(session_id)
            .join("session.lock")
    }

    async fn live_subscriber_count(slot: &SessionSlot) -> usize {
        let mut subs = slot.subscribers.lock().await;
        let before = subs.len();
        subs.retain(|_, tx| !tx.is_closed());
        if subs.len() != before {
            slot.observing
                .lock()
                .await
                .retain(|id| subs.contains_key(id));
        }
        subs.len()
    }

    pub async fn respond(&self, rpc_id: &str, payload: Value) -> bool {
        let map = self.sessions.read().await;
        for slot in map.values() {
            if slot.gateway.handle_respond(rpc_id, &payload) {
                return true;
            }
        }
        false
    }

    async fn ensure_resource_driver(
        &self,
    ) -> tokio::sync::MutexGuard<'_, Option<Box<dyn OccupancyEngine>>> {
        let mut guard = self.resource_driver.lock().await;
        if guard.is_none() {
            *guard = Some(self.factory.new_driver());
        }
        guard
    }

    pub async fn reload_resources(&self) -> Result<RuntimeReloadReport, XyDriverError> {
        let cancel = CancellationToken::new();
        *self.reload_cancel.lock().await = Some(cancel.clone());
        let slots: Vec<Arc<SessionSlot>> = {
            let sessions = self.sessions.read().await;
            sessions.values().cloned().collect()
        };
        let mut report = None;
        for slot in slots {
            let mut g = slot.driver.lock().await;
            if let Some(driver) = g.as_mut() {
                report = Some(driver.reload_runtime(&cancel).await);
                if matches!(&report, Some(Err(_))) {
                    break;
                }
            }
        }
        let result = match report {
            Some(r) => {
                if r.is_ok() {
                    let mut guard = self.resource_driver.lock().await;
                    if let Some(driver) = guard.as_mut() {
                        let _ = driver.reload_runtime(&cancel).await;
                    }
                }
                r
            }
            None => {
                let mut guard = self.ensure_resource_driver().await;
                guard
                    .as_mut()
                    .expect("resource driver initialized")
                    .reload_runtime(&cancel)
                    .await
            }
        };
        *self.reload_cancel.lock().await = None;
        result
    }

    pub async fn abort_reload(&self) -> bool {
        let guard = self.reload_cancel.lock().await;
        if let Some(cancel) = guard.as_ref() {
            cancel.cancel();
            true
        } else {
            false
        }
    }

    pub async fn loaded_resources_snapshot(&self) -> LoadedResourcesSnapshot {
        self.loaded_resources_snapshot_for("").await
    }

    pub async fn loaded_resources_snapshot_for(&self, session_id: &str) -> LoadedResourcesSnapshot {
        if !session_id.is_empty() {
            let slot = {
                let sessions = self.sessions.read().await;
                sessions.get(session_id).cloned()
            };
            if let Some(slot) = slot {
                let mut guard = slot.driver.lock().await;
                if let Some(driver) = guard.as_mut() {
                    let _ = driver.poll_prepare_progress().await;
                    return driver.loaded_resources_snapshot().await;
                }
            }
        }
        let slots: Vec<Arc<SessionSlot>> = {
            let sessions = self.sessions.read().await;
            sessions.values().cloned().collect()
        };
        for slot in slots {
            let mut guard = slot.driver.lock().await;
            if let Some(driver) = guard.as_mut() {
                let _ = driver.poll_prepare_progress().await;
                return driver.loaded_resources_snapshot().await;
            }
        }
        let mut guard = self.ensure_resource_driver().await;
        let driver = guard.as_mut().expect("resource driver initialized");
        driver.begin_session_prepare().await;
        let _ = driver.poll_prepare_progress().await;
        driver.loaded_resources_snapshot().await
    }
}

pub struct RunInflightGuard {
    slot: Arc<SessionSlot>,
    active: bool,
}

impl RunInflightGuard {
    pub fn try_acquire(slot: &Arc<SessionSlot>) -> Option<Self> {
        if slot
            .turn_inflight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            Some(Self {
                slot: slot.clone(),
                active: true,
            })
        } else {
            None
        }
    }
}

impl Drop for RunInflightGuard {
    fn drop(&mut self) {
        if self.active {
            self.slot.turn_inflight.store(false, Ordering::SeqCst);
        }
    }
}

fn journal_wrapped_gap(journal: &EventJournal, last_seq: u64) -> bool {
    journal.is_full() && last_seq < journal.min_seq() && journal.min_seq() > 1
}

impl SessionSlot {
    pub fn new(
        session_id: impl Into<String>,
        in_process_downlink: broadcast::Sender<Notification>,
        loop_registry: Option<Arc<xylitol_plugin_sdk::LoopMiddlewareRegistry>>,
    ) -> Arc<Self> {
        Self::with_seq(session_id, in_process_downlink, loop_registry, 1)
    }

    pub fn with_seq(
        session_id: impl Into<String>,
        in_process_downlink: broadcast::Sender<Notification>,
        root_loop_registry: Option<Arc<xylitol_plugin_sdk::LoopMiddlewareRegistry>>,
        next_seq: u64,
    ) -> Arc<Self> {
        let session_id = session_id.into();
        Arc::new(Self {
            journal: Mutex::new(EventJournal::with_default_capacity_and_seq(
                &session_id,
                next_seq,
            )),
            session_id,
            driver: SessionDriver::vacant(),
            subscribers: Mutex::new(HashMap::new()),
            observing: Mutex::new(HashSet::new()),
            linger_task: Mutex::new(None),
            eviction_gate: Mutex::new(()),
            gateway: Arc::new(ReverseRpcGateway::new()),
            in_process_downlink,
            next_conn: AtomicU64::new(1),
            resync_offered: AtomicBool::new(false),
            turn_inflight: AtomicBool::new(false),
            queued_wake_pending: AtomicBool::new(false),
            pending_runtime: PendingRuntimeSetting::new(),
            latest_tape: std::sync::Mutex::new(None),
            mcp_watch_started: AtomicBool::new(false),
            bash_run_cancel: std::sync::Mutex::new(None),
            idempotency: IdempotencyLedger::default(),
            workspaces: std::sync::Mutex::new(WorkspaceSet::default()),
            automation: Mutex::new(None),
            automation_task: Mutex::new(None),
            loop_registry: root_loop_registry.map(|registry| Arc::new(registry.derive())),
        })
    }

    pub fn turn_inflight_active(&self) -> bool {
        self.turn_inflight.load(Ordering::SeqCst)
    }

    pub async fn add_subscriber(&self, tx: MuxSink) -> u64 {
        let id = self.next_conn.fetch_add(1, Ordering::Relaxed);
        self.subscribers.lock().await.insert(id, tx);
        id
    }

    async fn flush_pending_runtime(&self) {
        let (model, thinking) = self.pending_runtime.take_all();
        if model.is_none() && thinking.is_none() {
            return;
        }
        let mut guard = self.driver.lock().await;
        let Some(driver) = guard.as_mut() else {
            return;
        };
        if let Some(id) = model.as_deref()
            && let Err(e) = driver.select_model(id).await
        {
            log::warn!(target: "xylitol::host", "flush pending model {id}: {e}");
        }
        if let Some(level) = thinking
            && let Err(e) = driver.set_thinking_level(level).await
        {
            log::warn!(target: "xylitol::host", "flush pending thinking: {e}");
        }
    }

    /// ~keep 测试接缝：供集成测试手动翻转 turn in-flight 标记以模拟并发窗口，非产品 API。
    /// ~keep 调用方：`tests/bdd/steps_server.rs` 与 `tests/occupancy/assembly_fixture_tests.rs`。
    /// ~keep 不得挂 `#[cfg(test)]`：调用方跨 crate，cfg 只在被测 crate 自身测试编译时激活。
    pub fn mark_run_inflight_for_test(&self, on: bool) {
        self.turn_inflight.store(on, Ordering::SeqCst);
    }

    /// ~keep 测试接缝：供集成测试手动触发 pending 运行时配置 flush，非产品 API。
    /// ~keep 调用方：`tests/occupancy/assembly_fixture_tests.rs`。
    /// ~keep 不得挂 `#[cfg(test)]`：调用方跨 crate，cfg 只在被测 crate 自身测试编译时激活。
    pub async fn flush_pending_runtime_for_test(&self) {
        self.flush_pending_runtime().await;
    }

    fn subscribed_payload(
        &self,
        seq: u64,
        inflight: bool,
        want_partial: bool,
    ) -> SessionSubscribedPayload {
        let partial = self.partial_tape(inflight, want_partial);
        SessionSubscribedPayload {
            session_id: self.session_id.clone(),
            seq,
            inflight,
            partial,
        }
    }

    fn partial_tape(&self, inflight: bool, want_partial: bool) -> Option<Value> {
        if !(want_partial && inflight) {
            return None;
        }
        self.latest_tape
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .and_then(|m| serde_json::to_value(m).ok())
    }

    fn resync_notification(&self) -> Notification {
        downlink_notification(
            SESSION_RESYNC_REQUIRED,
            SessionResyncRequiredPayload {
                session_id: self.session_id.clone(),
            },
        )
    }

    // @llmanspec:req:r1808#再同步恢复推进
    async fn replay_or_resync(
        &self,
        bound: &[u64],
        observe: bool,
        inflight: bool,
        last_seq: u64,
    ) -> RpcResult {
        let want_partial = inflight && last_seq > 0;
        let journal = self.journal.lock().await;
        let wrapped_gap = journal_wrapped_gap(&journal, last_seq);
        if wrapped_gap && !self.resync_offered.swap(true, Ordering::SeqCst) {
            drop(journal);
            self.broadcast(self.resync_notification()).await;
            return RpcResult::ok_value(self.subscribed_result(0, inflight, want_partial));
        }
        match journal.replay_from(last_seq) {
            None => {
                drop(journal);
                self.resync_offered.store(true, Ordering::SeqCst);
                self.broadcast(self.resync_notification()).await;
                RpcResult::ok_value(self.subscribed_result(0, inflight, want_partial))
            }
            Some(events) => {
                let seq = journal.max_seq();
                drop(journal);
                if !observe {
                    for (ev_seq, event) in events {
                        let msg = downlink_notification(
                            SESSION_EVENT,
                            SessionEventPayload {
                                session_id: self.session_id.clone(),
                                seq: ev_seq,
                                event,
                            },
                        );
                        for id in bound {
                            self.send_to(*id, &msg).await;
                        }
                    }
                }
                self.broadcast(downlink_notification(
                    SESSION_SUBSCRIBED,
                    self.subscribed_payload(seq, inflight, want_partial),
                ))
                .await;
                RpcResult::ok_value(self.subscribed_result(seq, inflight, want_partial))
            }
        }
    }

    fn subscribed_result(&self, seq: u64, inflight: bool, want_partial: bool) -> Value {
        serde_json::to_value(self.subscribed_payload(seq, inflight, want_partial))
            .unwrap_or(Value::Null)
    }

    fn observe_passes(note: &Notification) -> bool {
        if note.method != SESSION_EVENT {
            return true;
        }
        note.params
            .get("event")
            .and_then(|v| serde_json::from_value::<xylitol_protocol::Event>(v.clone()).ok())
            .map(|ev| matches!(ev, xylitol_protocol::Event::AgentEnd { .. }))
            .unwrap_or(true)
    }

    pub async fn observe<I: IntoIterator<Item = u64>>(&self, ids: I) {
        self.observing.lock().await.extend(ids);
    }

    pub async fn broadcast(&self, msg: Notification) {
        let _ = self.in_process_downlink.send(msg.clone());
        let observe_filter = !Self::observe_passes(&msg);
        let mut subs = self.subscribers.lock().await;
        let mut observing = self.observing.lock().await;
        let mut dead = Vec::new();
        let resync = self.resync_notification();
        for (id, tx) in subs.iter() {
            if observe_filter && observing.contains(id) {
                continue;
            }
            match tx.try_send(msg.clone()) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    if tx.try_send(resync.clone()).is_err() {
                        dead.push(*id);
                    }
                }
                Err(mpsc::error::TrySendError::Closed(_)) => dead.push(*id),
            }
        }
        for id in dead {
            subs.remove(&id);
            observing.remove(&id);
        }
    }

    async fn send_to(&self, id: u64, msg: &Notification) -> bool {
        let subs = self.subscribers.lock().await;
        match subs.get(&id) {
            Some(tx) => tx.send(msg.clone()).await.is_ok(),
            None => false,
        }
    }

    pub async fn append_and_push(&self, event: &XyEvent) {
        let Some(event) = self.prepare_event(event).await else {
            return;
        };
        let seq = {
            let mut j = self.journal.lock().await;
            j.append(event.clone())
        };
        self.broadcast(downlink_notification(
            SESSION_EVENT,
            SessionEventPayload {
                session_id: self.session_id.clone(),
                seq,
                event,
            },
        ))
        .await;
    }

    async fn prepare_event(&self, event: &XyEvent) -> Option<xylitol_protocol::Event> {
        if self.try_push_tape(event).await {
            return None;
        }
        self.clear_tape_on_agent_end(event);
        match xylitol_wire::event_to_wire(event) {
            Ok(event) => Some(event),
            Err(e) => {
                log::error!(target: "xylitol::host", "session event dropped: {e}");
                None
            }
        }
    }

    async fn try_push_tape(&self, event: &XyEvent) -> bool {
        if !is_tape_event(event) {
            return false;
        }
        self.push_tape(event).await;
        true
    }

    fn clear_tape_on_agent_end(&self, event: &XyEvent) {
        if matches!(event, XyEvent::AgentEnd { .. })
            && let Ok(mut g) = self.latest_tape.lock()
        {
            *g = None;
        }
    }

    async fn push_tape(&self, event: &XyEvent) {
        if let XyEvent::MessageUpdate { message, .. } = event
            && let Some(message) = message
            && let Ok(mut g) = self.latest_tape.lock()
        {
            *g = Some(message.clone());
        }
        let event = match xylitol_wire::event_to_wire(event) {
            Ok(event) => event,
            Err(e) => {
                log::error!(target: "xylitol::host", "session tape dropped: {e}");
                return;
            }
        };
        self.broadcast(downlink_notification(
            SESSION_EVENT,
            SessionEventPayload {
                session_id: self.session_id.clone(),
                seq: self.journal.lock().await.max_seq(),
                event,
            },
        ))
        .await;
    }

    pub async fn sync_model_downlink(&self) {
        let Some((provider, model_id)) = self.writer_model().await else {
            return;
        };
        self.broadcast(downlink_notification(
            SESSION_MODEL,
            SessionModelPayload {
                session_id: self.session_id.clone(),
                provider,
                model_id,
            },
        ))
        .await;
    }

    async fn writer_model(&self) -> Option<(String, String)> {
        let mut g = self.driver.lock().await;
        let d = g.as_mut()?;
        let id = d.current_model()?.id;
        let provider = d.model_provider(&id).unwrap_or_default();
        Some((provider, id))
    }

    pub async fn push_resources(&self, snap: LoadedResourcesSnapshot) {
        self.broadcast(downlink_notification(
            SESSION_RESOURCES,
            SessionResourcesPayload {
                session_id: self.session_id.clone(),
                snapshot: serde_json::to_value(&snap).unwrap_or(Value::Null),
            },
        ))
        .await;
    }

    pub async fn push_bash_output(&self, chunk: xylitol_plugin_sdk::BashChunk) {
        self.broadcast(downlink_notification(
            BASH_OUTPUT,
            BashOutputPayload {
                session_id: self.session_id.clone(),
                bash_id: chunk.bash_id,
                seq: chunk.seq,
                data: chunk.data,
            },
        ))
        .await;
    }

    pub fn ensure_mcp_resources_watch(self: &Arc<Self>) {
        if self.mcp_watch_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last: Option<LoadedResourcesSnapshot> = None;
            loop {
                let Some(slot) = weak.upgrade() else {
                    return;
                };
                let snap = {
                    let mut g = slot.driver.lock().await;
                    let Some(driver) = g.as_mut() else {
                        drop(g);
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        continue;
                    };
                    let _ = driver.poll_prepare_progress().await;
                    driver.loaded_resources_snapshot().await
                };
                if last.as_ref() != Some(&snap) {
                    log::debug!(
                        target: "xylitol::mcp_hub",
                        "resources watch push slot={} connected={} configured={} complete={}",
                        slot.session_id,
                        snap.mcp_connected.len(),
                        snap.mcp_configured,
                        snap.mcp_bootstrap_complete
                    );
                    last = Some(snap.clone());
                    slot.push_resources(snap).await;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        });
    }

    pub async fn request_question(
        &self,
        call_id: String,
        questions: serde_json::Value,
    ) -> tokio::sync::oneshot::Receiver<ReverseRpcResult> {
        let rx = self.gateway.register(call_id.clone());
        let payload = serde_json::to_value(QuestionRequestedPayload { call_id, questions })
            .unwrap_or(Value::Null);
        self.broadcast(Notification {
            method: QUESTION_REQUESTED.into(),
            params: payload,
        })
        .await;
        rx
    }
}

fn slot_ask_gateway(slot: Arc<SessionSlot>) -> Arc<SlotAskGateway> {
    Arc::new(SlotAskGateway { slot })
}

pub fn ask_gateway(slot: Arc<SessionSlot>) -> Arc<dyn AskUserGateway> {
    slot_ask_gateway(slot)
}

struct SlotAskGateway {
    slot: Arc<SessionSlot>,
}

#[async_trait::async_trait]
impl AskUserGateway for SlotAskGateway {
    async fn prompt(&self, args: AskArgs) -> Result<String, XyToolError> {
        let rpc_id = uuid::Uuid::new_v4().to_string();
        let questions = serde_json::to_value(&args.questions).unwrap_or(Value::Null);
        let rx = self.slot.request_question(rpc_id.clone(), questions).await;
        match timeout(crate::occupancy::ws::REVERSE_RPC_TIMEOUT, rx).await {
            Ok(Ok(ReverseRpcResult::Answered(s))) => Ok(s),
            Ok(Ok(ReverseRpcResult::Expired)) => Err(XyToolError::Timeout(
                crate::occupancy::ws::REVERSE_RPC_TIMEOUT,
            )),
            Ok(Err(_)) | Err(_) => {
                self.slot.gateway.remove(&rpc_id);
                Err(XyToolError::Timeout(
                    crate::occupancy::ws::REVERSE_RPC_TIMEOUT,
                ))
            }
        }
    }
}

#[async_trait::async_trait]
impl McpElicitationGateway for SlotAskGateway {
    async fn elicit(&self, request: McpElicitationRequest) -> McpElicitationResponse {
        let questions = elicitation_questions(&request.schema, &request.message);
        let rpc_id = uuid::Uuid::new_v4().to_string();
        let questions_value = serde_json::to_value(&questions).unwrap_or(Value::Null);
        let rx = self
            .slot
            .request_question(rpc_id.clone(), questions_value)
            .await;
        let json = match timeout(std::time::Duration::from_secs(300), rx).await {
            Ok(Ok(ReverseRpcResult::Answered(s))) => s,
            Ok(Ok(ReverseRpcResult::Expired)) => String::new(),
            Ok(Err(_)) | Err(_) => {
                self.slot.gateway.remove(&rpc_id);
                String::new()
            }
        };
        if json.is_empty() {
            return McpElicitationResponse {
                action: McpElicitationAction::Decline,
                content: None,
            };
        }
        parse_elicitation_response(&json, &request.schema)
    }
}

fn elicitation_questions(schema: &Value, message: &str) -> Vec<AskQuestionArg> {
    let mut questions = vec![AskQuestionArg {
        id: "action".into(),
        prompt: message.to_string(),
        label: Some("Elicitation".into()),
        mode: AskModeArg::Single,
        options: vec![
            AskOptionArg {
                value: "accept".into(),
                label: "Accept".into(),
                description: None,
                recommended: true,
            },
            AskOptionArg {
                value: "decline".into(),
                label: "Decline".into(),
                description: None,
                recommended: false,
            },
            AskOptionArg {
                value: "cancel".into(),
                label: "Cancel".into(),
                description: None,
                recommended: false,
            },
        ],
        allow_other: false,
    }];
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return questions;
    };
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    for (name, spec) in properties {
        let Some(spec) = spec.as_object() else {
            continue;
        };
        let kind = spec.get("type").and_then(Value::as_str).unwrap_or("string");
        let mut options = Vec::new();
        if let Some(values) = spec.get("enum").and_then(Value::as_array) {
            for value in values.iter().filter_map(Value::as_str) {
                options.push(AskOptionArg {
                    value: value.to_string(),
                    label: value.to_string(),
                    description: None,
                    recommended: false,
                });
            }
        } else if kind == "boolean" {
            options.push(AskOptionArg {
                value: "true".into(),
                label: "true".into(),
                description: None,
                recommended: false,
            });
            options.push(AskOptionArg {
                value: "false".into(),
                label: "false".into(),
                description: None,
                recommended: false,
            });
        }
        let description = spec
            .get("description")
            .and_then(Value::as_str)
            .or_else(|| spec.get("title").and_then(Value::as_str))
            .unwrap_or("");
        let marker = if required.contains(&name.as_str()) {
            "required"
        } else {
            "optional"
        };
        let label = format!("{name} ({kind}, {marker})");
        questions.push(AskQuestionArg {
            id: name.clone(),
            prompt: if description.is_empty() {
                label.clone()
            } else {
                format!("{description} [{label}]")
            },
            label: Some(label),
            mode: AskModeArg::Single,
            options,
            allow_other: true,
        });
    }
    questions
}

fn parse_elicitation_response(json: &str, schema: &Value) -> McpElicitationResponse {
    let value: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let status = value
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("skipped");
    if status != "answered" {
        return McpElicitationResponse {
            action: McpElicitationAction::Decline,
            content: None,
        };
    }
    let answers = value
        .get("answers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let answer_for = |id: &str| -> Option<String> {
        answers
            .iter()
            .find(|answer| answer.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|answer| answer.get("values").and_then(Value::as_array))
            .and_then(|values| values.first())
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let action = answer_for("action")
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default();
    match action.as_str() {
        "accept" => {
            let mut content = serde_json::Map::new();
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                for (name, spec) in properties {
                    let Some(raw) = answer_for(name) else {
                        continue;
                    };
                    if raw.is_empty() {
                        continue;
                    }
                    let kind = spec.get("type").and_then(Value::as_str).unwrap_or("string");
                    let value = match kind {
                        "boolean" => Value::Bool(raw.eq_ignore_ascii_case("true")),
                        "integer" => raw
                            .parse::<i64>()
                            .map(|number| Value::Number(number.into()))
                            .unwrap_or(Value::String(raw)),
                        "number" => raw
                            .parse::<f64>()
                            .ok()
                            .and_then(serde_json::Number::from_f64)
                            .map(Value::Number)
                            .unwrap_or(Value::String(raw)),
                        _ => Value::String(raw),
                    };
                    content.insert(name.clone(), value);
                }
            }
            McpElicitationResponse {
                action: McpElicitationAction::Accept,
                content: Some(Value::Object(content)),
            }
        }
        "cancel" => McpElicitationResponse {
            action: McpElicitationAction::Cancel,
            content: None,
        },
        _ => McpElicitationResponse {
            action: McpElicitationAction::Decline,
            content: None,
        },
    }
}

#[async_trait::async_trait]
impl OccupiedHost for HostState {
    fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Relaxed)
    }

    fn mark_shutting_down(&self) {
        self.shutting_down.store(true, Ordering::Relaxed);
    }

    async fn register_unbound_mux(&self, tx: MuxSink) -> u64 {
        HostState::register_unbound_mux(self, tx).await
    }

    async fn dispatch_text(self: Arc<Self>, body: &[u8], mux_id: Option<u64>) -> Reply {
        envelope::dispatch_text(&self, body, mux_id).await
    }

    async fn prune_mux(self: Arc<Self>, mux_id: u64, clean_close: bool) {
        prune_mux_and_maybe_release(&self, mux_id, clean_close).await;
    }
}

pub fn is_writer_method(method: &str) -> bool {
    xylitol_protocol::registry::lookup(method)
        .is_some_and(|e| e.auth == xylitol_protocol::registry::Auth::Writer)
}

fn de_any_as_str<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Value::deserialize(deserializer)?
        .as_str()
        .map(str::to_owned))
}

fn de_any_as_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Value::deserialize(deserializer)?.as_u64())
}

fn de_contexts<'de, D>(deserializer: D) -> Result<Vec<McpResourceContext>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn de_present_value<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Value::deserialize(deserializer)?))
}

#[derive(Default, Deserialize)]
struct SubscribePayload {
    #[serde(default, deserialize_with = "de_any_as_u64")]
    last_seq: Option<u64>,
}

#[derive(Default, Deserialize)]
struct PromptPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    message: Option<String>,
    #[serde(default, deserialize_with = "de_contexts")]
    contexts: Vec<McpResourceContext>,
    #[serde(default, deserialize_with = "de_any_as_str")]
    model_id: Option<String>,
    #[serde(default, deserialize_with = "de_any_as_str")]
    thinking_level: Option<String>,
}

#[derive(Default, Deserialize)]
struct McpResourceReadPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    server: Option<String>,
    #[serde(default, deserialize_with = "de_any_as_str")]
    uri: Option<String>,
}

#[derive(Default, Deserialize)]
struct McpPromptGetPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    server: Option<String>,
    #[serde(default, deserialize_with = "de_any_as_str")]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<Value>,
}

#[derive(Default, Deserialize)]
struct McpOAuthStartPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    server: Option<String>,
}

#[derive(Default, Deserialize)]
struct McpOAuthCancelPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    flow_id: Option<String>,
}

#[derive(Default, Deserialize)]
struct McpOAuthStatusPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    flow_id: Option<String>,
}

#[derive(Default, Deserialize)]
struct PersistTrustPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    mode: Option<String>,
}

#[derive(Default, Deserialize)]
struct SetModelPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    model_id: Option<String>,
}

#[derive(Default, Deserialize)]
struct SetThinkingLevelPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    level: Option<String>,
}

#[derive(Default, Deserialize)]
struct StageExportImportPayload {
    #[serde(default, deserialize_with = "de_present_value")]
    output_path: Option<Value>,
    #[serde(default, deserialize_with = "de_present_value")]
    input_path: Option<Value>,
    #[serde(default, deserialize_with = "de_present_value")]
    content: Option<Value>,
}

#[derive(Default, Deserialize)]
struct SessionIdPayload {
    #[serde(default, deserialize_with = "de_any_as_str")]
    session_id: Option<String>,
}

fn de_workspaces<'de, D>(deserializer: D) -> Result<Vec<PathBuf>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    let paths = value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|raw| !raw.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    Ok(paths)
}

#[derive(Default, Deserialize)]
struct WorkspacesPayload {
    #[serde(default, deserialize_with = "de_workspaces")]
    workspaces: Vec<PathBuf>,
    #[serde(default, deserialize_with = "de_any_as_str")]
    cwd: Option<String>,
}

fn parse_workspaces(payload: &Value) -> (Option<PathBuf>, Vec<PathBuf>) {
    let parsed = serde_json::from_value::<WorkspacesPayload>(payload.clone()).unwrap_or_default();
    let mut paths = parsed.workspaces;
    if paths.is_empty()
        && let Some(cwd) = parsed
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|raw| !raw.is_empty())
    {
        paths.push(PathBuf::from(cwd));
    }
    let primary = paths.first().cloned();
    let additional = paths.into_iter().skip(1).collect();
    (primary, additional)
}

fn workspace_from_payload(host: &HostState, payload: &Value) -> PathBuf {
    parse_workspaces(payload)
        .0
        .unwrap_or_else(|| host.reload.cwd.clone())
}

fn session_workspace(host: &HostState, slot: &SessionSlot, payload: &Value) -> PathBuf {
    if let Ok(guard) = slot.workspaces.lock()
        && !guard.primary.as_os_str().is_empty()
    {
        return guard.primary.clone();
    }
    workspace_from_payload(host, payload)
}

async fn session_primary_workspace(host: &HostState, session_id: &str) -> Option<PathBuf> {
    let entries = host.ports.store.load_entries(session_id).await.ok()?;
    entries.into_iter().find_map(|entry| match entry {
        SessionEntry::Header(header) if !header.cwd.trim().is_empty() => {
            Some(PathBuf::from(header.cwd))
        }
        _ => None,
    })
}

async fn resolve_workspace_set(
    host: &HostState,
    session_id: &str,
    payload: &Value,
) -> WorkspaceSet {
    let (client_primary, client_additional) = parse_workspaces(payload);
    let primary = session_primary_workspace(host, session_id)
        .await
        .or(client_primary)
        .unwrap_or_else(|| host.reload.cwd.clone());
    let mut raw = read_profile_workspaces_at(&primary);
    raw.extend(
        client_additional
            .iter()
            .map(|path| path.to_string_lossy().into_owned()),
    );
    let mut seen = HashSet::new();
    let additional: Vec<PathBuf> = normalize_workspaces(raw, &primary)
        .into_iter()
        .filter(|value| {
            if !seen.insert(value.clone()) {
                return false;
            }
            if project_trusted_for(host, Path::new(value)) {
                true
            } else {
                log::warn!(
                    target: "xylitol::host",
                    "additional workspace skipped (untrusted): {}",
                    value
                );
                false
            }
        })
        .map(PathBuf::from)
        .collect();
    WorkspaceSet {
        primary,
        additional,
    }
}

fn workspace_set_strings(slot: &SessionSlot, primary: &Path) -> Vec<String> {
    let mut out = vec![primary.to_string_lossy().into_owned()];
    let set = slot
        .workspaces
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for path in &set.additional {
        let value = path.to_string_lossy().into_owned();
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

async fn dispatch_set_workspaces(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    payload: &Value,
) -> RpcResult {
    let cmd = match parse_command(METHOD_SET_WORKSPACES, payload) {
        Ok(cmd) => cmd,
        Err(e) => return RpcResult::error("invalid_input", e),
    };
    let Command::SetWorkspaces { workspaces } = cmd else {
        return RpcResult::error("invalid_input", "expected set_workspaces");
    };
    let primary = {
        let set = slot
            .workspaces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if set.primary.as_os_str().is_empty() {
            host.reload.cwd.clone()
        } else {
            set.primary.clone()
        }
    };
    let mut effective = read_profile_workspaces_at(&primary);
    effective.extend(normalize_workspaces(workspaces, &primary));
    let mut seen = HashSet::new();
    effective.retain(|value| seen.insert(value.clone()));
    let mut accepted = Vec::new();
    for value in effective {
        if project_trusted_for(host, Path::new(&value)) {
            accepted.push(value);
        } else {
            log::warn!(
                target: "xylitol::host",
                "set_workspaces skipped (untrusted): {value}"
            );
        }
    }
    {
        let mut set = slot
            .workspaces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set.primary = primary.clone();
        set.additional = accepted.iter().map(PathBuf::from).collect();
    }
    let mut all = vec![primary.to_string_lossy().into_owned()];
    all.extend(accepted);
    let mut guard = slot.driver.lock().await;
    if let Some(driver) = guard.as_mut() {
        driver.set_workspaces(all.clone()).await;
    }
    RpcResult::ok_value(json!({ "workspaces": all }))
}

async fn dispatch_config_workspaces(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    payload: &Value,
) -> RpcResult {
    let cmd = match parse_command(METHOD_CONFIG_WORKSPACES, payload) {
        Ok(cmd) => cmd,
        Err(e) => return RpcResult::error("invalid_input", e),
    };
    let Command::ConfigWorkspaces { workspaces } = cmd else {
        return RpcResult::error("invalid_input", "expected config_workspaces");
    };
    let primary = {
        let set = slot
            .workspaces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if set.primary.as_os_str().is_empty() {
            host.reload.cwd.clone()
        } else {
            set.primary.clone()
        }
    };
    match workspaces {
        None => RpcResult::ok_value(json!({
            "workspaces": read_profile_workspaces_at(&primary)
        })),
        Some(raw) => {
            let normalized = normalize_workspaces(raw, &primary);
            let global: Vec<String> = global_config_dir()
                .map(|dir| {
                    let base = dirs::home_dir().unwrap_or_else(|| dir.clone());
                    read_workspaces_file(&config_file_in(&dir), &base)
                })
                .unwrap_or_default();
            let project: Vec<String> = normalized
                .into_iter()
                .filter(|value| !global.contains(value))
                .collect();
            if let Err(e) = write_project_workspaces_at(&primary, &host.reload.cwd, &project) {
                return RpcResult::error("invalid_input", e);
            }
            RpcResult::ok_value(json!({
                "workspaces": read_profile_workspaces_at(&primary)
            }))
        }
    }
}

fn same_workspace(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => a == b,
    }
}

fn project_trusted_for(host: &HostState, workspace: &Path) -> bool {
    let mgr = xylitol_runtime::trust::TrustManager::with_audit(
        &host.reload.agent_dir,
        host.reload.trust_audit.clone(),
    );
    let cwd = workspace.to_string_lossy();
    let audit = xylitol_runtime::TrustAuditContext::new(
        xylitol_runtime::TrustActor::Host,
        xylitol_runtime::TrustSource::Resume,
    );
    match mgr.recheck(&cwd, &audit) {
        Some(decision) => decision,
        None if same_workspace(workspace, &host.reload.cwd) => host.reload.project_trusted,
        None => {
            xylitol_runtime::trust::resolve_project_trusted(
                &mgr,
                &cwd,
                None,
                xylitol_runtime::trust::DefaultProjectTrust::default(),
                false,
                &audit,
                |_| None,
            )
            .trusted
        }
    }
}

pub async fn materialize_writer_at(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    workspace: &Path,
) -> Result<(), XyDriverError> {
    let mut guard = slot.driver.lock().await;
    let workspaces = workspace_set_strings(slot, workspace);
    if let Some(driver) = guard.as_mut() {
        driver.set_workspaces(workspaces).await;
        drop(guard);
        slot.ensure_mcp_resources_watch();
        start_automation_if_needed(host, slot).await;
        return Ok(());
    }
    let mut driver = host.factory.new_driver_at(workspace);
    driver.set_workspaces(workspaces).await;
    if let Some(registry) = slot.loop_registry.clone() {
        driver.set_loop_middleware_scoped(Some(registry), xylitol_plugin_sdk::LoopScope::Session);
    }
    let _ = project_trusted_for(host, workspace);
    driver.bind_session(&slot.session_id).await?;
    let ask_gateway = slot_ask_gateway(slot.clone());
    driver.install_ask_tool(ask_gateway.clone());
    xylitol_plugin_sdk::mcp::set_mcp_elicitation_gateway(ask_gateway);
    xylitol_plugin_sdk::mcp::set_mcp_oauth_gateway(Arc::new(HostOAuthGateway::with_slot(
        slot.clone(),
    )));
    driver.begin_session_prepare().await;
    restore_default_model(host, driver.as_mut()).await;
    *guard = Some(driver);
    drop(guard);
    slot.ensure_mcp_resources_watch();
    start_automation_if_needed(host, slot).await;
    Ok(())
}

async fn restore_default_model(host: &HostState, driver: &mut dyn OccupancyEngine) {
    let Some(id) = host.factory.default_model_id() else {
        return;
    };
    if let Err(e) = driver.restore_model(&id).await {
        log::warn!(
            target: "xylitol::host",
            "writer default model restore failed id={id}: {e}"
        );
    }
}

async fn start_automation_if_needed(host: &Arc<HostState>, slot: &Arc<SessionSlot>) {
    let mut task = slot.automation_task.lock().await;
    if task.is_some() {
        return;
    }
    let engine = Arc::new(Mutex::new(AutomationEngine::new(
        host.ports.store.clone(),
        slot.session_id.clone(),
    )));
    *slot.automation.lock().await = Some(engine.clone());
    let slot_for_task = slot.clone();
    let host_for_task = host.clone();
    let handle = tokio::spawn(async move {
        automation_loop(host_for_task, slot_for_task, engine).await;
    });
    *task = Some(handle);
}

async fn automation_loop(
    host: Arc<HostState>,
    slot: Arc<SessionSlot>,
    engine: Arc<Mutex<AutomationEngine>>,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    loop {
        interval.tick().await;
        let busy = slot.turn_inflight_active();
        let permission_required = HostState::live_subscriber_count(&slot).await == 0;
        let actions = {
            let mut guard = engine.lock().await;
            match guard.admit(Local::now(), busy, permission_required).await {
                Ok(actions) => actions,
                Err(error) => {
                    log::warn!(
                        target: "xylitol::host",
                        "automation admit failed session={} error={error}",
                        slot.session_id
                    );
                    Vec::new()
                }
            }
        };
        for action in actions {
            if let AutomationAction::Run {
                trigger_id, prompt, ..
            } = action
            {
                run_automation(&host, &slot, &engine, &trigger_id, &prompt).await;
            }
        }
    }
}

const QUEUED_WAKE_POLL_TICK: Duration = Duration::from_millis(50);
const QUEUE_ENQUEUE_LOCK_WAIT: Duration = Duration::from_millis(50);
const QUEUED_WAKE_POLL_MAX_TICKS: usize = 2400;

fn schedule_queued_run(host: &Arc<HostState>, slot: &Arc<SessionSlot>) {
    if slot.queued_wake_pending.swap(true, Ordering::SeqCst) {
        log::debug!(
            target: "xylitol::host",
            "queued wake already pending session={}",
            slot.session_id
        );
        return;
    }
    let host = host.clone();
    let slot = slot.clone();
    tokio::spawn(async move {
        let frozen = wait_tools_frozen(&slot).await;
        slot.queued_wake_pending.store(false, Ordering::SeqCst);
        if frozen && !start_queued_run(&host, &slot).await {
            let (has_follow_up, inflight) = {
                let mut g = slot.driver.lock().await;
                (
                    g.as_mut().is_some_and(|d| {
                        d.queue_items()
                            .iter()
                            .any(|i| i.kind == xylitol_plugin_sdk::session::QueueItemKind::FollowUp)
                    }),
                    slot.turn_inflight_active(),
                )
            };
            log::debug!(
                target: "xylitol::host",
                "queued wake deferred session={} inflight={inflight} head={has_follow_up}",
                slot.session_id
            );
            if has_follow_up && inflight {
                schedule_queued_run(&host, &slot);
            }
        }
    });
}

async fn wait_tools_frozen(slot: &Arc<SessionSlot>) -> bool {
    for _ in 0..QUEUED_WAKE_POLL_MAX_TICKS {
        let (frozen, has_follow_up) = {
            let (frozen_now, has_follow_up) = {
                let mut g = slot.driver.lock().await;
                let Some(driver) = g.as_mut() else {
                    return false;
                };
                (
                    driver.is_tools_frozen(),
                    driver.queue_items().iter().any(|item| {
                        item.kind == xylitol_plugin_sdk::session::QueueItemKind::FollowUp
                    }),
                )
            };
            if frozen_now {
                return true;
            }
            if !has_follow_up {
                return false;
            }
            if slot.turn_inflight_active() {
                tokio::time::sleep(QUEUED_WAKE_POLL_TICK).await;
                continue;
            }
            let mut g = slot.driver.lock().await;
            let Some(driver) = g.as_mut() else {
                return false;
            };
            let _ = driver.poll_tool_gate().await;
            (
                driver.is_tools_frozen(),
                driver
                    .queue_items()
                    .iter()
                    .any(|item| item.kind == xylitol_plugin_sdk::session::QueueItemKind::FollowUp),
            )
        };
        if frozen {
            return true;
        }
        if !has_follow_up {
            return false;
        }
        tokio::time::sleep(QUEUED_WAKE_POLL_TICK).await;
    }
    false
}

async fn start_queued_run(host: &Arc<HostState>, slot: &Arc<SessionSlot>) -> bool {
    let Some(guard) = RunInflightGuard::try_acquire(slot) else {
        log::info!(
            target: "xylitol::host",
            "queued run skipped: turn in flight session={}",
            slot.session_id
        );
        return false;
    };
    let stream = {
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            log::info!(
                target: "xylitol::host",
                "queued run skipped: no writer engine session={}",
                slot.session_id
            );
            return false;
        };
        let has_head = driver
            .queue_items()
            .iter()
            .any(|item| item.kind == xylitol_plugin_sdk::session::QueueItemKind::FollowUp);
        if !has_head {
            return false;
        }
        log::info!(
            target: "xylitol::host",
            "queued run starting session={} inflight={}",
            slot.session_id,
            slot.turn_inflight_active()
        );
        driver.run_queued().await
    };
    let slot_push = slot.clone();
    let host_push = host.clone();
    tokio::spawn(async move {
        let mut stream = stream;
        while let Some(event) = stream.next().await {
            slot_push.append_and_push(&event).await;
        }
        drop(guard);
        slot_push.flush_pending_runtime().await;
        schedule_queued_run(&host_push, &slot_push);
        on_prompt_finished(&host_push, &slot_push).await;
    });
    true
}

async fn run_automation(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    engine: &Arc<Mutex<AutomationEngine>>,
    trigger_id: &str,
    prompt: &str,
) {
    let Some(guard) = RunInflightGuard::try_acquire(slot) else {
        return;
    };
    let stream = {
        let mut guard = slot.driver.lock().await;
        let Some(driver) = guard.as_mut() else {
            return;
        };
        driver.run_with_context(prompt, Vec::new()).await
    };
    let mut stream = stream;
    let mut outcome = RunOutcome::Success;
    while let Some(event) = stream.next().await {
        if matches!(event, XyEvent::Error(_)) {
            outcome = RunOutcome::Failed;
        }
        slot.append_and_push(&event).await;
    }
    drop(guard);
    slot.flush_pending_runtime().await;
    schedule_queued_run(host, slot);
    if let Err(error) = engine
        .lock()
        .await
        .finish(trigger_id, outcome, Local::now())
        .await
    {
        log::warn!(
            target: "xylitol::host",
            "automation finish failed session={} error={error}",
            slot.session_id
        );
    }
}

fn new_reader_driver(host: &HostState) -> Box<dyn OccupancyEngine> {
    host.factory.new_driver()
}

async fn materialize_reader(
    host: &HostState,
    session_id: &str,
) -> Result<Box<dyn OccupancyEngine>, XyDriverError> {
    let mut driver = new_reader_driver(host);
    driver.switch_session(session_id).await?;
    Ok(driver)
}

async fn defer_runtime_setting(slot: &SessionSlot, method: &str, payload: &Value) -> RpcResult {
    let mut g = slot.driver.lock().await;
    let Some(driver) = g.as_mut() else {
        return RpcResult::error("unavailable", "no writer engine");
    };
    match method {
        "set_model" => {
            let id = serde_json::from_value::<SetModelPayload>(payload.clone())
                .unwrap_or_default()
                .model_id
                .unwrap_or_default();
            let Some(model) = driver.available_models().into_iter().find(|m| m.id == id) else {
                return RpcResult::error("not_found", format!("model not found: {id}"));
            };
            drop(g);
            slot.pending_runtime.set_model(model.id.clone());
            RpcResult::ok_value(model_data(&model))
        }
        "cycle_model" => {
            let list = driver.available_models();
            if list.is_empty() {
                return RpcResult::error("not_found", "no models available");
            }
            let current = driver.current_model().map(|m| m.id);
            let idx = current
                .as_ref()
                .and_then(|cur| list.iter().position(|m| m.id == *cur))
                .unwrap_or(0);
            let model = list[(idx + 1) % list.len()].clone();
            drop(g);
            slot.pending_runtime.set_model(model.id.clone());
            RpcResult::ok_value(model_data(&model))
        }
        "set_thinking_level" => {
            let level = serde_json::from_value::<SetThinkingLevelPayload>(payload.clone())
                .unwrap_or_default()
                .level
                .unwrap_or_default();
            drop(g);
            if level.trim().is_empty() {
                return RpcResult::error("invalid_input", "empty thinking level");
            }
            slot.pending_runtime.set_thinking(level.clone());
            RpcResult::ok_value(json!({ "thinking_level": level }))
        }
        _ => RpcResult::error(
            "unregistered_method",
            format!("unregistered method {method}"),
        ),
    }
}

fn model_data(m: &ModelInfo) -> Value {
    json!({
        "id": m.id,
        "display_name": m.display_name,
        "thinking": m.thinking,
        "thinking_levels": m.thinking_levels,
        "context_window": m.context_window,
    })
}

fn rpc_err(e: XyDriverError) -> RpcResult {
    RpcResult::error(stable_business_code(e.kind()), e.to_string())
}

async fn dispatch_generate_session_name(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    payload: &Value,
    workspace: &Path,
) -> RpcResult {
    if let Err(e) = ensure_write_occupancy(host, slot, workspace).await {
        return *e;
    }
    let force = payload
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let prep = {
        let mut guard = slot.driver.lock().await;
        let Some(driver) = guard.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        driver.prepare_stage_name(force).await
    };
    let job = match prep {
        Ok(xylitol_runtime::agent::capabilities::StageNamePrep::Ready(name)) => {
            return RpcResult::ok_value(json!({ "name": name }));
        }
        Ok(xylitol_runtime::agent::capabilities::StageNamePrep::Model(job)) => job,
        Err(error) => return rpc_err(error),
    };
    let commit = xylitol_runtime::agent::capabilities::execute_stage_name_job(*job).await;
    let stored = {
        let mut guard = slot.driver.lock().await;
        let Some(driver) = guard.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        driver.commit_stage_name(commit).await
    };
    match stored {
        Ok(name) => RpcResult::ok_value(json!({ "name": name })),
        Err(error) => rpc_err(error),
    }
}

fn stable_business_code(kind: &str) -> String {
    let mut code = String::with_capacity(kind.len() + 4);
    for (i, ch) in kind.char_indices() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                code.push('_');
            }
            code.push(ch.to_ascii_lowercase());
        } else {
            code.push(ch);
        }
    }
    code
}

fn occupancy_err(err: XySessionStoreError) -> RpcResult {
    match err {
        XySessionStoreError::WriteHeld { session_id } => RpcResult::error(
            "session_write_held",
            format!("session {session_id} is being written by another process"),
        ),
        other => rpc_err(XyDriverError::from(other)),
    }
}

async fn ensure_write_occupancy(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    workspace: &Path,
) -> Result<(), Box<RpcResult>> {
    HostState::cancel_write_linger(slot).await;
    if let Err(e) = host.ports.store.try_acquire_write_lock(&slot.session_id) {
        return Err(Box::new(occupancy_err(e)));
    }
    materialize_writer_at(host, slot, workspace)
        .await
        .map_err(|e| Box::new(rpc_err(e)))?;
    Ok(())
}

pub fn is_tape_event(event: &XyEvent) -> bool {
    matches!(
        event,
        XyEvent::TextDelta(_)
            | XyEvent::ThinkingDelta(_)
            | XyEvent::MessageUpdate { .. }
            | XyEvent::ToolExecutionUpdate { .. }
    )
}

pub async fn prune_mux_and_maybe_release(host: &Arc<HostState>, mux_id: u64, clean: bool) {
    host.unbound_mux
        .lock()
        .await
        .retain(|(id, _)| *id != mux_id);
    let slots: Vec<Arc<SessionSlot>> = host.sessions.read().await.values().cloned().collect();
    for slot in slots {
        let removed = slot.subscribers.lock().await.remove(&mux_id).is_some();
        if !removed {
            continue;
        }
        slot.observing.lock().await.remove(&mux_id);
        if HostState::live_subscriber_count(&slot).await == 0 {
            on_last_subscriber_gone(host, &slot, clean).await;
        }
    }
}

async fn on_last_subscriber_gone(host: &Arc<HostState>, slot: &Arc<SessionSlot>, clean: bool) {
    if slot.turn_inflight_active() {
        return;
    }
    HostState::cancel_write_linger(slot).await;
    let linger = host.linger_duration();
    if clean || linger.is_zero() {
        release_and_evict(host, slot).await;
        return;
    }
    schedule_linger_eviction(host, slot, linger).await;
}

async fn release_and_evict(host: &Arc<HostState>, slot: &Arc<SessionSlot>) {
    let _gate = slot.eviction_gate.lock().await;
    release_write_lock_and_evict(host, slot).await;
}

async fn linger_evict_if_idle(host: Arc<HostState>, slot: Arc<SessionSlot>) {
    let _gate = slot.eviction_gate.lock().await;
    if slot.turn_inflight_active() {
        return;
    }
    if HostState::live_subscriber_count(&slot).await > 0 {
        return;
    }
    release_write_lock_and_evict(&host, &slot).await;
}

async fn release_write_lock_and_evict(host: &HostState, slot: &Arc<SessionSlot>) {
    host.ports.store.release_write_lock(&slot.session_id);
    host.evict_slot(slot).await;
}

async fn gated_subscribe(
    host: &Arc<HostState>,
    slot: Arc<SessionSlot>,
    session_id: &str,
    last_seq: u64,
    mux_id: Option<u64>,
    workspace_set: WorkspaceSet,
) -> RpcResult {
    let _gate = slot.eviction_gate.lock().await;
    let same = host
        .existing_slot(session_id)
        .await
        .is_some_and(|current| Arc::ptr_eq(&current, &slot));
    let slot = if same {
        slot.clone()
    } else {
        host.slot(session_id).await
    };
    HostState::cancel_write_linger(&slot).await;
    if let Err(e) = host.ports.store.try_acquire_write_lock(session_id)
        && matches!(e, XySessionStoreError::WriteHeld { .. })
    {
        return occupancy_err(e);
    }
    if let Ok(mut guard) = slot.workspaces.lock() {
        *guard = workspace_set.clone();
    }
    if let Err(e) = materialize_writer_at(host, &slot, &workspace_set.primary).await {
        log::warn!(
            target: "xylitol::host",
            "subscribe materialize_writer failed: {e}"
        );
    }
    host.bind_mux_to_session(&slot, last_seq, mux_id).await
}

async fn schedule_linger_eviction(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    linger: Duration,
) {
    let host = host.clone();
    let slot_wait = slot.clone();
    let task = tokio::spawn(async move {
        tokio::time::sleep(linger).await;
        linger_evict_if_idle(host, slot_wait).await;
    });
    *slot.linger_task.lock().await = Some(task);
}

async fn on_prompt_finished(host: &Arc<HostState>, slot: &Arc<SessionSlot>) {
    if HostState::live_subscriber_count(slot).await == 0 {
        on_last_subscriber_gone(host, slot, false).await;
    }
}

pub async fn handle_unary(
    host: &Arc<HostState>,
    rpc_id: Option<&str>,
    method: &str,
    payload: Value,
    mux_id: Option<u64>,
) -> RpcResult {
    if method == METHOD_HOST_DESCRIBE {
        return RpcResult::ok_value(describe_value());
    }
    if !is_unary_method(method) {
        return RpcResult::error(
            "unregistered_method",
            format!("unregistered method {method}"),
        );
    }

    if method == METHOD_SESSION_DETACH {
        let session_id = host.session_id_from_payload(&payload);
        if session_id.is_empty() {
            return RpcResult::error("invalid_input", "session_detach requires session_id");
        }
        let Some(slot) = host.existing_slot(&session_id).await else {
            return RpcResult::ok_value(json!({ "detached": true }));
        };
        if slot.turn_inflight_active() {
            return RpcResult::ok_value(json!({
                "detached": false,
                "reason": "session busy"
            }));
        }
        if HostState::live_subscriber_count(&slot).await > 1 {
            return RpcResult::ok_value(json!({
                "detached": false,
                "reason": "other clients attached"
            }));
        }
        host.factory.release_session(&session_id);
        return RpcResult::ok_value(json!({ "detached": true }));
    }
    if method == METHOD_RELOAD {
        return match host.reload_resources().await {
            Ok(report) => RpcResult::ok_value(serde_json::to_value(report).unwrap_or(Value::Null)),
            Err(e) => rpc_err(e),
        };
    }
    if method == METHOD_LOADED_RESOURCES {
        let session_id = host.session_id_from_payload(&payload);
        let snapshot = host.loaded_resources_snapshot_for(&session_id).await;
        return RpcResult::ok_value(serde_json::to_value(snapshot).unwrap_or(Value::Null));
    }
    if method == METHOD_ABORT {
        let abort_session = host.session_id_from_payload(&payload);
        if let Some(slot) = host.existing_slot(&abort_session).await
            && let Some(cancel) = slot.bash_run_cancel.lock().ok().and_then(|c| c.clone())
        {
            cancel.cancel();
            return RpcResult::ok_value(json!({ "cancelled": true }));
        }
        if host.abort_reload().await {
            return RpcResult::ok_value(json!({ "cancelled": true }));
        }
    }

    let session_id = if method == METHOD_SUBSCRIBE {
        serde_json::from_value::<SessionIdPayload>(payload.clone())
            .unwrap_or_default()
            .session_id
            .unwrap_or_default()
    } else {
        host.session_id_from_payload(&payload)
    };
    let slot = host.slot(&session_id).await;
    let workspace = session_workspace(host, &slot, &payload);

    let reservation = match slot.idempotency.admit(rpc_id, method, &payload).await {
        Admission::Proceed(reservation) => reservation,
        Admission::Replay(result) => return result,
        Admission::Conflict => return conflict_result(),
    };

    let result = dispatch_session_unary(
        host,
        &slot,
        &session_id,
        method,
        payload,
        &workspace,
        mux_id,
    )
    .await;
    reservation.complete(result.clone());
    result
}

async fn dispatch_session_unary(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    session_id: &str,
    method: &str,
    payload: Value,
    workspace: &Path,
    mux_id: Option<u64>,
) -> RpcResult {
    if method == METHOD_SUBSCRIBE {
        if session_id.is_empty() {
            return RpcResult::error("invalid_input", "subscribe requires session_id");
        }
        let last_seq = serde_json::from_value::<SubscribePayload>(payload.clone())
            .unwrap_or_default()
            .last_seq
            .unwrap_or(0);
        let workspace_set = resolve_workspace_set(host, session_id, &payload).await;
        return gated_subscribe(
            host,
            slot.clone(),
            session_id,
            last_seq,
            mux_id,
            workspace_set,
        )
        .await;
    }

    if method == METHOD_PROMPT {
        let prompt = serde_json::from_value::<PromptPayload>(payload).unwrap_or_default();
        let message = prompt.message.unwrap_or_default();
        let contexts = prompt.contexts;
        if message.is_empty() {
            return RpcResult::error("invalid_input", "missing message");
        }
        if let Err(e) = ensure_write_occupancy(host, slot, workspace).await {
            return *e;
        }
        let Some(guard) = RunInflightGuard::try_acquire(slot) else {
            return RpcResult::error(
                "session_busy",
                "会话轮次进行中：根提交须等待结束后重试，或以插话（steer / follow_up）改向",
            );
        };
        let driver = slot.driver.clone();
        let slot_push = slot.clone();
        let host_push = host.clone();
        let prompt_model = prompt
            .model_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let prompt_thinking = prompt
            .thinking_level
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        tokio::spawn(async move {
            let stream = {
                let mut g = driver.lock().await;
                let Some(d) = g.as_mut() else {
                    return;
                };
                slot_push.pending_runtime.clear();
                if let Some(id) = prompt_model.as_deref()
                    && let Err(e) = d.select_model(id).await
                {
                    log::warn!(
                        target: "xylitol::host",
                        "prompt model_id={id} select failed: {e}"
                    );
                }
                if let Some(level) = prompt_thinking.as_deref()
                    && let Err(e) = d.set_thinking_level(level.to_string()).await
                {
                    log::warn!(
                        target: "xylitol::host",
                        "prompt thinking_level select failed: {e}"
                    );
                }
                d.run_with_context(&message, contexts).await
            };
            let mut stream = stream;
            while let Some(event) = stream.next().await {
                slot_push.append_and_push(&event).await;
            }
            drop(guard);
            slot_push.flush_pending_runtime().await;
            start_queued_run(&host_push, &slot_push).await;
            on_prompt_finished(&host_push, &slot_push).await;
        });
        return RpcResult::ok_value(json!({ "session_id": session_id }));
    }

    if method == METHOD_ARM_TOOL_FREEZE {
        if let Err(e) = materialize_writer_at(host, slot, workspace).await {
            log::warn!(
                target: "xylitol::host",
                "arm_tool_freeze materialize_writer failed: {e}"
            );
        }
        const ARM_GATE_POLL_TICK: Duration = Duration::from_millis(50);
        const ARM_GATE_POLL_MAX_TICKS: usize = 200;
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        if driver.is_tools_frozen() {
            let snapshot = driver.loaded_resources_snapshot().await;
            drop(g);
            start_queued_run(host, slot).await;
            return RpcResult::ok_value(serde_json::to_value(&snapshot).unwrap_or(Value::Null));
        }
        let slot_bg = slot.clone();
        let host_bg = host.clone();
        tokio::spawn(async move {
            for _ in 0..ARM_GATE_POLL_MAX_TICKS {
                tokio::time::sleep(ARM_GATE_POLL_TICK).await;
                let frozen = {
                    let mut g = slot_bg.driver.lock().await;
                    let Some(d) = g.as_mut() else { return };
                    if !d.is_tools_frozen() {
                        let _ = d.poll_tool_gate().await;
                    }
                    d.is_tools_frozen()
                };
                if frozen {
                    let snapshot = {
                        let mut g = slot_bg.driver.lock().await;
                        let Some(d) = g.as_mut() else { return };
                        d.loaded_resources_snapshot().await
                    };
                    slot_bg.push_resources(snapshot).await;
                    start_queued_run(&host_bg, &slot_bg).await;
                    return;
                }
            }
        });
        let snapshot = driver.loaded_resources_snapshot().await;
        return RpcResult::ok_value(serde_json::to_value(&snapshot).unwrap_or(Value::Null));
    }

    if method == METHOD_PERSIST_TRUST {
        if let Err(e) = ensure_write_occupancy(host, slot, workspace).await {
            return *e;
        }
        let mode = match serde_json::from_value::<PersistTrustPayload>(payload)
            .unwrap_or_default()
            .mode
            .as_deref()
        {
            Some("trust_cwd") | None => ProjectTrustMode::TrustCwd,
            Some("trust_parent") => ProjectTrustMode::TrustParent,
            Some("deny") => ProjectTrustMode::Deny,
            Some(other) => {
                return RpcResult::error("invalid_input", format!("unknown trust mode: {other}"));
            }
        };
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        let report = match driver.persist_project_trust(mode).await {
            Ok(report) => report,
            Err(e) => return rpc_err(e),
        };
        return RpcResult::ok_value(json!({
            "trusted": report.trusted,
            "saved_path": report.saved_path,
            "message": report.message,
        }));
    }

    if method == METHOD_MCP_CATALOG {
        let mut reader = match materialize_reader(host, session_id).await {
            Ok(driver) => driver,
            Err(e) => return rpc_err(e),
        };
        return match reader.mcp_catalog().await {
            Ok(catalog) => {
                RpcResult::ok_value(serde_json::to_value(catalog).unwrap_or(Value::Null))
            }
            Err(e) => rpc_err(e),
        };
    }

    if method == METHOD_MCP_RESOURCE_READ {
        let McpResourceReadPayload { server, uri } =
            serde_json::from_value::<McpResourceReadPayload>(payload).unwrap_or_default();
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        return match driver
            .mcp_resource_read(
                server.as_deref().unwrap_or(""),
                uri.as_deref().unwrap_or(""),
            )
            .await
        {
            Ok(content) => {
                RpcResult::ok_value(serde_json::to_value(content).unwrap_or(Value::Null))
            }
            Err(e) => rpc_err(e),
        };
    }

    if method == METHOD_MCP_PROMPT_GET {
        let McpPromptGetPayload {
            server,
            name,
            arguments,
        } = serde_json::from_value::<McpPromptGetPayload>(payload).unwrap_or_default();
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        return match driver
            .mcp_prompt_get(
                server.as_deref().unwrap_or(""),
                name.as_deref().unwrap_or(""),
                arguments.unwrap_or(Value::Null),
            )
            .await
        {
            Ok(value) => RpcResult::ok_value(value),
            Err(e) => rpc_err(e),
        };
    }

    if method == METHOD_MCP_OAUTH_START {
        let server = serde_json::from_value::<McpOAuthStartPayload>(payload)
            .unwrap_or_default()
            .server;
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        return match driver
            .mcp_oauth_start(server.as_deref().unwrap_or(""))
            .await
        {
            Ok(flow) => RpcResult::ok_value(serde_json::to_value(flow).unwrap_or(Value::Null)),
            Err(e) => rpc_err(e),
        };
    }

    if method == METHOD_MCP_OAUTH_CANCEL {
        let flow_id = serde_json::from_value::<McpOAuthCancelPayload>(payload)
            .unwrap_or_default()
            .flow_id;
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        return match driver
            .mcp_oauth_cancel(flow_id.as_deref().unwrap_or(""))
            .await
        {
            Ok(()) => RpcResult::ok_value(Value::Null),
            Err(e) => rpc_err(e),
        };
    }

    if method == METHOD_MCP_OAUTH_STATUS {
        let flow_id = serde_json::from_value::<McpOAuthStatusPayload>(payload)
            .unwrap_or_default()
            .flow_id;
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        return match driver
            .mcp_oauth_status(flow_id.as_deref().unwrap_or(""))
            .await
        {
            Ok(status) => RpcResult::ok_value(serde_json::to_value(status).unwrap_or(Value::Null)),
            Err(e) => rpc_err(e),
        };
    }

    let result = if is_writer_method(method) {
        dispatch_writer_unary(host, slot, method, payload, workspace).await
    } else {
        dispatch_readonly_unary(host, slot, session_id, method, payload, workspace).await
    };
    attach_inflight(host, method, slot, session_id, result).await
}

async fn attach_inflight(
    host: &Arc<HostState>,
    method: &str,
    slot: &Arc<SessionSlot>,
    session_id: &str,
    mut result: RpcResult,
) -> RpcResult {
    if method != METHOD_GET_STATE {
        return result;
    }
    let queued = match materialize_reader(host, session_id).await {
        Ok(reader) => reader
            .queue_items()
            .iter()
            .any(|item| item.kind == xylitol_plugin_sdk::session::QueueItemKind::FollowUp),
        Err(_) => false,
    };
    let inflight = Value::Bool(slot.turn_inflight_active() || queued);
    match result.value.as_mut() {
        Some(Value::Object(map)) => {
            map.insert("inflight".into(), inflight);
            map.insert("queued_follow_up".into(), Value::Bool(queued));
        }
        Some(Value::Null) => {
            result.value = Some(json!({ "inflight": inflight }));
        }
        None => result.value = Some(json!({ "inflight": inflight })),
        Some(_) => {}
    }
    result
}

async fn dispatch_writer_unary(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    method: &str,
    payload: Value,
    workspace: &Path,
) -> RpcResult {
    if method == METHOD_GENERATE_SESSION_NAME {
        return dispatch_generate_session_name(host, slot, &payload, workspace).await;
    }
    if method == METHOD_CONFIG_WORKSPACES {
        return dispatch_config_workspaces(host, slot, &payload).await;
    }
    if let Err(e) = ensure_write_occupancy(host, slot, workspace).await {
        return *e;
    }
    if method == METHOD_SET_WORKSPACES {
        return dispatch_set_workspaces(host, slot, &payload).await;
    }
    if slot.turn_inflight_active()
        && matches!(method, "set_model" | "cycle_model" | "set_thinking_level")
    {
        return defer_runtime_setting(slot, method, &payload).await;
    }
    if slot.turn_inflight_active()
        && matches!(
            xylitol_protocol::registry::lookup(method).map(|row| row.exec),
            Some(xylitol_protocol::registry::Exec::Inline)
        )
    {
        let cmd = match parse_command(method, &payload) {
            Ok(cmd) => cmd,
            Err(e) => return RpcResult::error("invalid_input", e),
        };
        let mut g = slot.driver.lock().await;
        let Some(driver) = g.as_mut() else {
            return RpcResult::error("unavailable", "no writer engine");
        };
        return match driver.execute_command(cmd).await {
            Ok(value) => RpcResult::ok_value(value),
            Err(e) => rpc_err(e),
        };
    }
    let (payload, staged_export, import_temp) = match stage_payload(method, payload) {
        Ok(staged) => staged,
        Err(err) => return *err,
    };
    let cmd = match parse_command(method, &payload) {
        Ok(cmd) => cmd,
        Err(e) => return RpcResult::error("invalid_input", e),
    };
    let wakes_queued_run = matches!(
        cmd,
        xylitol_protocol::Command::Steer { .. } | xylitol_protocol::Command::FollowUp { .. }
    );

    let waited = if wakes_queued_run {
        tokio::time::timeout(QUEUE_ENQUEUE_LOCK_WAIT, slot.driver.lock()).await
    } else {
        Ok(slot.driver.lock().await)
    };
    let mut g = match waited {
        Ok(guard) => guard,
        Err(_) => {
            log::debug!(
                target: "xylitol::host",
                "queue enqueue deferred to a reader driver session={} method={method}",
                slot.session_id
            );
            let mut reader = match materialize_reader(host, &slot.session_id).await {
                Ok(driver) => driver,
                Err(e) => return rpc_err(e),
            };
            return match reader.execute_command(cmd).await {
                Ok(value) => RpcResult::ok_value(value),
                Err(e) => rpc_err(e),
            };
        }
    };
    let Some(driver) = g.as_mut() else {
        return RpcResult::error("unavailable", "no writer engine");
    };
    let bash_forwarder = start_bash_forwarder(slot, driver.as_mut(), method).await;
    let result = match driver.execute_command(cmd).await {
        Ok(mut value) => {
            inline_staged_export(staged_export, &mut value);
            RpcResult::ok_value(value)
        }
        Err(e) => rpc_err(e),
    };
    if bash_forwarder.is_some() {
        finish_bash_forwarder(driver.as_mut(), slot);
    }
    drop(g);
    if let Some(fwd) = bash_forwarder {
        let _ = fwd.await;
    }
    if let Some(temp) = import_temp {
        let _ = std::fs::remove_file(temp);
    }
    if wakes_queued_run && result.ok {
        log::debug!(target: "xylitol::host", "queue enqueue method={method}");
        schedule_queued_run(host, slot);
    }
    result
}

fn stage_payload(
    method: &str,
    mut payload: Value,
) -> Result<(Value, bool, Option<std::path::PathBuf>), Box<RpcResult>> {
    let staged =
        serde_json::from_value::<StageExportImportPayload>(payload.clone()).unwrap_or_default();
    let staged_export = matches!(method, "export_html" | "export_jsonl")
        && staged.output_path.as_ref().is_none_or(Value::is_null);
    let staged_import =
        method == METHOD_IMPORT_JSONL && staged.input_path.is_none() && staged.content.is_some();
    let import_temp = if staged_import {
        let temp =
            std::env::temp_dir().join(format!("xylitol-import-{}.jsonl", uuid::Uuid::new_v4()));
        if let Err(e) = std::fs::write(&temp, payload["content"].as_str().unwrap_or_default()) {
            return Err(Box::new(RpcResult::error(
                "internal_error",
                format!("stage import write: {e}"),
            )));
        }
        Some(temp)
    } else {
        None
    };
    if staged_export {
        let ext = if method == METHOD_EXPORT_JSONL {
            "jsonl"
        } else {
            "html"
        };
        payload["output_path"] = json!(
            std::env::temp_dir().join(format!("xylitol-export-{}.{ext}", uuid::Uuid::new_v4()))
        );
    }
    if let Some(temp) = &import_temp {
        payload["input_path"] = json!(temp);
    }
    Ok((payload, staged_export, import_temp))
}

async fn start_bash_forwarder(
    slot: &Arc<SessionSlot>,
    driver: &mut dyn OccupancyEngine,
    method: &str,
) -> Option<tokio::task::JoinHandle<()>> {
    if method != "bash" {
        return None;
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let cancel = CancellationToken::new();
    if let Ok(mut slot_cancel) = slot.bash_run_cancel.lock() {
        *slot_cancel = Some(cancel.clone());
    }
    let slot_push = slot.clone();
    let fwd = tokio::spawn(async move {
        while let Some(chunk) = rx.recv().await {
            slot_push.push_bash_output(chunk).await;
        }
    });
    driver.set_bash_run_sink(Some(xylitol_plugin_sdk::BashOutputSink { tx, cancel }));
    Some(fwd)
}

fn finish_bash_forwarder(driver: &mut dyn OccupancyEngine, slot: &SessionSlot) {
    driver.set_bash_run_sink(None);
    if let Ok(mut slot_cancel) = slot.bash_run_cancel.lock() {
        *slot_cancel = None;
    }
}

fn inline_staged_export(staged_export: bool, value: &mut Value) {
    if !staged_export {
        return;
    }
    let Some(path) = value
        .get("path")
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
    else {
        return;
    };
    match std::fs::read_to_string(&path) {
        Ok(content) => {
            value["content"] = Value::String(content);
        }
        Err(e) => log::warn!(
            target: "xylitol::host",
            "export stage read {}: {e}",
            path.display()
        ),
    }
    let _ = std::fs::remove_file(&path);
}

async fn dispatch_readonly_unary(
    host: &Arc<HostState>,
    slot: &Arc<SessionSlot>,
    session_id: &str,
    method: &str,
    payload: Value,
    workspace: &Path,
) -> RpcResult {
    if method == METHOD_GET_AVAILABLE_MODELS && slot.driver.lock().await.is_none() {
        let models: Vec<Value> = host
            .ports
            .model_registry
            .list()
            .iter()
            .map(|m| {
                json!({
                    "id": m.id,
                    "display_name": m.display_name,
                    "thinking": m.thinking,
                    "thinking_levels": m.thinking_levels,
                    "context_window": m.context_window,
                })
            })
            .collect();
        return RpcResult::ok_value(json!({ "models": models }));
    }

    if !is_writer_method(method) && slot.driver.lock().await.is_none() {
        if matches!(method, "list_sessions" | "get_commands") {
            let mut reader = new_reader_driver(host);
            let cmd = match parse_command(method, &payload) {
                Ok(c) => c,
                Err(e) => return RpcResult::error("invalid_input", e),
            };
            return match reader.execute_command(cmd).await {
                Ok(outcome) => RpcResult::ok_value(outcome),
                Err(e) => rpc_err(e),
            };
        }

        let session_exists = host.ports.store.exists(session_id).await;
        if !session_exists && method == METHOD_SESSION_TREE {
            let cwd = workspace.to_string_lossy().into_owned();
            if let Err(e) = host.ports.store.create(session_id, Some(&cwd), None).await {
                return rpc_err(e.into());
            }
        } else if !session_exists {
            return match method {
                "get_state" => RpcResult::ok_value(json!({
                    "session_id": session_id,
                    "model": Value::Null,
                    "thinking_level": Value::Null,
                    "leaf_entry_id": host.ports.store.leaf_id(session_id),
                })),
                "get_messages" => RpcResult::ok_value(json!({ "entries": [], "has_more": false })),
                "get_session_stats" => RpcResult::ok_value(json!({
                    "session_id": session_id,
                    "user_messages": 0,
                    "assistant_messages": 0,
                    "total_messages": 0,
                })),
                "queue_stats" => RpcResult::ok_value(json!({ "items": [] })),
                _ => RpcResult::error("not_found", format!("session not found: {session_id}")),
            };
        }

        let mut reader = match materialize_reader(host, session_id).await {
            Ok(driver) => driver,
            Err(e) => return rpc_err(e),
        };
        let cmd = match parse_command(method, &payload) {
            Ok(c) => c,
            Err(e) => return RpcResult::error("invalid_input", e),
        };
        return match reader.execute_command(cmd).await {
            Ok(outcome) => RpcResult::ok_value(outcome),
            Err(e) => rpc_err(e),
        };
    }

    let cmd = match parse_command(method, &payload) {
        Ok(c) => c,
        Err(e) => return RpcResult::error("invalid_input", e),
    };
    let mut g = slot.driver.lock().await;
    let Some(driver) = g.as_mut() else {
        return RpcResult::error("unavailable", "no writer engine");
    };
    match driver.execute_command(cmd).await {
        Ok(outcome) => RpcResult::ok_value(outcome),
        Err(e) => rpc_err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::VecDeque;
    use xylitol_plugin_sdk::BashChunk;

    fn test_slot(id: &str) -> Arc<SessionSlot> {
        let (tx, _rx) = broadcast::channel(8);
        SessionSlot::with_seq(id, tx, None, 0)
    }

    #[test]
    fn replace_workspaces_block_preserves_other_sections() {
        let text = "models:\n  default: x\n\nworkspaces:\n  - \"/old\"\n\ntrust:\n  audit: true\n";
        let updated = replace_workspaces_block(text, &["/new/a".into(), "/new/b".into()]);
        assert!(updated.contains("models:"));
        assert!(updated.contains("trust:"));
        assert!(updated.contains("/new/a"));
        assert!(updated.contains("/new/b"));
        assert!(!updated.contains("/old"));
    }

    #[test]
    fn replace_workspaces_block_appends_when_missing() {
        let updated = replace_workspaces_block("trust:\n  audit: true\n", &["/a".into()]);
        assert!(updated.contains("workspaces:"));
        assert!(updated.contains("/a"));
        assert!(updated.contains("trust:"));
    }

    #[test]
    fn replace_workspaces_block_preserves_trailing_comment() {
        let text = "workspaces:\n  - \"/old\"\n\n# trusted projects\ntrust:\n  audit: true\n";
        let updated = replace_workspaces_block(text, &["/new".into()]);
        assert!(updated.contains("# trusted projects"), "{updated}");
        assert!(updated.contains("/new"));
        assert!(!updated.contains("/old"));
    }

    #[test]
    fn replace_workspaces_block_preserves_crlf() {
        let text = "workspaces:\r\n  - \"/old\"\r\ntrust:\r\n  audit: true\r\n";
        let updated = replace_workspaces_block(text, &["/new".into()]);
        assert!(updated.contains("\r\n"), "{updated:?}");
        assert!(!updated.contains("\n\n"), "{updated:?}");
        assert!(updated.contains("/new"));
    }

    #[test]
    fn replace_workspaces_block_handles_blank_line_before_entries() {
        let text = "workspaces:\n\n  - \"/a\"\ntrust:\n  audit: true\n";
        let updated = replace_workspaces_block(text, &["/new".into()]);
        assert!(!updated.contains("/a"), "{updated}");
        assert!(updated.contains("/new"));
        assert!(updated.contains("trust:"));
    }

    #[test]
    fn replace_workspaces_block_handles_top_comment_before_entries() {
        let text = "workspaces:\n# roots\n  - \"/a\"\ntrust:\n  audit: true\n";
        let updated = replace_workspaces_block(text, &["/new".into()]);
        assert!(!updated.contains("/a"), "{updated}");
        assert!(updated.contains("/new"));
        assert!(updated.contains("# roots"), "{updated}");
    }

    #[test]
    fn normalize_workspaces_skips_empty_and_missing() {
        let dir = std::env::temp_dir().join(format!("xylitol-ws-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let valid = dir.to_string_lossy().into_owned();
        let missing = dir.join("missing").to_string_lossy().into_owned();
        let normalized = normalize_workspaces(vec![String::new(), valid.clone(), missing], &dir);
        assert_eq!(normalized.len(), 1);
        assert_eq!(
            normalized[0],
            dir.canonicalize()
                .expect("canonical")
                .to_string_lossy()
                .into_owned()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn inflight_guard_drop_resets_slot() {
        let slot = test_slot("guard-drop");
        let guard = RunInflightGuard::try_acquire(&slot).expect("acquire");
        assert!(slot.turn_inflight_active());
        assert!(RunInflightGuard::try_acquire(&slot).is_none());
        drop(guard);
        assert!(!slot.turn_inflight_active());
        assert!(RunInflightGuard::try_acquire(&slot).is_some());
    }

    #[tokio::test]
    async fn inflight_guard_unwinds_on_panic() {
        let slot = test_slot("guard-panic");
        let guard = RunInflightGuard::try_acquire(&slot).expect("acquire");
        let handle = tokio::spawn(async move {
            let _guard = guard;
            panic!("run task panicked");
        });
        assert!(handle.await.is_err(), "task must unwind");
        assert!(
            !slot.turn_inflight_active(),
            "panic must release the in-flight slot"
        );
    }

    #[tokio::test]
    async fn inflight_guard_releases_on_early_drop() {
        let slot = test_slot("guard-early");
        let guard = RunInflightGuard::try_acquire(&slot).expect("acquire");
        drop(guard);
        assert!(!slot.turn_inflight_active());
    }

    #[test]
    fn pending_runtime_setting_set_take_and_clear() {
        let pending = PendingRuntimeSetting::new();
        assert_eq!(pending.take_all(), (None, None));
        pending.set_model("m1".into());
        pending.set_thinking("high".into());
        assert_eq!(
            pending.take_all(),
            (Some("m1".to_string()), Some("high".to_string()))
        );
        assert_eq!(pending.take_all(), (None, None));
        pending.set_model("m2".into());
        pending.clear();
        assert_eq!(pending.take_all(), (None, None));
    }

    #[test]
    fn elicitation_questions_and_response_round_trip() {
        let schema = json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {"type": "string", "description": "Name"},
                "count": {"type": "integer"},
                "enabled": {"type": "boolean"}
            }
        });
        let questions = elicitation_questions(&schema, "Fill this");
        assert_eq!(questions[0].id, "action");
        assert!(questions.iter().any(|q| q.id == "name"));
        assert!(
            questions
                .iter()
                .find(|q| q.id == "enabled")
                .is_some_and(|q| q.options.len() == 2)
        );

        let response = parse_elicitation_response(
            &json!({
                "status": "answered",
                "answers": [
                    {"id": "action", "values": ["accept"]},
                    {"id": "name", "values": ["Ada"]},
                    {"id": "count", "values": ["3"]},
                    {"id": "enabled", "values": ["true"]}
                ]
            })
            .to_string(),
            &schema,
        );
        assert_eq!(response.action, McpElicitationAction::Accept);
        let content = response.content.expect("content");
        assert_eq!(content["name"], json!("Ada"));
        assert_eq!(content["count"], json!(3));
        assert_eq!(content["enabled"], json!(true));

        let declined = parse_elicitation_response(
            &json!({"status": "skipped", "answers": []}).to_string(),
            &schema,
        );
        assert_eq!(declined.action, McpElicitationAction::Decline);
        assert!(declined.content.is_none());
    }

    #[test]
    fn parse_workspaces_prefers_list_and_falls_back_to_cwd() {
        let (primary, additional) = parse_workspaces(&json!({
            "workspaces": ["/a/project", "/a/other"],
            "cwd": "/legacy"
        }));
        assert_eq!(primary, Some(PathBuf::from("/a/project")));
        assert_eq!(additional, vec![PathBuf::from("/a/other")]);

        let (primary, additional) = parse_workspaces(&json!({"cwd": "/legacy"}));
        assert_eq!(primary, Some(PathBuf::from("/legacy")));
        assert!(additional.is_empty());

        let (primary, additional) = parse_workspaces(&json!({}));
        assert!(primary.is_none());
        assert!(additional.is_empty());
    }

    #[test]
    fn stage_export_treats_null_output_path_as_absent() {
        let (payload, staged, _) =
            stage_payload("export_html", json!({"output_path": null})).expect("stage");
        assert!(staged);
        assert!(
            payload["output_path"]
                .as_str()
                .is_some_and(|p| p.contains("xylitol-export-")),
            "staged export must get a temp path, got {payload}"
        );
    }

    #[test]
    fn stage_export_keeps_explicit_output_path() {
        let (payload, staged, _) =
            stage_payload("export_html", json!({"output_path": "a.html"})).expect("stage");
        assert!(!staged);
        assert_eq!(payload["output_path"], json!("a.html"));
    }

    #[test]
    fn stage_export_treats_missing_output_path_as_absent() {
        let (_, staged, _) = stage_payload("export_jsonl", json!({})).expect("stage");
        assert!(staged);
    }

    #[test]
    fn stable_business_code_is_snake_case_of_domain_kind() {
        assert_eq!(stable_business_code("NotFound"), "not_found");
        assert_eq!(stable_business_code("NoSession"), "no_session");
        assert_eq!(stable_business_code("Busy"), "busy");
    }

    fn slot() -> Arc<SessionSlot> {
        SessionSlot::new("s0", broadcast::channel(16).0, None)
    }

    struct Marker(&'static str);

    #[async_trait::async_trait]
    impl xylitol_plugin_sdk::LoopMiddleware for Marker {
        fn id(&self) -> &str {
            self.0
        }

        fn stages(&self) -> &'static [xylitol_plugin_sdk::LoopStage] {
            &[xylitol_plugin_sdk::LoopStage::BeforeTool]
        }

        async fn before_tool(
            &self,
            ctx: xylitol_plugin_sdk::BeforeToolCtx,
        ) -> xylitol_plugin_sdk::LoopStep<xylitol_plugin_sdk::BeforeToolCtx> {
            xylitol_plugin_sdk::LoopStep::continued(ctx)
        }
    }

    #[test]
    fn session_slots_derive_independent_loop_registries() {
        let root = Arc::new(xylitol_plugin_sdk::LoopMiddlewareRegistry::new());
        root.register(Arc::new(Marker("shared"))).expect("shared");

        let slot_a = SessionSlot::with_seq("a", broadcast::channel(16).0, Some(root.clone()), 1);
        let slot_b = SessionSlot::with_seq("b", broadcast::channel(16).0, Some(root.clone()), 1);

        root.register(Arc::new(Marker("late"))).expect("late");

        let ids = |slot: &SessionSlot| slot.loop_registry.as_ref().expect("session registry").ids();
        assert_eq!(ids(&slot_a), vec!["shared".to_string()]);
        assert_eq!(ids(&slot_b), vec!["shared".to_string()]);
        assert_eq!(root.ids(), vec!["shared".to_string(), "late".to_string()]);

        slot_a
            .loop_registry
            .as_ref()
            .expect("session registry")
            .register(Arc::new(Marker("only-a")))
            .expect("only-a");

        assert_eq!(
            ids(&slot_a),
            vec!["shared".to_string(), "only-a".to_string()]
        );
        assert_eq!(ids(&slot_b), vec!["shared".to_string()]);
        assert_eq!(root.ids(), vec!["shared".to_string(), "late".to_string()]);
    }

    fn text_delta(text: &str) -> XyEvent {
        XyEvent::TextDelta(text.into())
    }

    fn step_start(index: u32) -> XyEvent {
        XyEvent::StepStart { step_index: index }
    }

    async fn subscribe(slot: &SessionSlot) -> (u64, mpsc::Receiver<Notification>) {
        let (tx, rx) = mpsc::channel(32);
        let id = slot.add_subscriber(tx).await;
        (id, rx)
    }

    #[tokio::test]
    async fn broadcast_evicts_subscriber_when_resync_also_cannot_fit() {
        let slot = slot();
        let (tx, mut rx) = mpsc::channel(1);
        let id = slot.add_subscriber(tx).await;

        slot.broadcast(Notification {
            method: "fill".into(),
            params: json!({}),
        })
        .await;
        slot.broadcast(Notification {
            method: "overflow".into(),
            params: json!({}),
        })
        .await;

        assert!(
            !slot.subscribers.lock().await.contains_key(&id),
            "a subscriber that cannot take the resync must be evicted"
        );
        assert_eq!(rx.recv().await.expect("first notification").method, "fill");
        assert!(
            rx.try_recv().is_err(),
            "the full channel never received the resync"
        );
    }

    #[tokio::test]
    async fn broadcast_evicts_closed_subscriber() {
        let slot = slot();
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        let id = slot.add_subscriber(tx).await;

        slot.broadcast(Notification {
            method: "closed".into(),
            params: json!({}),
        })
        .await;

        assert!(
            !slot.subscribers.lock().await.contains_key(&id),
            "a closed subscriber must be removed"
        );
    }

    #[tokio::test]
    async fn append_and_push_wraps_the_domain_event_as_session_event() {
        let slot = slot();
        let (_, mut rx) = subscribe(&slot).await;
        slot.append_and_push(&step_start(1)).await;
        let note = rx.recv().await.expect("notification");
        assert_eq!(note.method, SESSION_EVENT);
        assert_eq!(note.params["session_id"], "s0");
        assert_eq!(note.params["seq"], 1);
        assert_eq!(
            note.params["event"],
            json!({"type": "step_start", "step_index": 1})
        );
    }

    #[tokio::test]
    async fn tape_events_never_touch_the_journal() {
        let slot = slot();
        let (_, mut rx) = subscribe(&slot).await;
        slot.append_and_push(&text_delta("hi")).await;
        slot.append_and_push(&XyEvent::ThinkingDelta("think".into()))
            .await;
        slot.append_and_push(&XyEvent::ToolExecutionUpdate {
            id: "t1".into(),
            output: "chunk".into(),
        })
        .await;
        assert_eq!(
            slot.journal.lock().await.current_seq(),
            1,
            "tape must not consume any seq"
        );
        assert!(slot.journal.lock().await.max_seq() == 0);
        for _ in 0..3 {
            let note = rx.recv().await.expect("tape notification");
            assert_eq!(note.method, SESSION_EVENT);
            assert_eq!(note.params["seq"], 0, "tape rides the current fact seq");
        }
    }

    #[tokio::test]
    async fn tape_does_not_accumulate_in_journal_between_facts() {
        let slot = slot();
        let (tx, mut rx) = mpsc::channel(128);
        slot.add_subscriber(tx).await;
        slot.append_and_push(&step_start(1)).await;
        for i in 0..50 {
            slot.append_and_push(&text_delta(&format!("d{i}"))).await;
        }
        slot.append_and_push(&XyEvent::StepEnd { step_index: 1 })
            .await;
        let journal = slot.journal.lock().await;
        assert_eq!(journal.max_seq(), 2, "only the two facts are journaled");
        drop(journal);

        let mut tape_seqs = Vec::new();
        while let Ok(note) = rx.try_recv() {
            let Some(event) = note.params.get("event") else {
                continue;
            };
            if matches!(
                serde_json::from_value::<xylitol_protocol::Event>(event.clone()),
                Ok(xylitol_protocol::Event::TextDelta { .. })
            ) {
                tape_seqs.push(note.params["seq"].as_u64().unwrap_or(u64::MAX));
            }
        }
        assert_eq!(tape_seqs.len(), 50);
        assert!(
            tape_seqs.iter().all(|seq| *seq == 1),
            "tape frames ride the current fact position and share its seq"
        );
    }

    #[tokio::test]
    async fn non_event_downlinks_do_not_consume_journal_seq() {
        let slot = slot();
        slot.append_and_push(&step_start(1)).await;
        assert_eq!(slot.journal.lock().await.current_seq(), 2);
        slot.push_bash_output(BashChunk {
            bash_id: "b1".into(),
            seq: 1,
            data: "out".into(),
        })
        .await;
        assert_eq!(slot.journal.lock().await.current_seq(), 2);
        slot.push_resources(LoadedResourcesSnapshot::default())
            .await;
        assert_eq!(slot.journal.lock().await.current_seq(), 2);
        let _answer = slot
            .request_question("q1".into(), json!([{"question": "?"}]))
            .await;
        assert_eq!(slot.journal.lock().await.current_seq(), 2);
    }

    #[tokio::test]
    async fn bash_output_is_its_own_method_with_bash_payload() {
        let slot = slot();
        let (_, mut rx) = subscribe(&slot).await;
        slot.push_bash_output(BashChunk {
            bash_id: "b1".into(),
            seq: 4,
            data: "out".into(),
        })
        .await;
        let note = rx.recv().await.expect("notification");
        assert_eq!(note.method, "bash/output");
        assert_eq!(
            note.params,
            json!({"session_id": "s0", "bash_id": "b1", "seq": 4, "data": "out"})
        );
    }

    #[tokio::test]
    async fn question_request_carries_call_id_and_questions() {
        let slot = slot();
        let (_, mut rx) = subscribe(&slot).await;
        let _answer = slot
            .request_question("q1".into(), json!([{"question": "?"}]))
            .await;
        let note = rx.recv().await.expect("notification");
        assert_eq!(note.method, QUESTION_REQUESTED);
        assert_eq!(
            note.params,
            json!({"call_id": "q1", "questions": [{"question": "?"}]})
        );
        assert_eq!(slot.gateway.pending_count(), 1);
    }

    #[tokio::test]
    async fn subscribe_continuation_replays_only_newer_events_then_subscribed() {
        let slot = slot();
        for i in 1..=3 {
            slot.append_and_push(&step_start(i)).await;
        }
        let (id, mut rx) = subscribe(&slot).await;
        let result = slot.replay_or_resync(&[id], false, false, 1).await;
        let first = rx.recv().await.expect("event 2");
        let second = rx.recv().await.expect("event 3");
        let subscribed = rx.recv().await.expect("subscribed");
        assert_eq!(first.method, SESSION_EVENT);
        assert_eq!(first.params["seq"], 2);
        assert_eq!(second.params["seq"], 3);
        assert_eq!(subscribed.method, SESSION_SUBSCRIBED);
        let expected = json!({"session_id": "s0", "seq": 3, "inflight": false});
        assert_eq!(subscribed.params, expected);
        assert_eq!(result, RpcResult::ok_value(expected));
    }

    #[tokio::test]
    async fn subscribe_continuation_reports_inflight_in_result_and_notification() {
        let slot = slot();
        slot.append_and_push(&step_start(1)).await;
        let (id, mut rx) = subscribe(&slot).await;
        let result = slot.replay_or_resync(&[id], true, true, 0).await;
        let subscribed = rx.recv().await.expect("subscribed");
        let expected = json!({"session_id": "s0", "seq": 1, "inflight": true});
        assert_eq!(subscribed.params, expected);
        assert_eq!(result, RpcResult::ok_value(expected));
    }

    fn queue_update_items(ids: &[&str]) -> XyEvent {
        XyEvent::QueueUpdate {
            items: ids
                .iter()
                .map(|id| xylitol_plugin_sdk::session::QueueItem {
                    id: (*id).to_string(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: format!("p-{id}"),
                })
                .collect(),
        }
    }

    #[tokio::test]
    async fn midstream_subscribe_resync_carries_full_queue_items() {
        let slot = slot();
        slot.append_and_push(&queue_update_items(&["q1", "q2"]))
            .await;
        let (id, mut rx) = subscribe(&slot).await;
        let result = slot.replay_or_resync(&[id], false, false, 0).await;
        let replayed = rx.recv().await.expect("replayed queue update");
        assert_eq!(replayed.method, SESSION_EVENT);
        let event: xylitol_protocol::Event =
            serde_json::from_value(replayed.params["event"].clone()).expect("wire event");
        let xylitol_protocol::Event::QueueUpdate { items } = event else {
            panic!("QueueUpdate must be a journal fact event: {event:?}");
        };
        assert_eq!(
            items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            vec!["q1", "q2"],
            "resync must carry the complete queue item list"
        );
        assert!(
            items.iter().all(|i| i.kind == "follow_up"),
            "item kinds must survive the wire round trip: {items:?}"
        );
        let subscribed = rx.recv().await.expect("subscribed");
        assert_eq!(subscribed.method, SESSION_SUBSCRIBED);
        assert_eq!(
            result,
            RpcResult::ok_value(json!({"session_id": "s0", "seq": 1, "inflight": false}))
        );
    }

    #[tokio::test]
    async fn wrapped_journal_offers_resync_and_reports_seq_zero() {
        let slot = slot();
        *slot.journal.lock().await = EventJournal::new("s0", 2);
        for i in 1..=3 {
            slot.append_and_push(&step_start(i)).await;
        }
        let (id, mut rx) = subscribe(&slot).await;
        let result = slot.replay_or_resync(&[id], false, false, 0).await;
        let resync = rx.recv().await.expect("resync");
        assert_eq!(resync.method, SESSION_RESYNC_REQUIRED);
        assert_eq!(resync.params, json!({"session_id": "s0"}));
        assert_eq!(
            result,
            RpcResult::ok_value(json!({"session_id": "s0", "seq": 0, "inflight": false}))
        );
    }

    #[test]
    fn observers_only_pass_agent_end_session_events() {
        let event = |wire| {
            downlink_notification(
                SESSION_EVENT,
                SessionEventPayload {
                    session_id: "s0".into(),
                    seq: 1,
                    event: wire,
                },
            )
        };
        assert!(SessionSlot::observe_passes(&event(
            xylitol_protocol::Event::AgentEnd { reason: None }
        )));
        assert!(!SessionSlot::observe_passes(&event(
            xylitol_protocol::Event::TextDelta { text: "x".into() }
        )));
        let question = downlink_notification(
            QUESTION_REQUESTED,
            QuestionRequestedPayload {
                call_id: "c".into(),
                questions: json!([]),
            },
        );
        assert!(SessionSlot::observe_passes(&question));
    }

    #[tokio::test]
    async fn evict_records_watermark_and_clears_driver() {
        let slot = SessionSlot::with_seq("s0", broadcast::channel(16).0, None, 1);
        for _ in 0..5 {
            slot.journal
                .lock()
                .await
                .append(xylitol_protocol::Event::TextDelta { text: "x".into() });
        }
        assert_eq!(slot.journal.lock().await.next_seq(), 6);

        let watermarks: std::sync::Mutex<HashMap<String, u64>> =
            std::sync::Mutex::new(HashMap::new());
        let watermark_seq = slot.journal.lock().await.next_seq();
        watermarks
            .lock()
            .unwrap()
            .insert("s0".to_string(), watermark_seq);

        let rebuilt = SessionSlot::with_seq(
            "s0",
            broadcast::channel(16).0,
            None,
            *watermarks.lock().unwrap().get("s0").unwrap(),
        );
        assert_eq!(
            rebuilt.journal.lock().await.next_seq(),
            6,
            "a rebuilt slot must resume the sequence, never restart at 1"
        );
        let seq = rebuilt
            .journal
            .lock()
            .await
            .append(xylitol_protocol::Event::TextDelta { text: "y".into() });
        assert_eq!(seq, 6, "the next event continues above the watermark");
    }

    fn partial_update(text: &str) -> XyEvent {
        XyEvent::MessageUpdate {
            message: Some(xylitol_plugin_sdk::message::AgentMessage::Llm(
                xylitol_plugin_sdk::message::XyLlmMessage::user(text),
            )),
        }
    }

    #[tokio::test]
    async fn latest_tape_keeps_only_the_newest_snapshot() {
        let slot = slot();
        slot.append_and_push(&partial_update("a")).await;
        slot.append_and_push(&partial_update("ab")).await;
        slot.append_and_push(&partial_update("abc")).await;
        let held = slot.latest_tape.lock().unwrap().clone().expect("tape held");
        assert_eq!(held.text(), "abc", "only the newest snapshot is kept");
    }

    #[tokio::test]
    async fn agent_end_clears_latest_tape() {
        let slot = slot();
        slot.append_and_push(&partial_update("abc")).await;
        assert!(slot.latest_tape.lock().unwrap().is_some());
        slot.append_and_push(&XyEvent::AgentEnd {
            reason: None,
            messages: vec![],
        })
        .await;
        assert!(
            slot.latest_tape.lock().unwrap().is_none(),
            "a finished turn leaves no partial behind"
        );
    }

    #[tokio::test]
    async fn midturn_reconnect_carries_partial_only_for_positive_last_seq() {
        let slot = slot();
        slot.append_and_push(&step_start(1)).await;
        slot.append_and_push(&partial_update("half done")).await;
        let (id, _rx) = subscribe(&slot).await;

        let with_partial = slot.replay_or_resync(&[id], false, true, 1).await;
        let value = match with_partial {
            RpcResult {
                ok: true,
                value: Some(v),
                ..
            } => v,
            other => panic!("unexpected: {other:?}"),
        };
        assert_eq!(value["inflight"], true);
        assert_eq!(
            value["partial"]["content"][0]["text"], "half done",
            "a mid-turn reconnect must see the current snapshot"
        );

        let cold = slot.replay_or_resync(&[id], false, true, 0).await;
        let cold_value = match cold {
            RpcResult {
                ok: true,
                value: Some(v),
                ..
            } => v,
            other => panic!("unexpected: {other:?}"),
        };
        assert!(
            cold_value.get("partial").is_none(),
            "a cold subscribe gets the full transcript elsewhere, not a partial"
        );
    }

    use std::sync::Mutex as StdMutex;

    use async_trait::async_trait;
    use xylitol_plugin_sdk::XySessionStore;
    use xylitol_plugin_sdk::error::{XySessionError, XySessionStoreError};
    use xylitol_plugin_sdk::session::{
        CUSTOM_TYPE_AUTOMATION, CustomEntry, EntryBase, ForkPosition, SessionContext, SessionEntry,
    };
    use xylitol_protocol::Command;
    use xylitol_runtime::XyDriver;
    use xylitol_runtime::driver::{CommandInfo, EventStream};

    struct MemStore {
        entries: StdMutex<Vec<SessionEntry>>,
    }

    impl MemStore {
        fn new() -> Self {
            Self {
                entries: StdMutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl XySessionStore for MemStore {
        async fn exists(&self, _session_id: &str) -> bool {
            true
        }

        async fn load_entries(
            &self,
            _session_id: &str,
        ) -> Result<Vec<SessionEntry>, XySessionStoreError> {
            Ok(self.entries.lock().map(|e| e.clone()).unwrap_or_default())
        }

        async fn append_session_entry(
            &self,
            _session_id: &str,
            entry: &SessionEntry,
        ) -> Result<(), XySessionStoreError> {
            self.entries
                .lock()
                .map_err(|_| XySessionStoreError::io("lock", std::io::Error::other("poison")))?
                .push(entry.clone());
            Ok(())
        }

        async fn build_session_context(
            &self,
            _session_id: &str,
        ) -> Result<SessionContext, XySessionStoreError> {
            Ok(SessionContext {
                messages: Vec::new(),
                thinking_level: String::new(),
                model: None,
            })
        }

        async fn create(
            &self,
            _id: &str,
            _cwd: Option<&str>,
            _parent: Option<&str>,
        ) -> Result<(), XySessionStoreError> {
            Ok(())
        }

        async fn fork(
            &self,
            _parent_id: &str,
            _child_id: &str,
            _at_entry_id: &str,
            _position: ForkPosition,
        ) -> Result<(), XySessionError> {
            Err(XySessionError::busy("fork unsupported"))
        }

        fn set_leaf(&self, _session_id: &str, _entry_id: Option<&str>) {}

        fn leaf_id(&self, _session_id: &str) -> Option<String> {
            None
        }
    }

    struct WriteHeldStore {
        inner: MemStore,
    }

    #[async_trait]
    impl XySessionStore for WriteHeldStore {
        async fn exists(&self, session_id: &str) -> bool {
            self.inner.exists(session_id).await
        }

        async fn load_entries(
            &self,
            session_id: &str,
        ) -> Result<Vec<SessionEntry>, XySessionStoreError> {
            self.inner.load_entries(session_id).await
        }

        async fn append_session_entry(
            &self,
            session_id: &str,
            entry: &SessionEntry,
        ) -> Result<(), XySessionStoreError> {
            self.inner.append_session_entry(session_id, entry).await
        }

        async fn build_session_context(
            &self,
            session_id: &str,
        ) -> Result<SessionContext, XySessionStoreError> {
            self.inner.build_session_context(session_id).await
        }

        async fn create(
            &self,
            id: &str,
            cwd: Option<&str>,
            parent: Option<&str>,
        ) -> Result<(), XySessionStoreError> {
            self.inner.create(id, cwd, parent).await
        }

        async fn fork(
            &self,
            parent_id: &str,
            child_id: &str,
            at_entry_id: &str,
            position: ForkPosition,
        ) -> Result<(), XySessionError> {
            self.inner
                .fork(parent_id, child_id, at_entry_id, position)
                .await
        }

        fn set_leaf(&self, session_id: &str, entry_id: Option<&str>) {
            self.inner.set_leaf(session_id, entry_id)
        }

        fn leaf_id(&self, session_id: &str) -> Option<String> {
            self.inner.leaf_id(session_id)
        }

        fn try_acquire_write_lock(&self, session_id: &str) -> Result<(), XySessionStoreError> {
            Err(XySessionStoreError::WriteHeld {
                session_id: session_id.to_string(),
            })
        }
    }

    struct LeafLoadFailStore;

    #[async_trait]
    impl XySessionStore for LeafLoadFailStore {
        async fn exists(&self, _session_id: &str) -> bool {
            true
        }

        async fn load_entries(
            &self,
            _session_id: &str,
        ) -> Result<Vec<SessionEntry>, XySessionStoreError> {
            Ok(Vec::new())
        }

        async fn append_session_entry(
            &self,
            _session_id: &str,
            _entry: &SessionEntry,
        ) -> Result<(), XySessionStoreError> {
            Ok(())
        }

        async fn build_session_context(
            &self,
            _session_id: &str,
        ) -> Result<SessionContext, XySessionStoreError> {
            Ok(SessionContext {
                messages: Vec::new(),
                thinking_level: String::new(),
                model: None,
            })
        }

        async fn create(
            &self,
            _id: &str,
            _cwd: Option<&str>,
            _parent: Option<&str>,
        ) -> Result<(), XySessionStoreError> {
            Ok(())
        }

        async fn fork(
            &self,
            _parent_id: &str,
            _child_id: &str,
            _at_entry_id: &str,
            _position: ForkPosition,
        ) -> Result<(), XySessionError> {
            Err(XySessionError::busy("fork unsupported"))
        }

        fn set_leaf(&self, _session_id: &str, _entry_id: Option<&str>) {}

        fn leaf_id(&self, _session_id: &str) -> Option<String> {
            None
        }

        async fn load_leaf_branch(
            &self,
            _session_id: &str,
        ) -> Result<Vec<SessionEntry>, XySessionStoreError> {
            Err(XySessionStoreError::io(
                "load_leaf_branch",
                std::io::Error::other("leaf load failed"),
            ))
        }
    }

    fn model_info() -> ModelInfo {
        ModelInfo {
            id: "test".into(),
            display_name: "Test".into(),
            thinking: false,
            thinking_levels: vec!["off".into()],
            context_window: 1024,
        }
    }

    #[derive(Default)]
    struct ScriptedEngine {
        runs: Arc<StdMutex<Vec<String>>>,
        selects: Arc<StdMutex<Vec<String>>>,
        thinking_sets: Arc<StdMutex<Vec<String>>>,
        follow_ups: Arc<StdMutex<VecDeque<String>>>,
        hold_runs: Option<Arc<tokio::sync::Notify>>,
        select_fails: bool,
        thinking_fails: bool,
        bind_fails: bool,
        unfrozen: bool,
        mcp_fails: bool,
    }

    #[async_trait]
    impl XyDriver for ScriptedEngine {
        async fn run(&mut self, prompt: &str) -> EventStream {
            self.runs
                .lock()
                .map(|mut runs| runs.push(prompt.to_string()))
                .ok();
            let hold = self.hold_runs.clone();
            Box::pin(futures::stream::once(async move {
                if let Some(hold) = hold {
                    hold.notified().await;
                }
                XyEvent::AgentEnd {
                    reason: None,
                    messages: Vec::new(),
                }
            }))
        }

        async fn follow_up(&mut self, message: &str) -> Result<String, XyDriverError> {
            self.follow_ups
                .lock()
                .map(|mut queue| queue.push_back(message.to_string()))
                .ok();
            Ok(String::new())
        }

        async fn run_queued(&mut self) -> EventStream {
            let Some(head) = self
                .follow_ups
                .lock()
                .ok()
                .and_then(|mut queue| queue.pop_front())
            else {
                return Box::pin(futures::stream::empty());
            };
            self.run(&head).await
        }

        fn queue_items(&self) -> Vec<xylitol_plugin_sdk::session::QueueItem> {
            self.follow_ups
                .lock()
                .map(|queue| {
                    queue
                        .iter()
                        .map(|preview| xylitol_plugin_sdk::session::QueueItem {
                            id: String::new(),
                            kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                            preview: preview.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default()
        }

        fn abort(&self) {}

        fn current_model(&self) -> Option<ModelInfo> {
            Some(model_info())
        }

        fn available_models(&self) -> Vec<ModelInfo> {
            vec![model_info()]
        }

        fn thinking_level(&self) -> String {
            "off".into()
        }

        fn session_id(&self) -> Option<String> {
            Some("s0".into())
        }

        async fn estimate_context_tokens(
            &self,
        ) -> Result<xylitol_plugin_sdk::model::ContextTokenEstimate, XyDriverError> {
            Ok(Default::default())
        }

        fn get_commands(&self) -> Vec<CommandInfo> {
            Vec::new()
        }

        fn leaf_entry_id(&self) -> Option<String> {
            None
        }

        async fn loaded_resources_snapshot(&self) -> LoadedResourcesSnapshot {
            LoadedResourcesSnapshot::default()
        }

        fn is_tools_frozen(&self) -> bool {
            !self.unfrozen
        }

        async fn mcp_catalog(
            &mut self,
        ) -> Result<xylitol_plugin_sdk::mcp::McpCatalog, XyDriverError> {
            if self.mcp_fails {
                Err(XyDriverError::unsupported("mcp_catalog"))
            } else {
                Ok(Default::default())
            }
        }

        async fn mcp_resource_read(
            &mut self,
            _server: &str,
            _uri: &str,
        ) -> Result<xylitol_plugin_sdk::mcp::McpResourceContent, XyDriverError> {
            if self.mcp_fails {
                Err(XyDriverError::unsupported("mcp_resource_read"))
            } else {
                Ok(Default::default())
            }
        }

        async fn mcp_prompt_get(
            &mut self,
            _server: &str,
            _name: &str,
            _arguments: Value,
        ) -> Result<Value, XyDriverError> {
            if self.mcp_fails {
                Err(XyDriverError::unsupported("mcp_prompt_get"))
            } else {
                Ok(Value::Null)
            }
        }

        async fn mcp_oauth_start(
            &mut self,
            _server: &str,
        ) -> Result<xylitol_plugin_sdk::mcp::McpOAuthFlow, XyDriverError> {
            if self.mcp_fails {
                Err(XyDriverError::unsupported("mcp_oauth_start"))
            } else {
                Ok(xylitol_plugin_sdk::mcp::McpOAuthFlow {
                    flow_id: "flow-1".into(),
                    server: "srv".into(),
                    auth_url: "http://127.0.0.1:1/auth".into(),
                    redirect_uri: "http://127.0.0.1:1/callback".into(),
                    scopes: Vec::new(),
                    expires_at_ms: 1,
                })
            }
        }

        async fn mcp_oauth_cancel(&mut self, _flow_id: &str) -> Result<(), XyDriverError> {
            if self.mcp_fails {
                Err(XyDriverError::unsupported("mcp_oauth_cancel"))
            } else {
                Ok(())
            }
        }

        async fn mcp_oauth_status(
            &mut self,
            _flow_id: &str,
        ) -> Result<xylitol_plugin_sdk::mcp::McpOAuthStatus, XyDriverError> {
            if self.mcp_fails {
                Err(XyDriverError::unsupported("mcp_oauth_status"))
            } else {
                Ok(xylitol_plugin_sdk::mcp::McpOAuthStatus::Pending)
            }
        }
    }

    #[async_trait]
    impl OccupancyEngine for ScriptedEngine {
        async fn join_actor(&mut self) {}
        fn install_ask_tool(&mut self, _gateway: Arc<dyn xylitol_plugin_sdk::ask::AskUserGateway>) {
        }

        async fn bind_session(&mut self, _session_id: &str) -> Result<(), XyDriverError> {
            if self.bind_fails {
                Err(XyDriverError::unsupported("bind_session"))
            } else {
                Ok(())
            }
        }

        async fn restore_model(&mut self, _model_id: &str) -> Result<(), XyDriverError> {
            Ok(())
        }

        async fn switch_session(&mut self, _session_id: &str) -> Result<String, XyDriverError> {
            Ok("s0".into())
        }

        async fn select_model(&mut self, model_id: &str) -> Result<ModelInfo, XyDriverError> {
            self.selects
                .lock()
                .map(|mut selects| selects.push(model_id.to_string()))
                .ok();
            if self.select_fails {
                Err(XyDriverError::unsupported("select_model"))
            } else {
                Ok(model_info())
            }
        }

        fn model_provider(&self, _model_id: &str) -> Option<String> {
            None
        }

        async fn set_thinking_level(&mut self, level: String) -> Result<(), XyDriverError> {
            self.thinking_sets
                .lock()
                .map(|mut sets| sets.push(level.clone()))
                .ok();
            if self.thinking_fails {
                Err(XyDriverError::unsupported("set_thinking_level"))
            } else {
                Ok(())
            }
        }

        async fn ensure_tool_table_frozen(&mut self) {}

        async fn poll_tool_gate(&mut self) -> bool {
            self.unfrozen = false;
            true
        }

        async fn execute_command(&mut self, cmd: Command) -> Result<Value, XyDriverError> {
            match cmd {
                Command::FollowUp { message } => {
                    let _ = XyDriver::follow_up(self, &message).await;
                    Ok(Value::Null)
                }
                Command::Steer { message } => {
                    let _ = XyDriver::steer(self, &message).await;
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }
        }

        fn agent_cwd_for_test(&self) -> String {
            ".".into()
        }

        fn set_loop_middleware_scoped(
            &mut self,
            _registry: Option<Arc<xylitol_plugin_sdk::LoopMiddlewareRegistry>>,
            _scope: xylitol_plugin_sdk::LoopScope,
        ) {
        }
    }

    fn schedule_entry(created_at: i64, seconds: u64) -> SessionEntry {
        SessionEntry::Custom(CustomEntry {
            base: EntryBase {
                entry_type: "custom".into(),
                id: String::new(),
                parent_id: None,
                timestamp: 0,
            },
            custom_type: CUSTOM_TYPE_AUTOMATION.into(),
            data: json!({
                "kind": "schedule_defined",
                "schedule_id": "sched",
                "branch_id": "s0",
                "prompt": "poll",
                "cadence": {"type": "interval", "seconds": seconds},
                "max_ticks": 2,
                "created_at": created_at
            }),
        })
    }

    struct GateSink;

    #[async_trait::async_trait]
    impl xylitol_plugin_sdk::XyEventSink for GateSink {
        async fn emit(&self, _event: &XyEvent) {}
    }

    struct GateNoopModel;

    #[async_trait::async_trait]
    impl xylitol_plugin_sdk::XyModel for GateNoopModel {
        fn name(&self) -> &str {
            "gate-noop"
        }

        async fn generate_stream(
            &self,
            _messages: Vec<xylitol_plugin_sdk::message::XyLlmMessage>,
            _tools: &[xylitol_plugin_sdk::model::XyToolSchema],
            _stream: bool,
            _options: xylitol_plugin_sdk::generate::XyGenerateOptions,
        ) -> Result<xylitol_plugin_sdk::XyStream, xylitol_plugin_sdk::error::XyError> {
            Err(xylitol_plugin_sdk::error::XyError::provider(
                xylitol_plugin_sdk::error::XyProviderError {
                    message: "gate fixture model is not callable".into(),
                    ..Default::default()
                },
            ))
        }
    }

    struct StubFactoryForGate;

    impl OccupancyFactory for StubFactoryForGate {
        fn new_driver_at(&self, _workspace: &Path) -> Box<dyn OccupancyEngine> {
            Box::new(ScriptedEngine {
                runs: Arc::new(StdMutex::new(Vec::new())),
                ..Default::default()
            })
        }

        fn project_trusted(&self, _workspace: &Path) -> bool {
            true
        }

        fn default_model_id(&self) -> Option<String> {
            None
        }

        fn cwd(&self) -> PathBuf {
            PathBuf::from(".")
        }

        fn agent_dir(&self) -> PathBuf {
            PathBuf::from(".")
        }
    }

    fn gate_host_with(
        store: Arc<dyn XySessionStore>,
        factory: Arc<dyn OccupancyFactory>,
    ) -> Arc<HostState> {
        let ports = RuntimeBaseline {
            store,
            sink: Arc::new(GateSink),
            permission: xylitol_runtime::permission::allow_all_permission(),
            hook_bus: None,
            model_registry: xylitol_runtime::agent::ModelRegistry::new(),
            model_builder: Arc::new(|_| {
                Arc::new(GateNoopModel) as Arc<dyn xylitol_plugin_sdk::XyModel>
            }),
            cwd: ".".into(),
            steering_mode: xylitol_runtime::agent::capabilities::QueueMode::default(),
            follow_up_mode: xylitol_runtime::agent::capabilities::QueueMode::default(),
            compaction_settings: None,
            compaction_factory: xylitol_plugin_sdk::noop_compaction_factory(),
            tools: xylitol_runtime::agent::tools::ToolSet::empty(),
            system_prompt: None,
            context_files: Vec::new(),
            append_system_prompt: Vec::new(),
            skills: Vec::new(),
            batch_mode: xylitol_plugin_sdk::XyBatchMode::Sequential,
            obs_gate: xylitol_plugin_sdk::ObsGate::new(),
        };
        HostState::new(
            ports,
            ReloadBaseline {
                cwd: PathBuf::from("."),
                agent_dir: PathBuf::from("."),
                project_trusted: true,
                default_model_id: None,
                trust_audit: xylitol_runtime::TrustAuditConfig::default(),
            },
            factory,
            "gate-fallback".into(),
        )
    }

    fn gate_host() -> Arc<HostState> {
        gate_host_with(Arc::new(MemStore::new()), Arc::new(StubFactoryForGate))
    }

    struct FailingBindFactory;

    impl OccupancyFactory for FailingBindFactory {
        fn new_driver_at(&self, _workspace: &Path) -> Box<dyn OccupancyEngine> {
            Box::new(ScriptedEngine {
                bind_fails: true,
                ..Default::default()
            })
        }

        fn project_trusted(&self, _workspace: &Path) -> bool {
            true
        }

        fn default_model_id(&self) -> Option<String> {
            None
        }

        fn cwd(&self) -> PathBuf {
            PathBuf::from(".")
        }

        fn agent_dir(&self) -> PathBuf {
            PathBuf::from(".")
        }
    }

    async fn spin_until(condition: impl Fn() -> bool) {
        for _ in 0..64 {
            tokio::time::advance(Duration::from_millis(20)).await;
            tokio::task::yield_now().await;
            if condition() {
                return;
            }
        }
        panic!("condition not reached under paused time");
    }

    #[tokio::test(start_paused = true)]
    async fn linger_eviction_aborts_when_subscriber_binds_under_gate() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        host.ports
            .store
            .try_acquire_write_lock("s1")
            .expect("subscribe-style lock");
        host.clone().arm_test_linger();

        let gate = slot.eviction_gate.lock().await;
        on_last_subscriber_gone(&host, &slot, false).await;
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }

        let (_id, _rx) = subscribe(&slot).await;
        drop(gate);
        for _ in 0..32 {
            tokio::task::yield_now().await;
        }

        assert!(
            host.existing_slot("s1").await.is_some(),
            "a subscriber bound under the gate must abort linger eviction"
        );
        assert_eq!(HostState::live_subscriber_count(&slot).await, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn late_subscribe_after_linger_eviction_gets_fresh_watermarked_slot() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        for _ in 0..5 {
            slot.journal
                .lock()
                .await
                .append(xylitol_protocol::Event::TextDelta { text: "x".into() });
        }
        host.ports
            .store
            .try_acquire_write_lock("s1")
            .expect("subscribe-style lock");
        host.clone().arm_test_linger();
        on_last_subscriber_gone(&host, &slot, false).await;
        spin_until(|| {
            futures::executor::block_on(async { host.existing_slot("s1").await.is_none() })
        })
        .await;

        let (mux_tx, mux_rx) = mpsc::channel(32);
        let mux_id = host.register_unbound_mux(mux_tx).await;
        let result = gated_subscribe(
            &host,
            slot.clone(),
            "s1",
            0,
            Some(mux_id),
            WorkspaceSet::default(),
        )
        .await;
        assert!(result.ok, "late subscribe must succeed: {result:?}");

        let fresh = host.existing_slot("s1").await.expect("recreated slot");
        assert!(
            !Arc::ptr_eq(&fresh, &slot),
            "late subscribe must bind the recreated slot, never the evicted one"
        );
        assert!(
            fresh.subscribers.lock().await.contains_key(&mux_id),
            "the mux must be bound on the fresh slot"
        );
        assert_eq!(
            fresh.journal.lock().await.next_seq(),
            6,
            "the fresh slot must resume from the preserved watermark"
        );
        drop(mux_rx);
    }

    #[tokio::test(start_paused = true)]
    async fn automation_timer_runs_scheduled_prompt() {
        let slot = slot();
        let store = Arc::new(MemStore::new());
        store
            .append_session_entry("s0", &schedule_entry(Local::now().timestamp() - 1, 1))
            .await
            .expect("schedule");
        let runs = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            runs: runs.clone(),
            ..Default::default()
        }));
        let (_id, _rx) = subscribe(&slot).await;
        let engine = Arc::new(Mutex::new(AutomationEngine::new(store, "s0")));
        let task = tokio::spawn(automation_loop(gate_host(), slot.clone(), engine));
        for _ in 0..16 {
            if !runs.lock().map(|runs| runs.is_empty()).unwrap_or(true) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(
            runs.lock().map(|runs| runs.clone()).unwrap_or_default(),
            vec!["poll".to_string()]
        );
        task.abort();
    }

    const MCP_UNARY_METHODS: [&str; 6] = [
        METHOD_MCP_CATALOG,
        METHOD_MCP_RESOURCE_READ,
        METHOD_MCP_PROMPT_GET,
        METHOD_MCP_OAUTH_START,
        METHOD_MCP_OAUTH_CANCEL,
        METHOD_MCP_OAUTH_STATUS,
    ];

    fn mcp_unary_payload() -> Value {
        json!({
            "server": "srv",
            "uri": "file:///notes",
            "name": "notes",
            "flow_id": "flow-1"
        })
    }

    async fn wait_for_turn_settled(
        slot: &SessionSlot,
        runs: &Arc<StdMutex<Vec<String>>>,
        expected: usize,
    ) {
        for _ in 0..128 {
            let ready = runs.lock().map(|r| r.len() >= expected).unwrap_or(false)
                && !slot.turn_inflight_active();
            if ready {
                return;
            }
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_millis(5)).await;
        }
        panic!("prompt turn did not settle at {expected} run(s)");
    }

    #[tokio::test]
    async fn get_state_reports_whether_a_turn_is_still_running() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let state = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            xylitol_protocol::registry::METHOD_GET_STATE,
            json!({}),
            Path::new("."),
            None,
        )
        .await;
        assert!(state.ok, "get_state must answer: {:?}", state.error);
        assert_eq!(
            state
                .value
                .as_ref()
                .and_then(|v| v.get("inflight"))
                .and_then(Value::as_bool),
            Some(false),
            "an idle host must report no turn in flight: {:?}",
            state.value
        );

        slot.mark_run_inflight_for_test(true);
        let busy = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            xylitol_protocol::registry::METHOD_GET_STATE,
            json!({}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(
            busy.value
                .as_ref()
                .and_then(|v| v.get("inflight"))
                .and_then(Value::as_bool),
            Some(true),
            "a running turn must be observable so clients can keep following: {:?}",
            busy.value
        );
    }

    #[tokio::test(start_paused = true)]
    async fn clean_prune_does_not_evict_other_slots_in_grace() {
        let host = gate_host();
        host.clone().arm_test_linger();
        let slot_a = host.slot("s1").await;
        let slot_b = host.slot("s2").await;
        let (mux_a, _rx_a) = subscribe(&slot_a).await;
        host.ports
            .store
            .try_acquire_write_lock("s1")
            .expect("lock s1");
        host.ports
            .store
            .try_acquire_write_lock("s2")
            .expect("lock s2");

        on_last_subscriber_gone(&host, &slot_b, false).await;
        prune_mux_and_maybe_release(&host, mux_a, true).await;

        assert!(
            host.existing_slot("s1").await.is_none(),
            "the cleanly closed mux must release its own slot"
        );
        assert!(
            host.existing_slot("s2").await.is_some(),
            "an unrelated slot in grace must not be evicted by another mux's clean close"
        );
    }
    #[tokio::test(start_paused = true)]
    async fn follow_up_while_idle_starts_its_own_turn_in_arrival_order() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        let follow_ups = Arc::new(StdMutex::new(VecDeque::new()));
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            runs: runs.clone(),
            follow_ups: follow_ups.clone(),
            ..Default::default()
        }));
        let (_id, _rx) = subscribe(&slot).await;
        for (index, text) in ["t1", "t2", "t3"].into_iter().enumerate() {
            let result = dispatch_session_unary(
                &host,
                &slot,
                "s1",
                xylitol_protocol::registry::METHOD_FOLLOW_UP,
                json!({ "message": text }),
                Path::new("."),
                None,
            )
            .await;
            assert!(result.ok, "follow_up {text} must be accepted");
            wait_for_turn_settled(&slot, &runs, index + 1).await;
        }
        assert_eq!(
            runs.lock().map(|r| r.clone()).unwrap_or_default(),
            vec!["t1".to_string(), "t2".to_string(), "t3".to_string()],
            "the host must run idle follow-ups itself, one turn each, FIFO"
        );
        assert!(
            follow_ups.lock().map(|q| q.is_empty()).unwrap_or(false),
            "no follow-up may be left behind"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn follow_up_enqueued_mid_run_is_picked_up_at_turn_teardown() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        let follow_ups = Arc::new(StdMutex::new(VecDeque::new()));
        let release = Arc::new(tokio::sync::Notify::new());
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            runs: runs.clone(),
            follow_ups: follow_ups.clone(),
            hold_runs: Some(release.clone()),
            ..Default::default()
        }));
        let (_id, _rx) = subscribe(&slot).await;
        let send = |host: Arc<HostState>, text: &'static str| {
            let slot = slot.clone();
            async move {
                dispatch_session_unary(
                    &host,
                    &slot,
                    "s1",
                    xylitol_protocol::registry::METHOD_FOLLOW_UP,
                    json!({ "message": text }),
                    Path::new("."),
                    None,
                )
                .await
            }
        };
        send(host.clone(), "t1").await;
        for _ in 0..128 {
            if runs.lock().map(|r| !r.is_empty()).unwrap_or(false) {
                break;
            }
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_millis(5)).await;
        }
        assert_eq!(
            runs.lock().map(|r| r.clone()).unwrap_or_default(),
            vec!["t1".to_string()],
            "the head follow-up must start its own turn"
        );
        send(host.clone(), "t2").await;
        assert_eq!(
            runs.lock().map(|r| r.clone()).unwrap_or_default(),
            vec!["t1".to_string()],
            "a follow-up enqueued mid-run must wait for the turn boundary"
        );
        release.notify_one();
        for _ in 0..128 {
            if runs.lock().map(|r| r.len() >= 2).unwrap_or(false) {
                break;
            }
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_millis(5)).await;
        }
        assert_eq!(
            runs.lock().map(|r| r.clone()).unwrap_or_default(),
            vec!["t1".to_string(), "t2".to_string()],
            "the pump teardown must wake the queued follow-up"
        );
        release.notify_one();
        wait_for_turn_settled(&slot, &runs, 2).await;
        assert_eq!(
            runs.lock().map(|r| r.clone()).unwrap_or_default(),
            vec!["t1".to_string(), "t2".to_string()],
            "the pump teardown must wake the queued follow-up"
        );
    }

    #[tokio::test]
    async fn dispatch_subscribe_without_session_id_is_rejected() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "",
            METHOD_SUBSCRIBE,
            json!({}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(
            result,
            RpcResult::error("invalid_input", "subscribe requires session_id")
        );
    }

    #[tokio::test]
    async fn dispatch_prompt_without_message_is_rejected() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(result, RpcResult::error("invalid_input", "missing message"));
    }

    #[tokio::test(start_paused = true)]
    async fn dispatch_prompt_parses_mcp_contexts_for_both_payloads() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            runs: runs.clone(),
            ..Default::default()
        }));
        let (_id, _rx) = subscribe(&slot).await;
        let with_contexts = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({
                "message": "with contexts",
                "contexts": [
                    {"server": "srv", "uri": "file:///notes", "text": "notes"}
                ]
            }),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(
            with_contexts,
            RpcResult::ok_value(json!({"session_id": "s1"}))
        );
        wait_for_turn_settled(&slot, &runs, 1).await;
        let with_garbage_contexts = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({"message": "without contexts", "contexts": "garbage"}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(
            with_garbage_contexts,
            RpcResult::ok_value(json!({"session_id": "s1"}))
        );
        wait_for_turn_settled(&slot, &runs, 2).await;
        assert_eq!(
            runs.lock().map(|r| r.clone()).unwrap_or_default(),
            vec!["with contexts".to_string(), "without contexts".to_string()]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn dispatch_prompt_reports_failed_model_and_thinking_selection() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            runs: runs.clone(),
            select_fails: true,
            thinking_fails: true,
            ..Default::default()
        }));
        let (_id, _rx) = subscribe(&slot).await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({"message": "m", "model_id": "missing", "thinking_level": "high"}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(result, RpcResult::ok_value(json!({"session_id": "s1"})));
        wait_for_turn_settled(&slot, &runs, 1).await;
    }

    fn recording_engine(
        runs: Arc<StdMutex<Vec<String>>>,
        selects: Arc<StdMutex<Vec<String>>>,
        thinking_sets: Arc<StdMutex<Vec<String>>>,
    ) -> ScriptedEngine {
        ScriptedEngine {
            runs,
            selects,
            thinking_sets,
            ..Default::default()
        }
    }

    fn recorded(lock: &Arc<StdMutex<Vec<String>>>) -> Vec<String> {
        lock.lock().map(|values| values.clone()).unwrap_or_default()
    }

    #[tokio::test(start_paused = true)]
    async fn dispatch_prompt_missing_keys_apply_defaults() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        let selects = Arc::new(StdMutex::new(Vec::new()));
        let thinking_sets = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(recording_engine(
            runs.clone(),
            selects.clone(),
            thinking_sets.clone(),
        )));
        let (_id, _rx) = subscribe(&slot).await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({ "message": "m" }),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(result, RpcResult::ok_value(json!({ "session_id": "s1" })));
        wait_for_turn_settled(&slot, &runs, 1).await;
        assert_eq!(recorded(&selects), Vec::<String>::new());
        assert_eq!(recorded(&thinking_sets), Vec::<String>::new());
        assert_eq!(*runs.lock().expect("runs"), vec!["m".to_string()]);
    }

    #[tokio::test]
    async fn dispatch_prompt_empty_message_is_rejected() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({ "message": "" }),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(result, RpcResult::error("invalid_input", "missing message"));
    }

    #[tokio::test(start_paused = true)]
    async fn dispatch_prompt_invalid_contexts_fall_back_empty() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(recording_engine(
            runs.clone(),
            Arc::new(StdMutex::new(Vec::new())),
            Arc::new(StdMutex::new(Vec::new())),
        )));
        let (_id, _rx) = subscribe(&slot).await;
        for (idx, contexts) in [json!("garbage"), json!(123), json!(null)]
            .into_iter()
            .enumerate()
        {
            let result = dispatch_session_unary(
                &host,
                &slot,
                "s1",
                METHOD_PROMPT,
                json!({ "message": "m", "contexts": contexts }),
                Path::new("."),
                None,
            )
            .await;
            assert_eq!(
                result,
                RpcResult::ok_value(json!({ "session_id": "s1" })),
                "contexts case {idx}"
            );
            wait_for_turn_settled(&slot, &runs, idx + 1).await;
        }
        assert_eq!(
            *runs.lock().expect("runs"),
            vec!["m".to_string(), "m".to_string(), "m".to_string()]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn dispatch_prompt_trims_model_and_thinking() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        let selects = Arc::new(StdMutex::new(Vec::new()));
        let thinking_sets = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(recording_engine(
            runs.clone(),
            selects.clone(),
            thinking_sets.clone(),
        )));
        let (_id, _rx) = subscribe(&slot).await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({ "message": "m", "model_id": "  fast  ", "thinking_level": "  hi " }),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(result, RpcResult::ok_value(json!({ "session_id": "s1" })));
        wait_for_turn_settled(&slot, &runs, 1).await;
        assert_eq!(recorded(&selects), vec!["fast".to_string()]);
        assert_eq!(recorded(&thinking_sets), vec!["hi".to_string()]);
    }

    #[tokio::test(start_paused = true)]
    async fn dispatch_prompt_filters_blank_model_and_thinking() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        let selects = Arc::new(StdMutex::new(Vec::new()));
        let thinking_sets = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(recording_engine(
            runs.clone(),
            selects.clone(),
            thinking_sets.clone(),
        )));
        let (_id, _rx) = subscribe(&slot).await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({ "message": "m", "model_id": "   ", "thinking_level": "\t" }),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(result, RpcResult::ok_value(json!({ "session_id": "s1" })));
        wait_for_turn_settled(&slot, &runs, 1).await;
        assert_eq!(recorded(&selects), Vec::<String>::new());
        assert_eq!(recorded(&thinking_sets), Vec::<String>::new());
    }

    #[tokio::test]
    async fn dispatch_subscribe_tolerates_missing_or_wrong_typed_last_seq() {
        let host = gate_host();
        let missing = dispatch_session_unary(
            &host,
            &host.slot("s-sub-a").await,
            "s-sub-a",
            METHOD_SUBSCRIBE,
            json!({ "session_id": "s-sub-a" }),
            Path::new("."),
            None,
        )
        .await;
        let wrong_typed = dispatch_session_unary(
            &host,
            &host.slot("s-sub-b").await,
            "s-sub-b",
            METHOD_SUBSCRIBE,
            json!({ "session_id": "s-sub-b", "last_seq": "bogus" }),
            Path::new("."),
            None,
        )
        .await;
        assert!(missing.ok, "missing last_seq must default: {missing:?}");
        assert!(
            wrong_typed.ok,
            "wrong-typed last_seq must default: {wrong_typed:?}"
        );
    }

    #[test]
    fn session_id_from_payload_tolerates_missing_empty_and_wrong_typed() {
        let host = gate_host();
        assert_eq!(host.session_id_from_payload(&json!({})), "gate-fallback");
        assert_eq!(
            host.session_id_from_payload(&json!({ "session_id": "" })),
            "gate-fallback"
        );
        assert_eq!(
            host.session_id_from_payload(&json!({ "session_id": 7 })),
            "gate-fallback"
        );
        assert_eq!(
            host.session_id_from_payload(&json!({ "session_id": "explicit" })),
            "explicit"
        );
    }

    #[test]
    fn parse_workspaces_filters_non_string_items_and_wrong_typed_cwd() {
        let (primary, additional) =
            parse_workspaces(&json!({ "workspaces": ["/a/project", 7, null, "   "] }));
        assert_eq!(primary, Some(PathBuf::from("/a/project")));
        assert!(additional.is_empty());

        let (primary, _) = parse_workspaces(&json!({ "workspaces": "not-a-list", "cwd": 7 }));
        assert_eq!(primary, None);
    }

    #[test]
    fn stage_import_staging_matches_key_presence_not_null() {
        let (_, _, import_temp) = stage_payload(
            METHOD_IMPORT_JSONL,
            json!({ "input_path": null, "content": "x" }),
        )
        .expect("stage");
        assert!(
            import_temp.is_none(),
            "explicit null input_path MUST NOT stage import"
        );

        let (_, _, import_temp) =
            stage_payload(METHOD_IMPORT_JSONL, json!({ "input_path": null })).expect("stage");
        assert!(
            import_temp.is_none(),
            "missing content MUST NOT stage import"
        );

        let (_, _, import_temp) =
            stage_payload(METHOD_IMPORT_JSONL, json!({ "content": "x" })).expect("stage");
        let temp = import_temp.expect("content-only import MUST stage a temp file");
        assert!(temp.exists(), "staged import temp MUST be written");
        std::fs::remove_file(&temp).expect("test MUST clean its staging temp");
    }

    #[tokio::test]
    async fn defer_runtime_setting_parses_missing_and_wrong_typed_keys() {
        let host = gate_host();
        let slot = host.slot("s-defer").await;
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine::default()));
        let missing_model = defer_runtime_setting(&slot, "set_model", &json!({})).await;
        assert_eq!(
            missing_model,
            RpcResult::error("not_found", "model not found: ")
        );
        let wrong_typed_model =
            defer_runtime_setting(&slot, "set_model", &json!({ "model_id": 7 })).await;
        assert_eq!(
            wrong_typed_model,
            RpcResult::error("not_found", "model not found: ")
        );
        let missing_level = defer_runtime_setting(&slot, "set_thinking_level", &json!({})).await;
        assert_eq!(
            missing_level,
            RpcResult::error("invalid_input", "empty thinking level")
        );
        let cycle = defer_runtime_setting(&slot, "cycle_model", &json!({})).await;
        assert_eq!(cycle, RpcResult::ok_value(model_data(&model_info())));
    }

    #[tokio::test]
    async fn dispatch_arm_tool_freeze_returns_snapshot_when_already_frozen() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine::default()));
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_ARM_TOOL_FREEZE,
            json!({}),
            Path::new("."),
            None,
        )
        .await;
        assert!(result.ok, "arm must succeed: {result:?}");
        assert!(result.value.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn dispatch_arm_tool_freeze_polls_gate_until_frozen() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        let runs = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            runs,
            unfrozen: true,
            ..Default::default()
        }));
        let (_id, mut rx) = subscribe(&slot).await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_ARM_TOOL_FREEZE,
            json!({}),
            Path::new("."),
            None,
        )
        .await;
        assert!(result.ok, "arm must succeed: {result:?}");
        let watch_push = rx.recv().await.expect("watch push");
        let gate_push = rx.recv().await.expect("gate push");
        assert_eq!(watch_push.method, SESSION_RESOURCES);
        assert_eq!(gate_push.method, SESSION_RESOURCES);
    }

    #[tokio::test]
    async fn dispatch_persist_trust_maps_modes_and_reports_unknown_mode() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine::default()));
        for mode in ["trust_parent", "deny"] {
            let result = dispatch_session_unary(
                &host,
                &slot,
                "s1",
                METHOD_PERSIST_TRUST,
                json!({"mode": mode}),
                Path::new("."),
                None,
            )
            .await;
            assert!(
                !result.ok,
                "{mode} must surface the driver error: {result:?}"
            );
        }
        let unknown = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PERSIST_TRUST,
            json!({"mode": "weird"}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(
            unknown,
            RpcResult::error("invalid_input", "unknown trust mode: weird")
        );
    }

    #[tokio::test]
    async fn dispatch_mcp_unary_methods_report_missing_writer_engine() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        for method in MCP_UNARY_METHODS {
            let result = dispatch_session_unary(
                &host,
                &slot,
                "s1",
                method,
                mcp_unary_payload(),
                Path::new("."),
                None,
            )
            .await;
            if method == METHOD_MCP_CATALOG {
                assert!(
                    result.ok,
                    "mcp_catalog reads through a reader driver and needs no writer engine: {result:?}"
                );
                continue;
            }
            assert_eq!(
                result,
                RpcResult::error("unavailable", "no writer engine"),
                "method {method}"
            );
        }
    }

    #[tokio::test]
    async fn dispatch_mcp_unary_methods_reach_the_writer_engine() {
        let host = gate_host();
        let slot = host.slot("s1").await;
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine::default()));
        for method in MCP_UNARY_METHODS {
            let result = dispatch_session_unary(
                &host,
                &slot,
                "s1",
                method,
                mcp_unary_payload(),
                Path::new("."),
                None,
            )
            .await;
            assert!(result.ok, "{method} must succeed: {result:?}");
        }
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            mcp_fails: true,
            ..Default::default()
        }));
        for method in MCP_UNARY_METHODS {
            let result = dispatch_session_unary(
                &host,
                &slot,
                "s1",
                method,
                mcp_unary_payload(),
                Path::new("."),
                None,
            )
            .await;
            if method == METHOD_MCP_CATALOG {
                assert!(
                    result.ok,
                    "mcp_catalog goes through a reader driver, not the stubbed writer: {result:?}"
                );
                continue;
            }
            assert!(
                !result.ok,
                "{method} must surface the driver error: {result:?}"
            );
        }
    }

    #[tokio::test]
    async fn dispatch_rejects_prompt_and_trust_when_write_lock_is_held() {
        let host = gate_host_with(
            Arc::new(WriteHeldStore {
                inner: MemStore::new(),
            }),
            Arc::new(StubFactoryForGate),
        );
        let slot = host.slot("s1").await;
        let prompt = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PROMPT,
            json!({"message": "m"}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(
            prompt,
            RpcResult::error(
                "session_write_held",
                "session s1 is being written by another process"
            )
        );
        let trust = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_PERSIST_TRUST,
            json!({"mode": "deny"}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(
            trust,
            RpcResult::error(
                "session_write_held",
                "session s1 is being written by another process"
            )
        );
    }

    #[tokio::test]
    async fn dispatch_arm_tool_freeze_reports_missing_engine_after_failed_bind() {
        let host = gate_host_with(Arc::new(MemStore::new()), Arc::new(FailingBindFactory));
        let slot = host.slot("s1").await;
        let result = dispatch_session_unary(
            &host,
            &slot,
            "s1",
            METHOD_ARM_TOOL_FREEZE,
            json!({}),
            Path::new("."),
            None,
        )
        .await;
        assert_eq!(result, RpcResult::error("unavailable", "no writer engine"));
    }

    #[tokio::test(start_paused = true)]
    async fn automation_loop_survives_admit_errors_without_running() {
        let slot = slot();
        let runs = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            runs: runs.clone(),
            ..Default::default()
        }));
        let engine = Arc::new(Mutex::new(AutomationEngine::new(
            Arc::new(LeafLoadFailStore),
            "s0",
        )));
        let task = tokio::spawn(automation_loop(gate_host(), slot.clone(), engine));
        for _ in 0..8 {
            tokio::time::advance(Duration::from_millis(1100)).await;
            tokio::task::yield_now().await;
        }
        assert!(
            runs.lock().map(|r| r.is_empty()).unwrap_or(false),
            "a failing admit must never run automation"
        );
        assert!(
            !task.is_finished(),
            "the loop must keep polling after admit errors"
        );
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn mcp_resources_watch_waits_for_driver_then_pushes_once() {
        log::set_max_level(log::LevelFilter::Debug);
        let slot = slot();
        let (_id, mut rx) = subscribe(&slot).await;
        slot.ensure_mcp_resources_watch();
        for _ in 0..8 {
            tokio::time::advance(Duration::from_millis(20)).await;
            tokio::task::yield_now().await;
        }
        let runs = Arc::new(StdMutex::new(Vec::new()));
        *slot.driver.lock().await = Some(Box::new(ScriptedEngine {
            runs,
            ..Default::default()
        }));
        let note = rx.recv().await.expect("resources push");
        assert_eq!(note.method, SESSION_RESOURCES);
        assert_eq!(note.params["session_id"], "s0");
        drop(slot);
        for _ in 0..8 {
            tokio::time::advance(Duration::from_millis(20)).await;
            tokio::task::yield_now().await;
        }
    }
}
