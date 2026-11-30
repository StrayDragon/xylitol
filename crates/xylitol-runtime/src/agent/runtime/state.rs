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

    // @llmanspec:machine:agent-runtime/r2905/阶段转换矩阵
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
    use xylitol_test_support::spec_table;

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

    #[test]
    fn spec_matrix_phase_transitions_match_table() {
        let table =
            spec_table::read_outline(&spec_table::spec_path("agent-runtime"), "阶段转换矩阵");
        assert!(
            table.has_steps,
            "阶段转换矩阵 须是带步骤的领域大纲，不得退回 0 步图"
        );
        let stale = TurnId::from_raw_for_test(99);
        for row in &table.rows {
            let from = table.cell(row, "当前");
            let event = table.cell(row, "触发");
            let to = table.cell(row, "目标");
            let cond = table.cell(row, "条件");
            let mut c = TurnCoordinator::new();
            let active = match from {
                "idle" => None,
                "starting" => Some(c.try_begin_immediate().expect("begin").0),
                "streaming" => {
                    let (id, _) = c.try_begin_immediate().expect("begin");
                    c.mark_streaming(id);
                    Some(id)
                }
                "cancelling" => {
                    let (id, _) = c.try_begin_immediate().expect("begin");
                    assert!(c.cancel_active());
                    Some(id)
                }
                other => panic!("未知 当前: {other}"),
            };
            let ev = match (event, cond) {
                ("begin", _) => TurnEvent::Begin,
                ("stream", "turn_id_match") => TurnEvent::StreamStarted(active.expect("match")),
                ("stream", "turn_id_stale") => TurnEvent::StreamStarted(stale),
                ("cancel", _) => TurnEvent::Cancel,
                ("finish", "turn_id_match") => TurnEvent::Finish(active.expect("match")),
                ("finish", "turn_id_stale") => TurnEvent::Finish(stale),
                _ => panic!("未映射行 {from}|{event}|{to}|{cond}"),
            };
            let res = c.transition(ev);
            let expect_id = match (active, res) {
                (Some(id), _) => id,
                (None, TurnTransition::Began { turn_id, .. }) => turn_id,
                (None, _) => panic!("idle begin 未分配 turn_id"),
            };
            let expected = match to {
                "idle" => RuntimePhase::Idle,
                "starting" => RuntimePhase::Starting(expect_id),
                "streaming" => RuntimePhase::Streaming(expect_id),
                "cancelling" => RuntimePhase::Cancelling(expect_id),
                other => panic!("未知 目标: {other}"),
            };
            assert_eq!(c.phase(), expected, "行 {from}|{event}|{to}|{cond}");
        }
    }
}
