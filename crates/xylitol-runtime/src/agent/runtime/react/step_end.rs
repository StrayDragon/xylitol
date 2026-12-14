use std::sync::{Arc, Mutex};

use crate::agent::capabilities::{PendingMessageQueue, observe_hook};
use crate::agent::runtime::hooks::{AgentHooks, ShouldStopAfterStepCtx};
use xylitol_plugin_sdk::lifecycle::XyEvent;
use xylitol_plugin_sdk::message::{AgentMessage, XyLlmMessage};
use xylitol_plugin_sdk::{XyHookBus, XySessionStore};

pub(crate) fn should_stop_after_step(hooks: &AgentHooks, ctx: &ShouldStopAfterStepCtx) -> bool {
    hooks
        .should_stop_after_step
        .as_ref()
        .is_some_and(|hook| hook(ctx))
}

pub(crate) fn drain_queue(
    queue: &Arc<Mutex<PendingMessageQueue>>,
) -> Vec<crate::agent::capabilities::QueuedItem> {
    crate::utils::lock_mutex(queue).drain_items()
}

pub(crate) fn pop_queue(
    queue: &Arc<Mutex<PendingMessageQueue>>,
) -> Option<crate::agent::capabilities::QueuedItem> {
    crate::utils::lock_mutex(queue).pop_item()
}

pub(crate) fn requeue_pending(
    steer_queue: &Arc<Mutex<PendingMessageQueue>>,
    follow_up_queue: &Arc<Mutex<PendingMessageQueue>>,
    pending: Vec<crate::agent::capabilities::QueuedItem>,
) -> Option<Vec<xylitol_plugin_sdk::session::QueueItem>> {
    if pending.is_empty() {
        return None;
    }
    {
        let mut queue = crate::utils::lock_mutex(follow_up_queue);
        for item in pending {
            queue.enqueue(item.message);
        }
    }
    Some(queue_items(steer_queue, follow_up_queue))
}

pub(crate) fn queue_items(
    steer: &Arc<Mutex<PendingMessageQueue>>,
    follow_up: &Arc<Mutex<PendingMessageQueue>>,
) -> Vec<xylitol_plugin_sdk::session::QueueItem> {
    let mut items = crate::utils::lock_mutex(steer).items();
    items.extend(crate::utils::lock_mutex(follow_up).items());
    items
}

pub(crate) enum FinishTurnOutcome {
    ContinueOuterForCompaction,
    StopRun,
    Advanced {
        pending: Vec<crate::agent::capabilities::QueuedItem>,
        queue_update: Option<Vec<xylitol_plugin_sdk::session::QueueItem>>,
    },
}

pub(crate) struct FinishTurnResult {
    pub(crate) events: Vec<XyEvent>,
    pub(crate) outcome: FinishTurnOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IterationClose {
    ContinueTools,
    Settle,
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn close_iteration(
    store: &Arc<dyn XySessionStore>,
    session_id: &str,
    model_manager: &Arc<Mutex<crate::agent::model::manager::ModelManager>>,
    event_sink: &Arc<dyn xylitol_plugin_sdk::XyEventSink>,
    sampler: &Arc<crate::agent::sampler::SamplerActor>,
    compaction_settings: &crate::agent::compaction::CompactionSettings,
    compaction: &dyn crate::agent::compaction::XyCompaction,
    fixed_context: &crate::agent::compaction::FixedRequestContext,
    history: &mut Vec<AgentMessage>,
    overflow_recovery_attempted: &mut bool,
    floor_notice_emitted: &mut bool,
    hooks: &AgentHooks,
    hook_bus: &Option<Arc<dyn XyHookBus>>,
    turn: usize,
    run_baseline: usize,
    assistant: Option<AgentMessage>,
    tool_results: Vec<AgentMessage>,
    steer_queue: &Arc<Mutex<PendingMessageQueue>>,
    follow_up_queue: &Arc<Mutex<PendingMessageQueue>>,
    turn_obs_parent: Option<fastrace::prelude::SpanContext>,
    obs_session: &xylitol_plugin_sdk::ObsSessionContext,
    gate: &xylitol_plugin_sdk::ObsGate,
    cwd: &str,
    kind: IterationClose,
    pending_prepare: Option<&xylitol_plugin_sdk::SessionPrepareSnapshot>,
) -> FinishTurnResult {
    let step_index = turn as u32;
    let settlement = match kind {
        IterationClose::Settle => {
            settle_turn_context(
                store,
                session_id,
                model_manager,
                fixed_context,
                turn_obs_parent,
                obs_session,
                gate,
            )
            .await
        }
        IterationClose::ContinueTools => None,
    };
    let mut events = Vec::new();
    if let Some(s) = &settlement {
        events.push(XyEvent::ContextTokenSettlement {
            estimate: s.estimate.clone(),
            reason: s.reason.as_str().to_string(),
        });
    }
    events.push(XyEvent::StepEnd { step_index });
    if let Some(bus) = hook_bus {
        let (ty, phase, ctx) = crate::agent::runtime::script_hook_ctx::step_end(turn as u32);
        observe_hook(bus, ty, phase, ctx).await;
    }
    let is_settle = kind == IterationClose::Settle;
    if is_settle {
        let will_continue = try_turn_end_compaction(
            store,
            session_id,
            model_manager,
            event_sink,
            sampler,
            compaction_settings,
            compaction,
            fixed_context,
            history,
            overflow_recovery_attempted,
            floor_notice_emitted,
            settlement.as_ref().map(|s| &s.estimate),
            turn_obs_parent,
            obs_session,
            gate,
            cwd,
            pending_prepare,
        )
        .await;
        if will_continue {
            return FinishTurnResult {
                events,
                outcome: FinishTurnOutcome::ContinueOuterForCompaction,
            };
        }
    }
    let stop_ctx = ShouldStopAfterStepCtx {
        step_index,
        is_settle,
        assistant,
        tool_results,
        history: history.clone(),
        new_messages: history[run_baseline..].to_vec(),
    };
    if should_stop_after_step(hooks, &stop_ctx) {
        return FinishTurnResult {
            events,
            outcome: FinishTurnOutcome::StopRun,
        };
    }
    if !is_settle {
        return FinishTurnResult {
            events,
            outcome: FinishTurnOutcome::Advanced {
                pending: Vec::new(),
                queue_update: None,
            },
        };
    }
    let pending = drain_queue(steer_queue);
    let queue_update = if pending.is_empty() {
        None
    } else {
        Some(queue_items(steer_queue, follow_up_queue))
    };
    FinishTurnResult {
        events,
        outcome: FinishTurnOutcome::Advanced {
            pending,
            queue_update,
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn force_compact_once(
    store: &Arc<dyn XySessionStore>,
    session_id: &str,
    model_manager: &Arc<Mutex<crate::agent::model::manager::ModelManager>>,
    event_sink: &Arc<dyn xylitol_plugin_sdk::XyEventSink>,
    compaction: &dyn crate::agent::compaction::XyCompaction,
    fixed_context: &crate::agent::compaction::FixedRequestContext,
    obs_session: &xylitol_plugin_sdk::ObsSessionContext,
    gate: &xylitol_plugin_sdk::ObsGate,
    cwd: &str,
    pending_prepare: Option<&xylitol_plugin_sdk::SessionPrepareSnapshot>,
    instructions: Option<String>,
    reason: &str,
) -> Result<Vec<AgentMessage>, String> {
    let (summary, context_window) = {
        let mm = crate::utils::lock_mutex(model_manager);
        let summary = crate::agent::model::task_model::resolve_compaction_summary(
            compaction.settings(),
            &mm,
            obs_session,
            gate,
        )
        .map_err(|e| e.to_string())?;
        let context_window = mm.current_model().map(|m| m.context_window).unwrap_or(0);
        (summary, context_window)
    };
    let mut fallback_notice_emitted = false;
    compaction
        .compact(
            store.as_ref(),
            session_id,
            &summary,
            event_sink.as_ref(),
            instructions,
            reason,
            context_window,
            Some(fixed_context),
            &mut fallback_notice_emitted,
        )
        .await
        .map_err(|e| e.to_string())?;
    let cut = store
        .build_context_entries(session_id)
        .await
        .map_err(|e| e.to_string())?;
    let mut history: Vec<AgentMessage> = cut.iter().filter_map(|e| e.as_agent_message()).collect();
    let env_snap = crate::agent::prompt::snapshot_for_cwd(cwd);
    if crate::agent::prompt::ensure_session_env_in_history(&mut history, &env_snap) {
        super::support::persist_agent_message(
            store,
            session_id,
            history.last().expect("session_env"),
        )
        .await;
    }
    if let Some(prep) = pending_prepare
        && xylitol_plugin_sdk::ensure_session_prepare_in_history(&mut history, prep)
    {
        super::support::persist_agent_message(
            store,
            session_id,
            history.last().expect("session_prepare"),
        )
        .await;
    }
    Ok(history)
}

pub(crate) async fn settle_turn_context(
    store: &Arc<dyn XySessionStore>,
    session_id: &str,
    model_manager: &Arc<Mutex<crate::agent::model::manager::ModelManager>>,
    fixed_context: &crate::agent::compaction::FixedRequestContext,
    turn_obs_parent: Option<fastrace::prelude::SpanContext>,
    obs_session: &xylitol_plugin_sdk::ObsSessionContext,
    gate: &xylitol_plugin_sdk::ObsGate,
) -> Option<crate::agent::compaction::ContextTokenSettlement> {
    use crate::agent::compaction::{
        ContextTokenSettlementReason, EstimateOpts, settle_from_session_entries,
    };
    let entries = match store.build_context_entries(session_id).await {
        Ok(e) => e,
        Err(e) => {
            log::warn!("turn-end settlement: load context failed: {e}");
            return None;
        }
    };
    let model_id = {
        let mm = crate::utils::lock_mutex(model_manager);
        mm.current_model().map(|m| m.config.model.clone())
    };
    Some(settle_from_session_entries(
        &entries,
        &EstimateOpts {
            model_id,
            fixed_context: Some(fixed_context.clone()),
            obs_parent: turn_obs_parent,
            obs_session: obs_session.clone(),
            obs_gate: gate.clone(),
            ..Default::default()
        },
        ContextTokenSettlementReason::TurnSettled,
    ))
}

#[allow(clippy::too_many_arguments)]
// @llmanspec:req:r1408#"轮次收尾压缩分流推进"
pub(crate) async fn try_turn_end_compaction(
    store: &Arc<dyn XySessionStore>,
    session_id: &str,
    model_manager: &Arc<Mutex<crate::agent::model::manager::ModelManager>>,
    event_sink: &Arc<dyn xylitol_plugin_sdk::XyEventSink>,
    sampler: &Arc<crate::agent::sampler::SamplerActor>,
    settings: &crate::agent::compaction::CompactionSettings,
    compaction: &dyn crate::agent::compaction::XyCompaction,
    fixed_context: &crate::agent::compaction::FixedRequestContext,
    history: &mut Vec<AgentMessage>,
    overflow_recovery_attempted: &mut bool,
    floor_notice_emitted: &mut bool,
    precomputed: Option<&xylitol_plugin_sdk::model::ContextTokenEstimate>,
    turn_obs_parent: Option<fastrace::prelude::SpanContext>,
    obs_session: &xylitol_plugin_sdk::ObsSessionContext,
    gate: &xylitol_plugin_sdk::ObsGate,
    cwd: &str,
    pending_prepare: Option<&xylitol_plugin_sdk::SessionPrepareSnapshot>,
) -> bool {
    use crate::agent::compaction::{EstimateOpts, OverflowCompactOutcome};

    let last_assistant = history
        .iter()
        .rev()
        .find(|m| m.role_name() == "assistant")
        .cloned();
    let Some(last_assistant) = last_assistant else {
        return false;
    };

    let (summary, ctx_window, model_id, provider) = {
        let mm = crate::utils::lock_mutex(model_manager);
        let meta = match mm.current_model() {
            Some(m) => m,
            None => return false,
        };
        let ctx_window = meta.context_window;
        let model_id = meta.config.model.clone();
        let provider = meta.config.provider_name().to_string();
        let summary = match crate::agent::model::task_model::resolve_compaction_summary(
            settings,
            &mm,
            obs_session,
            gate,
        ) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("turn-end compaction: no model: {e}");
                return false;
            }
        };
        (summary, ctx_window, model_id, provider)
    };

    let mut fallback_notice_emitted = false;

    let bypass = sampler.register_external(crate::agent::sampler::SampleKind::CompactionSummary);
    let compact_outcome = compaction
        .maybe_overflow_compact(
            store.as_ref(),
            session_id,
            &summary,
            event_sink.as_ref(),
            ctx_window,
            &last_assistant,
            &provider,
            &model_id,
            *overflow_recovery_attempted,
            Some(fixed_context),
            turn_obs_parent,
            &mut fallback_notice_emitted,
            Some(&mut *floor_notice_emitted),
        )
        .await;
    match compact_outcome {
        Ok(OverflowCompactOutcome::Ran { will_retry }) => {
            if will_retry {
                *overflow_recovery_attempted = true;
                match store.build_context_entries(session_id).await {
                    Ok(cut) => {
                        *history = cut.iter().filter_map(|e| e.as_agent_message()).collect();
                        let env_snap = crate::agent::prompt::snapshot_for_cwd(cwd);
                        if crate::agent::prompt::ensure_session_env_in_history(history, &env_snap) {
                            super::support::persist_agent_message(
                                store,
                                session_id,
                                history.last().expect("session_env"),
                            )
                            .await;
                        }
                        if let Some(prep) = pending_prepare
                            && xylitol_plugin_sdk::ensure_session_prepare_in_history(history, prep)
                        {
                            super::support::persist_agent_message(
                                store,
                                session_id,
                                history.last().expect("session_prepare"),
                            )
                            .await;
                        }
                    }
                    Err(e) => {
                        log::warn!(
                            "overflow retry: reload history failed ({e}); falling back to pop"
                        );
                        if matches!(
                            history.last(),
                            Some(AgentMessage::Llm(XyLlmMessage::AssistantMessage {
                                stop_reason: Some(xylitol_plugin_sdk::message::XyStopReason::Error),
                                ..
                            }))
                        ) {
                            history.pop();
                        }
                    }
                }
                bypass.complete();
                return true;
            }
            bypass.complete();
            return false;
        }
        Ok(OverflowCompactOutcome::FailedOnce) => {
            bypass.complete();
            return false;
        }
        Ok(OverflowCompactOutcome::Skipped) => {}
        Err(e) => {
            log::warn!("turn-end overflow compaction failed: {e}");
        }
    }

    let opts = EstimateOpts {
        model_id: Some(model_id),
        fixed_context: Some(fixed_context.clone()),
        obs_parent: turn_obs_parent,
        obs_session: obs_session.clone(),
        obs_gate: gate.clone(),
        ..Default::default()
    };
    if let Err(e) = compaction
        .maybe_auto_compact(
            store.as_ref(),
            session_id,
            &summary,
            event_sink.as_ref(),
            ctx_window,
            &opts,
            Some(&last_assistant),
            precomputed,
            Some(fixed_context),
            turn_obs_parent,
            &mut fallback_notice_emitted,
            Some(&mut *floor_notice_emitted),
        )
        .await
    {
        log::warn!("turn-end compaction failed: {e}");
    }
    bypass.complete();
    false
}
