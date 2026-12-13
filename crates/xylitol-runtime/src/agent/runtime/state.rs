use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

use crate::agent::capabilities::ActiveTurnBinding;
use xylitol_plugin_sdk::message::AgentPart;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TurnId(u64);

impl TurnId {
    #[cfg(test)]
    pub(crate) fn from_raw_for_test(raw: u64) -> Self {
        Self(raw)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuntimeControlError {
    #[error("agent run already active")]
    Busy,
    #[error("no session bound; call bind_session first")]
    NoSession,
    #[error("cannot rebind session while a run is active or queued")]
    SessionBusy,
}

impl RuntimeControlError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Busy | Self::SessionBusy => "Busy",
            Self::NoSession => "NoSession",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimePhase {
    Idle,
    Starting(TurnId),
    Streaming(TurnId),
    Cancelling(TurnId),
}

impl RuntimePhase {
    pub fn is_idle(self) -> bool {
        matches!(self, Self::Idle)
    }

    pub fn active_turn_id(self) -> Option<TurnId> {
        match self {
            Self::Idle => None,
            Self::Starting(id) | Self::Streaming(id) | Self::Cancelling(id) => Some(id),
        }
    }
}

#[derive(Clone)]
pub struct FrozenRootConfig {
    pub user_parts: Vec<AgentPart>,
    pub system_prompt: Option<String>,
    pub tools: crate::agent::tools::ToolSet,
    pub hooks: crate::agent::runtime::AgentHooks,
    pub batch_mode: xylitol_plugin_sdk::XyBatchMode,
    pub skills: Vec<xylitol_plugin_sdk::resource::SkillInfo>,
    pub compaction_settings: crate::agent::compaction::CompactionSettings,
    pub compaction: std::sync::Arc<dyn crate::agent::compaction::XyCompaction>,
    pub permission: std::sync::Arc<dyn xylitol_plugin_sdk::XyPermission>,
    pub hook_bus: Option<std::sync::Arc<dyn xylitol_plugin_sdk::XyHookBus>>,
    pub cwd: String,
    pub workspaces: Vec<String>,
    pub pending_prepare: Option<xylitol_plugin_sdk::SessionPrepareSnapshot>,
    pub loop_chain: xylitol_plugin_sdk::LoopChain,
    pub queued_head: Option<crate::agent::capabilities::QueuedItem>,
}

struct ActiveTurnSlot {
    turn_id: TurnId,
    binding: ActiveTurnBinding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEvent {
    Begin,
    StreamStarted(TurnId),
    Cancel,
    Finish(TurnId),
}

#[derive(Clone)]
pub enum TurnTransition {
    Began {
        turn_id: TurnId,
        cancel: CancellationToken,
    },
    Streaming,
    Cancelling,
    Finished,
    Rejected,
}

pub struct TurnCoordinator {
    next_id: u64,
    phase: RuntimePhase,
    cancel: Option<(TurnId, CancellationToken)>,
    active_turn: Option<ActiveTurnSlot>,
    turn_in_flight: bool,
}

impl Default for TurnCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl TurnCoordinator {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            phase: RuntimePhase::Idle,
            cancel: None,
            active_turn: None,
            turn_in_flight: false,
        }
    }

    pub fn phase(&self) -> RuntimePhase {
        self.phase
    }

    pub fn is_executing(&self) -> bool {
        !self.phase.is_idle()
    }

    pub fn has_work(&self) -> bool {
        self.is_executing()
    }

    pub fn allocate_turn_id(&mut self) -> TurnId {
        let id = TurnId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    // @llmanspec:req:r2905#阶段转换矩阵
    pub fn transition(&mut self, event: TurnEvent) -> TurnTransition {
        match event {
            TurnEvent::Begin => {
                if !self.phase.is_idle() {
                    return TurnTransition::Rejected;
                }
                let turn_id = self.allocate_turn_id();
                let token = CancellationToken::new();
                self.phase = RuntimePhase::Starting(turn_id);
                self.cancel = Some((turn_id, token.clone()));
                self.turn_in_flight = false;
                TurnTransition::Began {
                    turn_id,
                    cancel: token,
                }
            }
            TurnEvent::StreamStarted(turn_id) => match self.phase {
                RuntimePhase::Starting(active) | RuntimePhase::Streaming(active)
                    if active == turn_id =>
                {
                    self.phase = RuntimePhase::Streaming(turn_id);
                    TurnTransition::Streaming
                }
                _ => TurnTransition::Rejected,
            },
            TurnEvent::Cancel => {
                let Some((turn_id, token)) = self.cancel.as_ref() else {
                    return TurnTransition::Rejected;
                };
                let turn_id = *turn_id;
                match self.phase {
                    RuntimePhase::Starting(active) | RuntimePhase::Streaming(active)
                        if active == turn_id =>
                    {
                        token.cancel();
                        self.phase = RuntimePhase::Cancelling(turn_id);
                        TurnTransition::Cancelling
                    }
                    RuntimePhase::Cancelling(active) if active == turn_id => {
                        token.cancel();
                        TurnTransition::Cancelling
                    }
                    _ => TurnTransition::Rejected,
                }
            }
            TurnEvent::Finish(turn_id) => {
                if self.phase.active_turn_id() != Some(turn_id) {
                    return TurnTransition::Finished;
                }
                self.clear_active_turn_if(turn_id);
                if self.cancel.as_ref().is_some_and(|(id, _)| *id == turn_id) {
                    self.cancel = None;
                }
                self.phase = RuntimePhase::Idle;
                TurnTransition::Finished
            }
        }
    }

    pub fn try_begin_immediate(&mut self) -> Option<(TurnId, CancellationToken)> {
        match self.transition(TurnEvent::Begin) {
            TurnTransition::Began { turn_id, cancel } => Some((turn_id, cancel)),
            _ => None,
        }
    }

    pub fn mark_streaming(&mut self, turn_id: TurnId) {
        let _ = self.transition(TurnEvent::StreamStarted(turn_id));
    }

    pub fn cancel_active(&mut self) -> bool {
        matches!(
            self.transition(TurnEvent::Cancel),
            TurnTransition::Cancelling
        )
    }

    pub fn set_turn_in_flight(&mut self, in_flight: bool) {
        self.turn_in_flight = in_flight;
    }

    pub fn turn_in_flight(&self) -> bool {
        self.turn_in_flight
    }

    pub fn rearm_cancel_after_abort(&mut self, turn_id: TurnId) -> Option<CancellationToken> {
        if self.phase.active_turn_id() != Some(turn_id) {
            return None;
        }
        let token = CancellationToken::new();
        self.cancel = Some((turn_id, token.clone()));
        if matches!(self.phase, RuntimePhase::Cancelling(_)) {
            self.phase = RuntimePhase::Streaming(turn_id);
        }
        Some(token)
    }

    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel
            .as_ref()
            .map(|(_, t)| t.clone())
            .unwrap_or_default()
    }

    pub fn set_active_turn(&mut self, turn_id: TurnId, binding: ActiveTurnBinding) {
        if self.phase.active_turn_id() == Some(turn_id) {
            self.active_turn = Some(ActiveTurnSlot { turn_id, binding });
        }
    }

    pub fn clear_active_turn_if(&mut self, turn_id: TurnId) {
        if self
            .active_turn
            .as_ref()
            .is_some_and(|s| s.turn_id == turn_id)
        {
            self.active_turn = None;
        }
    }

    pub fn inflight_turn_binding(&self) -> Option<ActiveTurnBinding> {
        self.active_turn.as_ref().map(|s| s.binding.clone())
    }

    pub fn has_active_turn(&self) -> bool {
        self.active_turn.is_some()
    }

    pub fn finish_turn(&mut self, turn_id: TurnId) -> bool {
        if self.phase.active_turn_id() != Some(turn_id) {
            return false;
        }
        matches!(
            self.transition(TurnEvent::Finish(turn_id)),
            TurnTransition::Finished
        )
    }
}

#[derive(Clone, Default)]
pub struct SharedTurnCoordinator {
    inner: Arc<Mutex<TurnCoordinator>>,
}

impl SharedTurnCoordinator {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(TurnCoordinator::new())),
        }
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, TurnCoordinator> {
        crate::utils::lock_mutex(&self.inner)
    }

    pub fn phase(&self) -> RuntimePhase {
        self.with(|c| c.phase())
    }

    pub fn with<R>(&self, f: impl FnOnce(&TurnCoordinator) -> R) -> R {
        f(&self.lock())
    }

    pub fn with_mut<R>(&self, f: impl FnOnce(&mut TurnCoordinator) -> R) -> R {
        f(&mut self.lock())
    }
}

pub struct TurnLease {
    coordinator: SharedTurnCoordinator,
    turn_id: TurnId,
    queues: Option<std::sync::Arc<crate::agent::capabilities::AsyncQueueRuntime>>,
    finished: bool,
}

impl TurnLease {
    pub fn new(
        coordinator: SharedTurnCoordinator,
        turn_id: TurnId,
        queues: Option<std::sync::Arc<crate::agent::capabilities::AsyncQueueRuntime>>,
    ) -> Self {
        Self {
            coordinator,
            turn_id,
            queues,
            finished: false,
        }
    }

    pub fn cancel(&mut self) {
        if self.finished {
            return;
        }
        if let Some(queues) = &self.queues {
            crate::utils::lock_mutex(&queues.steer).clear();
        }
        self.coordinator.with_mut(|c| c.cancel_active());
        self.finish();
    }

    pub fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        if let Some(queues) = &self.queues {
            queues.unbind_event_tx(self.turn_id);
        }
        let _activated = self.coordinator.with_mut(|c| c.finish_turn(self.turn_id));
    }
}

impl Drop for TurnLease {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let phase_id = self.coordinator.with(|c| c.phase().active_turn_id());
        if phase_id != Some(self.turn_id) {
            self.finished = true;
            return;
        }
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_path_try_begin_only_when_idle() {
        let mut c = TurnCoordinator::new();
        let (id, _) = c.try_begin_immediate().expect("first");
        assert!(c.try_begin_immediate().is_none());
        assert_eq!(c.phase().active_turn_id(), Some(id));
        assert!(c.finish_turn(id));
        assert!(!c.has_work());
        assert!(c.try_begin_immediate().is_some());
    }

    #[test]
    fn mark_streaming_does_not_overwrite_cancelling() {
        let mut c = TurnCoordinator::new();
        let (id, _) = c.try_begin_immediate().expect("idle begin");
        c.mark_streaming(id);
        assert!(c.cancel_active());
        assert_eq!(c.phase(), RuntimePhase::Cancelling(id));
        c.mark_streaming(id);
        assert_eq!(
            c.phase(),
            RuntimePhase::Cancelling(id),
            "mark_streaming must not overwrite Cancelling"
        );
        assert!(c.finish_turn(id));
        assert_eq!(c.phase(), RuntimePhase::Idle);
    }

    #[test]
    fn transition_closed_set_guards_stale_and_busy() {
        let mut c = TurnCoordinator::new();
        let stale = TurnId::from_raw_for_test(99);
        assert!(matches!(
            c.transition(TurnEvent::StreamStarted(stale)),
            TurnTransition::Rejected
        ));
        assert!(matches!(
            c.transition(TurnEvent::Cancel),
            TurnTransition::Rejected
        ));
        let (id, _) = c.try_begin_immediate().expect("idle begin");
        assert_eq!(c.phase(), RuntimePhase::Starting(id));
        assert!(c.try_begin_immediate().is_none(), "busy begin rejected");
        assert!(matches!(
            c.transition(TurnEvent::StreamStarted(stale)),
            TurnTransition::Rejected
        ));
        c.mark_streaming(id);
        assert_eq!(c.phase(), RuntimePhase::Streaming(id));
        c.mark_streaming(id);
        assert_eq!(c.phase(), RuntimePhase::Streaming(id));
        assert!(!c.finish_turn(stale));
        assert_eq!(c.phase(), RuntimePhase::Streaming(id));
        assert!(c.finish_turn(id));
        assert_eq!(c.phase(), RuntimePhase::Idle);
    }

    #[test]
    fn rearm_after_abort_issues_fresh_token_and_restores_streaming() {
        let mut c = TurnCoordinator::new();
        let (id, token) = c.try_begin_immediate().unwrap();
        c.mark_streaming(id);
        assert!(c.cancel_active());
        assert!(token.is_cancelled());
        let fresh = c.rearm_cancel_after_abort(id).expect("rearm");
        assert_eq!(c.phase(), RuntimePhase::Streaming(id));
        assert!(!fresh.is_cancelled());
        assert!(!c.cancel_token().is_cancelled());
        c.cancel_active();
        assert!(fresh.is_cancelled());
        c.finish_turn(id);
        assert!(c.rearm_cancel_after_abort(id).is_none());
        assert_eq!(c.phase(), RuntimePhase::Idle);
    }

    #[test]
    fn turn_in_flight_resets_on_begin_and_tracks_probe() {
        let mut c = TurnCoordinator::new();
        assert!(!c.turn_in_flight());
        c.set_turn_in_flight(true);
        assert!(c.turn_in_flight());
        let (id, _) = c.try_begin_immediate().unwrap();
        assert!(
            !c.turn_in_flight(),
            "a fresh begin starts with no turn in flight"
        );
        c.finish_turn(id);
        c.set_turn_in_flight(true);
        c.set_turn_in_flight(false);
        assert!(!c.turn_in_flight());
    }

    #[test]
    fn stale_finish_does_not_clear_newer_run() {
        let mut c = TurnCoordinator::new();
        let (old, _) = c.try_begin_immediate().unwrap();
        assert!(c.cancel_active());
        assert!(c.finish_turn(old));
        let (new, _) = c.try_begin_immediate().unwrap();
        c.set_active_turn(
            new,
            ActiveTurnBinding {
                model_id: "m".into(),
                display_name: "m".into(),
                thinking: "off".into(),
                omit_thinking: true,
            },
        );
        assert!(!c.finish_turn(old));
        assert!(c.has_active_turn());
        assert_eq!(c.phase().active_turn_id(), Some(new));
    }

    const PHASE_MATRIX_FEATURE: &str =
        include_str!("../../../../../llmanspec/specs/agent-runtime/agent-runtime.feature");

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum PhaseKind {
        Idle,
        Starting,
        Streaming,
        Cancelling,
    }

    fn phase_kind(p: RuntimePhase) -> PhaseKind {
        match p {
            RuntimePhase::Idle => PhaseKind::Idle,
            RuntimePhase::Starting(_) => PhaseKind::Starting,
            RuntimePhase::Streaming(_) => PhaseKind::Streaming,
            RuntimePhase::Cancelling(_) => PhaseKind::Cancelling,
        }
    }

    fn phase_matrix_rows() -> Vec<(String, String, String, String)> {
        let mut lines = PHASE_MATRIX_FEATURE.lines().peekable();
        let mut rows = Vec::new();
        let mut in_block = false;
        let mut in_examples = false;
        let mut header_seen = false;
        while let Some(line) = lines.next() {
            let t = line.trim();
            if t == "@state" {
                in_block = lines.peek().map(|l| l.trim()) == Some("场景大纲: 阶段转换矩阵");
                continue;
            }
            if !in_block {
                continue;
            }
            if t == "例子:" {
                in_examples = true;
                continue;
            }
            if !in_examples {
                continue;
            }
            if !t.starts_with('|') {
                if !t.is_empty() {
                    break;
                }
                continue;
            }
            if !header_seen {
                header_seen = true;
                continue;
            }
            let cells: Vec<String> = t
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect();
            if cells.len() == 4 {
                rows.push((
                    cells[0].clone(),
                    cells[1].clone(),
                    cells[2].clone(),
                    cells[3].clone(),
                ));
            }
        }
        rows
    }

    fn bring_to(c: &mut TurnCoordinator, current: &str) -> Option<TurnId> {
        if current == "idle" {
            return None;
        }
        let (id, _) = c.try_begin_immediate().expect("idle 必须能 begin");
        if current == "streaming" {
            c.mark_streaming(id);
        }
        if current == "cancelling" {
            assert!(c.cancel_active(), "starting 必须能 cancel");
        }
        Some(id)
    }

    #[test]
    fn phase_matrix_closed_set_shape() {
        let rows = phase_matrix_rows();
        assert_eq!(
            rows.len(),
            11,
            "r2905 阶段转换矩阵应为 11 行；闭集变更须同步更新本断言"
        );
        assert!(
            rows.iter()
                .all(|(current, trigger, target, cond)| !current.is_empty()
                    && !trigger.is_empty()
                    && !target.is_empty()
                    && !cond.is_empty()),
            "阶段转换矩阵存在空单元格"
        );
    }

    #[test]
    fn phase_matrix_rows_drive_transition() {
        let rows = phase_matrix_rows();
        assert!(
            !rows.is_empty(),
            "未解析到 r2905 例子行，检查 .feature 路径"
        );
        for (current, trigger, target, cond) in rows {
            let mut c = TurnCoordinator::new();
            let live = bring_to(&mut c, &current);
            assert_eq!(
                phase_kind(c.phase()),
                match current.as_str() {
                    "idle" => PhaseKind::Idle,
                    "starting" => PhaseKind::Starting,
                    "streaming" => PhaseKind::Streaming,
                    "cancelling" => PhaseKind::Cancelling,
                    other => panic!("未知当前相位 {other}"),
                },
                "搭建失败：当前={current}"
            );
            let id = match cond.as_str() {
                "turn_id_stale" => TurnId::from_raw_for_test(99),
                "phase_idle" | "turn_id_match" | "always" | "phase_busy" => {
                    live.unwrap_or_else(|| TurnId::from_raw_for_test(1))
                }
                other => panic!("未知条件 {other}"),
            };
            let outcome = match trigger.as_str() {
                "begin" => c.transition(TurnEvent::Begin),
                "stream" => c.transition(TurnEvent::StreamStarted(id)),
                "cancel" => c.transition(TurnEvent::Cancel),
                "finish" => c.transition(TurnEvent::Finish(id)),
                other => panic!("未知触发 {other}"),
            };
            let expected = match target.as_str() {
                "idle" => PhaseKind::Idle,
                "starting" => PhaseKind::Starting,
                "streaming" => PhaseKind::Streaming,
                "cancelling" => PhaseKind::Cancelling,
                other => panic!("未知目标 {other}"),
            };
            assert_eq!(
                phase_kind(c.phase()),
                expected,
                "行不符：当前={current} 触发={trigger} 条件={cond} 期望={target}"
            );
            match (trigger.as_str(), target == current) {
                ("begin", false) => assert!(
                    matches!(outcome, TurnTransition::Began { .. }),
                    "begin 应为 Began：当前={current} 条件={cond}"
                ),
                ("stream", false) => assert!(
                    matches!(outcome, TurnTransition::Streaming),
                    "stream 应为 Streaming：当前={current} 条件={cond}"
                ),
                ("cancel", false) => assert!(
                    matches!(outcome, TurnTransition::Cancelling),
                    "cancel 应为 Cancelling：当前={current} 条件={cond}"
                ),
                ("finish", false) => assert!(
                    matches!(outcome, TurnTransition::Finished),
                    "finish 应为 Finished：当前={current} 条件={cond}"
                ),
                ("finish", true) => assert!(
                    matches!(outcome, TurnTransition::Finished),
                    "stale finish 应为 Finished：当前={current} 条件={cond}"
                ),
                ("begin", true) | ("stream", true) => assert!(
                    matches!(outcome, TurnTransition::Rejected),
                    "同相 begin/stream 应为 Rejected：当前={current} 条件={cond}"
                ),
                (trigger, same) => panic!("未知同相组合 触发={trigger} 同相={same}"),
            }
        }
    }
}
