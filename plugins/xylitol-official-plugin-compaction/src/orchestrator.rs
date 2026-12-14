use crate::obs::{AgentCompactionSpan, export_skipped};
use crate::{CompactionError, CompactionSettings, compact_session, prepare_compaction};
use xylitol_plugin_sdk::XyCompaction;
use xylitol_plugin_sdk::compaction_binding::CompactionSummaryBinding;
use xylitol_plugin_sdk::lifecycle::{CompactionOutcome, XyEvent};
use xylitol_plugin_sdk::message::{AgentMessage, XyLlmMessage, XyStopReason};
use xylitol_plugin_sdk::overflow::{assistant_same_model, is_context_overflow_assistant};
use xylitol_plugin_sdk::session::SessionEntry;
use xylitol_plugin_sdk::token_estimator::{EstimateOpts, FixedRequestContext};
use xylitol_plugin_sdk::{XyEventSink, XySessionStore};

pub use xylitol_plugin_sdk::OverflowCompactOutcome;

const OVERFLOW_ONCE_MSG: &str = "Context overflow recovery failed after one compact-and-retry attempt. Try reducing context or switching to a larger-context model.";

pub struct CompactionOrchestrator {
    settings: CompactionSettings,
}

#[allow(clippy::too_many_arguments)]
impl CompactionOrchestrator {
    pub fn new(settings: CompactionSettings) -> Self {
        Self { settings }
    }

    pub fn settings(&self) -> &CompactionSettings {
        &self.settings
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn compact(
        &self,
        store: &dyn XySessionStore,
        sid: &str,
        summary: &CompactionSummaryBinding,
        event_sink: &dyn XyEventSink,
        instructions: Option<String>,
        reason: &str,
        context_window: u64,
        fixed_context: Option<&FixedRequestContext>,
        fallback_notice_emitted: &mut bool,
    ) -> Result<(), CompactionError> {
        let obs_session = &summary.generate_options.obs_session;
        event_sink
            .emit(&XyEvent::CompactionStart {
                reason: reason.to_string(),
            })
            .await;

        let entries = store.load_leaf_branch(sid).await?;
        let overhead = fixed_context.map_or(0, FixedRequestContext::overhead_tokens);
        if let Some(err) =
            prepare_compaction(&entries, &self.settings, context_window, overhead).err()
        {
            let error_message = err.to_string();
            export_skipped(
                &error_message,
                None,
                obs_session,
                &summary.generate_options.obs_gate,
            );
            event_sink
                .emit(&XyEvent::CompactionEnd {
                    reason: reason.to_string(),
                    outcome: CompactionOutcome::Failed {
                        error: Some(error_message),
                        will_retry: false,
                    },
                    summary: None,
                    tokens_before: None,
                    tokens_after: None,
                    notice: None,
                })
                .await;
            return Err(err);
        }

        let obs = AgentCompactionSpan::start(
            reason,
            None,
            obs_session,
            &summary.generate_options.obs_gate,
        );

        let mut force_settings = self.settings.clone();
        force_settings.enabled = true;

        let llm_parent = obs.as_ref().and_then(|s| s.span_context());
        let result = compact_session(
            store,
            sid,
            summary,
            &force_settings,
            instructions.as_deref(),
            context_window,
            fixed_context,
            llm_parent,
        )
        .await;

        if let Some(obs) = obs {
            obs.finish(
                false,
                false,
                result.as_ref().err().map(|e| e.to_string()).as_deref(),
            );
        }
        if result.is_ok() {
            let settled = compute_after_compaction_settlement(
                store,
                sid,
                fixed_context,
                None,
                obs_session,
                &summary.generate_options.obs_gate,
            )
            .await;
            let pending = take_fallback_notice(summary, fallback_notice_emitted, None);
            event_sink
                .emit(&XyEvent::CompactionEnd {
                    reason: reason.to_string(),
                    outcome: CompactionOutcome::Completed,
                    summary: result.as_ref().ok().map(|e| e.summary.clone()),
                    tokens_before: result.as_ref().ok().map(|e| e.tokens_before),
                    tokens_after: settled.as_ref().map(|s| s.estimate.tokens),
                    notice: pending.text,
                })
                .await;
            if pending.fallback_included {
                *fallback_notice_emitted = true;
            }
            if let Some(settled) = settled {
                emit_settlement_event(event_sink, &settled).await;
            }
        } else {
            event_sink
                .emit(&XyEvent::CompactionEnd {
                    reason: reason.to_string(),
                    outcome: CompactionOutcome::Failed {
                        error: result.as_ref().err().map(|e| e.to_string()),
                        will_retry: false,
                    },
                    summary: None,
                    tokens_before: None,
                    tokens_after: None,
                    notice: None,
                })
                .await;
        }

        result?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn maybe_overflow_compact(
        &self,
        store: &dyn XySessionStore,
        sid: &str,
        summary: &CompactionSummaryBinding,
        event_sink: &dyn XyEventSink,
        context_window: u64,
        last_assistant: &AgentMessage,
        current_provider: &str,
        current_model_id: &str,
        overflow_recovery_attempted: bool,
        fixed_context: Option<&FixedRequestContext>,
        turn_obs_parent: Option<fastrace::prelude::SpanContext>,
        fallback_notice_emitted: &mut bool,
        floor_notice_emitted: Option<&mut bool>,
    ) -> Result<OverflowCompactOutcome, CompactionError> {
        if assistant_is_aborted(Some(last_assistant)) {
            return Ok(OverflowCompactOutcome::Skipped);
        }

        let entries = store.load_leaf_branch(sid).await?;
        if assistant_is_stale_vs_compaction(Some(last_assistant), &entries) {
            return Ok(OverflowCompactOutcome::Skipped);
        }

        if !assistant_same_model(last_assistant, current_provider, current_model_id) {
            return Ok(OverflowCompactOutcome::Skipped);
        }
        if !is_context_overflow_assistant(last_assistant, context_window) {
            return Ok(OverflowCompactOutcome::Skipped);
        }

        let will_retry = !matches!(
            last_assistant,
            AgentMessage::Llm(XyLlmMessage::AssistantMessage {
                stop_reason: Some(XyStopReason::Stop),
                ..
            })
        );

        if !will_retry {
            return self
                .run_auto_compaction(
                    store,
                    sid,
                    summary,
                    event_sink,
                    "overflow",
                    false,
                    context_window,
                    &entries,
                    fixed_context,
                    turn_obs_parent,
                    fallback_notice_emitted,
                    floor_notice_emitted,
                )
                .await
                .map(|ran| {
                    if ran {
                        OverflowCompactOutcome::Ran { will_retry: false }
                    } else {
                        OverflowCompactOutcome::Skipped
                    }
                });
        }

        if overflow_recovery_attempted {
            event_sink
                .emit(&XyEvent::CompactionEnd {
                    reason: "overflow".into(),
                    outcome: CompactionOutcome::Failed {
                        error: Some(OVERFLOW_ONCE_MSG.into()),
                        will_retry: false,
                    },
                    summary: None,
                    tokens_before: None,
                    tokens_after: None,
                    notice: None,
                })
                .await;
            return Ok(OverflowCompactOutcome::FailedOnce);
        }

        self.run_auto_compaction(
            store,
            sid,
            summary,
            event_sink,
            "overflow",
            true,
            context_window,
            &entries,
            fixed_context,
            turn_obs_parent,
            fallback_notice_emitted,
            floor_notice_emitted,
        )
        .await
        .map(|ran| {
            if ran {
                OverflowCompactOutcome::Ran { will_retry: true }
            } else {
                OverflowCompactOutcome::Skipped
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn maybe_auto_compact(
        &self,
        store: &dyn XySessionStore,
        sid: &str,
        summary: &CompactionSummaryBinding,
        event_sink: &dyn XyEventSink,
        context_window: u64,
        estimate_opts: &EstimateOpts,
        last_assistant: Option<&AgentMessage>,
        precomputed: Option<&xylitol_plugin_sdk::model::ContextTokenEstimate>,
        fixed_context: Option<&FixedRequestContext>,
        turn_obs_parent: Option<fastrace::prelude::SpanContext>,
        fallback_notice_emitted: &mut bool,
        floor_notice_emitted: Option<&mut bool>,
    ) -> Result<bool, CompactionError> {
        if !self.settings.enabled {
            return Ok(false);
        }

        if assistant_is_aborted(last_assistant) {
            return Ok(false);
        }

        let entries = store.load_leaf_branch(sid).await?;

        if assistant_is_stale_vs_compaction(last_assistant, &entries) {
            return Ok(false);
        }

        let estimate = match precomputed {
            Some(e) => e.clone(),
            None => {
                use xylitol_plugin_sdk::settlement::estimate_quiet;
                let mut quiet_opts = estimate_opts.clone();
                quiet_opts.fixed_context = fixed_context.cloned();
                estimate_quiet(&entries, &quiet_opts)
            }
        };
        if estimate.tokens == 0 {
            return Ok(false);
        }

        if usage_anchor_stale_vs_compaction(&entries) {
            return Ok(false);
        }

        let overhead = fixed_context.map_or(0, FixedRequestContext::overhead_tokens);
        let floor = super::projected_post_compact_tokens(
            &self.settings,
            context_window,
            overhead,
            super::summary_placeholder_tokens(&entries),
        );
        if !should_compact(estimate.tokens, context_window, &self.settings, floor) {
            return Ok(false);
        }

        let reason = format!(
            "threshold: {} tokens over reserve of {}k window",
            estimate.tokens,
            context_window / 1000,
        );
        self.run_auto_compaction(
            store,
            sid,
            summary,
            event_sink,
            &reason,
            false,
            context_window,
            &entries,
            fixed_context,
            turn_obs_parent,
            fallback_notice_emitted,
            floor_notice_emitted,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_auto_compaction(
        &self,
        store: &dyn XySessionStore,
        sid: &str,
        summary_binding: &CompactionSummaryBinding,
        event_sink: &dyn XyEventSink,
        reason: &str,
        will_retry: bool,
        context_window: u64,
        entries: &[SessionEntry],
        fixed_context: Option<&FixedRequestContext>,
        turn_obs_parent: Option<fastrace::prelude::SpanContext>,
        fallback_notice_emitted: &mut bool,
        floor_notice_emitted: Option<&mut bool>,
    ) -> Result<bool, CompactionError> {
        let obs_session = &summary_binding.generate_options.obs_session;
        let overhead = fixed_context.map_or(0, FixedRequestContext::overhead_tokens);
        let mut settings = self.settings.clone();
        if reason.starts_with("overflow") {
            settings.enabled = true;
        }
        if let Err(err) = prepare_compaction(entries, &settings, context_window, overhead) {
            export_skipped(
                &err.to_string(),
                turn_obs_parent,
                obs_session,
                &summary_binding.generate_options.obs_gate,
            );
            return Ok(false);
        }

        event_sink
            .emit(&XyEvent::CompactionStart {
                reason: reason.to_string(),
            })
            .await;
        let obs = AgentCompactionSpan::start(
            reason,
            turn_obs_parent,
            obs_session,
            &summary_binding.generate_options.obs_gate,
        );

        let llm_parent = obs.as_ref().and_then(|s| s.span_context());
        let result = compact_session(
            store,
            sid,
            summary_binding,
            &settings,
            None,
            context_window,
            fixed_context,
            llm_parent,
        )
        .await;
        let (ok_result, err_msg, summary_text, tokens_before) = match &result {
            Ok(entry) => (
                Some("ok".to_string()),
                None,
                Some(entry.summary.clone()),
                Some(entry.tokens_before),
            ),
            Err(e) => (
                None,
                Some(if reason.starts_with("overflow") {
                    format!("Context overflow recovery failed: {e}")
                } else {
                    format!("Auto-compaction failed: {e}")
                }),
                None,
                None,
            ),
        };

        let end_reason = if reason.starts_with("overflow") {
            "overflow".into()
        } else if reason.starts_with("threshold") {
            "threshold".into()
        } else {
            reason.to_string()
        };
        let will_retry_end = will_retry && result.is_ok();
        if let Some(obs) = obs {
            obs.finish(will_retry_end, false, err_msg.as_deref());
        }

        let mut tokens_after = None;
        let mut floor_notice = None;
        let mut floor_included = false;
        let mut settled_event = None;
        if result.is_ok()
            && let Some(settled) = compute_after_compaction_settlement(
                store,
                sid,
                fixed_context,
                turn_obs_parent,
                obs_session,
                &summary_binding.generate_options.obs_gate,
            )
            .await
        {
            tokens_after = Some(settled.estimate.tokens);
            if context_window > 0
                && settled.estimate.tokens >= context_window
                && floor_notice_emitted.as_ref().is_some_and(|flag| !**flag)
            {
                floor_notice = Some(floor_diagnostic_notice(
                    settled.estimate.tokens,
                    context_window,
                ));
                floor_included = true;
            }
            settled_event = Some(settled);
        }
        let pending = take_fallback_notice(summary_binding, fallback_notice_emitted, floor_notice);

        let outcome = match (ok_result, err_msg, will_retry_end) {
            (Some(_), _, _) => CompactionOutcome::Completed,
            (None, Some(err), retry) => CompactionOutcome::Failed {
                error: Some(err),
                will_retry: retry,
            },
            (None, None, retry) => CompactionOutcome::Failed {
                error: None,
                will_retry: retry,
            },
        };
        event_sink
            .emit(&XyEvent::CompactionEnd {
                reason: end_reason,
                outcome,
                summary: summary_text,
                tokens_before,
                tokens_after,
                notice: pending.text,
            })
            .await;
        if pending.fallback_included {
            *fallback_notice_emitted = true;
        }
        if floor_included && let Some(flag) = floor_notice_emitted {
            *flag = true;
        }

        if let Some(settled) = settled_event {
            emit_settlement_event(event_sink, &settled).await;
        }

        match result {
            Ok(_) => Ok(true),
            Err(e) => Err(e),
        }
    }
}

struct PendingNotice {
    text: Option<String>,
    fallback_included: bool,
}

fn take_fallback_notice(
    summary_binding: &CompactionSummaryBinding,
    fallback_notice_emitted: &bool,
    floor_notice: Option<String>,
) -> PendingNotice {
    let fallback = if !*fallback_notice_emitted {
        summary_binding.attribution.notice_message()
    } else {
        None
    };
    let fallback_included = fallback.is_some();
    let text = match (fallback, floor_notice) {
        (Some(fb), Some(fl)) => Some(format!("{fb}\n{fl}")),
        (Some(fb), None) => Some(fb),
        (None, fl) => fl,
    };
    PendingNotice {
        text,
        fallback_included,
    }
}

async fn compute_after_compaction_settlement(
    store: &dyn XySessionStore,
    sid: &str,
    fixed_context: Option<&FixedRequestContext>,
    turn_obs_parent: Option<fastrace::prelude::SpanContext>,
    obs_session: &xylitol_plugin_sdk::ObsSessionContext,
    gate: &xylitol_plugin_sdk::ObsGate,
) -> Option<xylitol_plugin_sdk::settlement::ContextTokenSettlement> {
    use xylitol_plugin_sdk::settlement::{
        ContextTokenSettlementReason, settle_from_session_entries,
    };
    let Ok(fresh) = store.load_leaf_branch(sid).await else {
        return None;
    };
    Some(settle_from_session_entries(
        &fresh,
        &EstimateOpts {
            fixed_context: fixed_context.cloned(),
            obs_parent: turn_obs_parent,
            obs_session: obs_session.clone(),
            obs_gate: gate.clone(),
            ..Default::default()
        },
        ContextTokenSettlementReason::AfterCompaction,
    ))
}

async fn emit_settlement_event(
    event_sink: &dyn XyEventSink,
    settled: &xylitol_plugin_sdk::settlement::ContextTokenSettlement,
) {
    event_sink
        .emit(&XyEvent::ContextTokenSettlement {
            estimate: settled.estimate.clone(),
            reason: settled.reason.as_str().to_string(),
        })
        .await;
}

fn floor_diagnostic_notice(tokens_after: u64, context_window: u64) -> String {
    format!(
        "Context still ~{tokens_after} tokens after compaction (window {context_window}) — lower keepRecentTokens, raise contextWindow, or trim tool surface"
    )
}

pub use xylitol_plugin_sdk::should_compact;

fn assistant_is_aborted(assistant: Option<&AgentMessage>) -> bool {
    matches!(
        assistant,
        Some(AgentMessage::Llm(XyLlmMessage::AssistantMessage {
            stop_reason: Some(XyStopReason::Aborted),
            ..
        }))
    )
}

fn assistant_timestamp_ms(assistant: &AgentMessage) -> Option<u64> {
    match assistant {
        AgentMessage::Llm(XyLlmMessage::AssistantMessage { timestamp, .. }) if *timestamp > 0 => {
            Some(*timestamp)
        }
        _ => None,
    }
}

fn latest_compaction_ms(entries: &[SessionEntry]) -> Option<u64> {
    entries.iter().rev().find_map(|e| match e {
        SessionEntry::Compaction(c) => Some(c.base.timestamp),
        _ => None,
    })
}

fn assistant_is_stale_vs_compaction(
    assistant: Option<&AgentMessage>,
    entries: &[SessionEntry],
) -> bool {
    let (Some(asst), Some(comp_ms)) = (assistant, latest_compaction_ms(entries)) else {
        return false;
    };
    match assistant_timestamp_ms(asst) {
        Some(ts) => ts <= comp_ms,
        None => false,
    }
}

fn usage_anchor_stale_vs_compaction(entries: &[SessionEntry]) -> bool {
    let Some(comp_ms) = latest_compaction_ms(entries) else {
        return false;
    };
    for entry in entries.iter().rev() {
        let Some(msg) = entry.as_agent_message() else {
            continue;
        };
        if let AgentMessage::Llm(XyLlmMessage::AssistantMessage {
            usage: Some(_),
            timestamp,
            ..
        }) = &msg
        {
            if *timestamp > 0 {
                return *timestamp <= comp_ms;
            }
            if let Some(entry_ms) = entry.base().map(|b| b.timestamp) {
                return entry_ms <= comp_ms;
            }
            return false;
        }
    }
    false
}

#[async_trait::async_trait]
impl XyCompaction for CompactionOrchestrator {
    fn settings(&self) -> &CompactionSettings {
        &self.settings
    }

    async fn compact(
        &self,
        store: &dyn XySessionStore,
        sid: &str,
        summary: &CompactionSummaryBinding,
        event_sink: &dyn XyEventSink,
        instructions: Option<String>,
        reason: &str,
        context_window: u64,
        fixed_context: Option<&FixedRequestContext>,
        fallback_notice_emitted: &mut bool,
    ) -> Result<(), CompactionError> {
        CompactionOrchestrator::compact(
            self,
            store,
            sid,
            summary,
            event_sink,
            instructions,
            reason,
            context_window,
            fixed_context,
            fallback_notice_emitted,
        )
        .await
    }

    async fn maybe_overflow_compact(
        &self,
        store: &dyn XySessionStore,
        sid: &str,
        summary: &CompactionSummaryBinding,
        event_sink: &dyn XyEventSink,
        context_window: u64,
        last_assistant: &AgentMessage,
        current_provider: &str,
        current_model_id: &str,
        overflow_recovery_attempted: bool,
        fixed_context: Option<&FixedRequestContext>,
        turn_obs_parent: Option<fastrace::prelude::SpanContext>,
        fallback_notice_emitted: &mut bool,
        floor_notice_emitted: Option<&mut bool>,
    ) -> Result<OverflowCompactOutcome, CompactionError> {
        CompactionOrchestrator::maybe_overflow_compact(
            self,
            store,
            sid,
            summary,
            event_sink,
            context_window,
            last_assistant,
            current_provider,
            current_model_id,
            overflow_recovery_attempted,
            fixed_context,
            turn_obs_parent,
            fallback_notice_emitted,
            floor_notice_emitted,
        )
        .await
    }

    async fn maybe_auto_compact(
        &self,
        store: &dyn XySessionStore,
        sid: &str,
        summary: &CompactionSummaryBinding,
        event_sink: &dyn XyEventSink,
        context_window: u64,
        estimate_opts: &EstimateOpts,
        last_assistant: Option<&AgentMessage>,
        precomputed: Option<&xylitol_plugin_sdk::model::ContextTokenEstimate>,
        fixed_context: Option<&FixedRequestContext>,
        turn_obs_parent: Option<fastrace::prelude::SpanContext>,
        fallback_notice_emitted: &mut bool,
        floor_notice_emitted: Option<&mut bool>,
    ) -> Result<bool, CompactionError> {
        CompactionOrchestrator::maybe_auto_compact(
            self,
            store,
            sid,
            summary,
            event_sink,
            context_window,
            estimate_opts,
            last_assistant,
            precomputed,
            fixed_context,
            turn_obs_parent,
            fallback_notice_emitted,
            floor_notice_emitted,
        )
        .await
    }
}
#[cfg(test)]
mod manual_pairing_tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use xylitol_plugin_sdk::XySessionStore;
    use xylitol_plugin_sdk::message::XyLlmMessage;
    use xylitol_plugin_sdk::session::{CustomEntry, EntryBase, MessageEntry, SessionContext};
    use xylitol_plugin_sdk::{XySessionError, XySessionStoreError};

    #[derive(Default)]
    struct RecordingSink {
        events: Mutex<Vec<XyEvent>>,
    }

    #[async_trait::async_trait]
    impl XyEventSink for RecordingSink {
        async fn emit(&self, event: &XyEvent) {
            self.events.lock().unwrap().push(event.clone());
        }
    }

    struct MemStore {
        branch: Mutex<Vec<SessionEntry>>,
    }

    #[async_trait::async_trait]
    impl XySessionStore for MemStore {
        async fn exists(&self, _: &str) -> bool {
            true
        }
        async fn load_entries(&self, _: &str) -> Result<Vec<SessionEntry>, XySessionStoreError> {
            Ok(self.branch.lock().unwrap().clone())
        }
        async fn append_session_entry(
            &self,
            _: &str,
            entry: &SessionEntry,
        ) -> Result<(), XySessionStoreError> {
            self.branch.lock().unwrap().push(entry.clone());
            Ok(())
        }
        async fn build_session_context(
            &self,
            _: &str,
        ) -> Result<SessionContext, XySessionStoreError> {
            Err(XySessionStoreError::unsupported("build_session_context"))
        }
        async fn create(
            &self,
            _: &str,
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<(), XySessionStoreError> {
            Ok(())
        }
        async fn fork(
            &self,
            _: &str,
            _: &str,
            at_entry_id: &str,
            _: xylitol_plugin_sdk::session::ForkPosition,
        ) -> Result<(), XySessionError> {
            Err(XySessionError::EntryNotFound {
                entry_id: at_entry_id.into(),
            })
        }
        fn set_leaf(&self, _: &str, _: Option<&str>) {}
        fn leaf_id(&self, _: &str) -> Option<String> {
            None
        }
    }

    struct FailingModel;

    #[async_trait::async_trait]
    impl xylitol_plugin_sdk::XyModel for FailingModel {
        fn name(&self) -> &str {
            "failing-summary"
        }

        async fn generate_stream(
            &self,
            _messages: Vec<XyLlmMessage>,
            _tools: &[xylitol_plugin_sdk::model::XyToolSchema],
            _stream: bool,
            _options: xylitol_plugin_sdk::generate::XyGenerateOptions,
        ) -> Result<xylitol_plugin_sdk::XyStream, xylitol_plugin_sdk::error::XyError> {
            Err(xylitol_plugin_sdk::error::XyError::provider(
                xylitol_plugin_sdk::error::XyProviderError {
                    message: "summary boom".into(),
                    ..Default::default()
                },
            ))
        }
    }

    fn custom_entry(id: &str) -> SessionEntry {
        SessionEntry::Custom(CustomEntry {
            base: EntryBase {
                entry_type: "custom".into(),
                id: id.into(),
                parent_id: None,
                timestamp: 0,
            },
            custom_type: "audit_note".into(),
            data: serde_json::json!({ "note": "history payload long enough to sit beyond the keep window" }),
        })
    }

    fn message_entry(id: &str, role: &str) -> SessionEntry {
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: id.into(),
                parent_id: None,
                timestamp: 0,
            },
            message: serde_json::json!({
                "role": role,
                "content": [{
                    "type": "text",
                    "text": "history payload long enough to sit beyond the keep window"
                }]
            }),
        })
    }

    struct SummaryModel;

    #[async_trait::async_trait]
    impl xylitol_plugin_sdk::XyModel for SummaryModel {
        fn name(&self) -> &str {
            "summary-model"
        }

        async fn generate_stream(
            &self,
            _messages: Vec<XyLlmMessage>,
            _tools: &[xylitol_plugin_sdk::model::XyToolSchema],
            _stream: bool,
            _options: xylitol_plugin_sdk::generate::XyGenerateOptions,
        ) -> Result<xylitol_plugin_sdk::XyStream, xylitol_plugin_sdk::error::XyError> {
            Ok(Box::pin(futures::stream::iter(vec![
                Ok(xylitol_plugin_sdk::model::XyChunk::TextDelta(
                    "summary".into(),
                )),
                Ok(xylitol_plugin_sdk::model::XyChunk::Done {
                    finish_reason: XyStopReason::Stop,
                    usage: None,
                }),
            ])))
        }
    }

    #[tokio::test]
    async fn overflow_compacts_even_when_threshold_auto_is_disabled() {
        let store = MemStore {
            branch: Mutex::new(vec![
                message_entry("m1", "user"),
                message_entry("m2", "assistant"),
                message_entry("m3", "user"),
                message_entry("m4", "assistant"),
            ]),
        };
        let sink = Arc::new(RecordingSink::default());
        let orchestrator = CompactionOrchestrator::new(CompactionSettings {
            enabled: false,
            reserve_tokens: 100,
            keep_recent_tokens: 10,
            ..Default::default()
        });
        let summary = CompactionSummaryBinding::for_test(Arc::new(SummaryModel), "summary-model");
        let last_assistant = AgentMessage::Llm(XyLlmMessage::AssistantMessage {
            content: Vec::new(),
            stop_reason: Some(XyStopReason::Error),
            usage: None,
            api: String::new(),
            provider: "fake".into(),
            model: "summary-model".into(),
            response_id: None,
            error_message: Some("context length exceeded".into()),
            timestamp: 0,
            diagnostics: Vec::new(),
        });
        let mut fallback_notice_emitted = false;

        let outcome = orchestrator
            .maybe_overflow_compact(
                &store,
                "sess-overflow-disabled",
                &summary,
                sink.as_ref(),
                128_000,
                &last_assistant,
                "fake",
                "summary-model",
                false,
                None,
                None,
                &mut fallback_notice_emitted,
                None,
            )
            .await
            .expect("overflow compaction");

        assert!(
            matches!(outcome, OverflowCompactOutcome::Ran { will_retry: true }),
            "overflow must compact even with threshold auto disabled: {outcome:?}"
        );
        let events = sink.events.lock().unwrap().clone();
        assert!(
            events.iter().any(|event| matches!(
                event,
                XyEvent::CompactionStart { reason } if reason == "overflow"
            )),
            "overflow CompactionStart must be emitted: {events:?}"
        );
    }

    fn compaction_reasons(events: &[XyEvent]) -> Vec<(String, String)> {
        events
            .iter()
            .filter_map(|event| match event {
                XyEvent::CompactionStart { reason } => Some(("start".into(), reason.clone())),
                XyEvent::CompactionEnd { reason, .. } => Some(("end".into(), reason.clone())),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn prepare_failure_end_carries_the_requested_reason() {
        let store = MemStore {
            branch: Mutex::new(Vec::new()),
        };
        let sink = Arc::new(RecordingSink::default());
        let orchestrator = CompactionOrchestrator::new(CompactionSettings::default());
        let summary = CompactionSummaryBinding::for_test(Arc::new(FailingModel), "failing-summary");
        let mut fallback_notice_emitted = false;

        let outcome = orchestrator
            .compact(
                &store,
                "sess-prepare-fail",
                &summary,
                sink.as_ref(),
                None,
                "loop_middleware:demo",
                1_000_000,
                None,
                &mut fallback_notice_emitted,
            )
            .await;

        assert!(outcome.is_err(), "empty session must fail prepare");
        let events = sink.events.lock().unwrap().clone();
        assert_eq!(
            compaction_reasons(&events),
            vec![
                ("start".to_string(), "loop_middleware:demo".to_string()),
                ("end".to_string(), "loop_middleware:demo".to_string()),
            ],
            "CompactionEnd must pair with CompactionStart and echo its reason: {events:?}"
        );
    }

    #[tokio::test]
    async fn summarize_failure_still_emits_compaction_end() {
        let store = MemStore {
            branch: Mutex::new(vec![
                custom_entry("e1"),
                custom_entry("e2"),
                custom_entry("e3"),
            ]),
        };
        let sink = Arc::new(RecordingSink::default());
        let orchestrator = CompactionOrchestrator::new(CompactionSettings::default());
        let summary = CompactionSummaryBinding::for_test(Arc::new(FailingModel), "failing-summary");
        let mut fallback_notice_emitted = false;

        let outcome = orchestrator
            .compact(
                &store,
                "sess-llm-fail",
                &summary,
                sink.as_ref(),
                None,
                "loop_middleware:demo",
                1,
                None,
                &mut fallback_notice_emitted,
            )
            .await;

        assert!(
            outcome.is_err(),
            "failing summary model must surface the error"
        );
        let events = sink.events.lock().unwrap().clone();
        let reasons = compaction_reasons(&events);
        assert_eq!(
            reasons.len(),
            2,
            "CompactionStart must be paired by CompactionEnd even when the LLM path fails: {events:?}"
        );
        assert_eq!(reasons[0].1, "loop_middleware:demo");
        assert_eq!(reasons[1].1, "loop_middleware:demo");
        assert!(matches!(
            &events[1],
            XyEvent::CompactionEnd {
                outcome: CompactionOutcome::Failed { .. },
                ..
            }
        ));
    }
}
