//! 压缩策略插件契约测试：最近 3 个用户轮次保留、共享摘要提示词、真实 usage 与失败可重试语义。

use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_providers::*;
use xylitol_sdk::*;

#[derive(Clone)]
enum Reply {
    Summary(String),
    Fatal(String),
    Transient(String),
    Cancelled,
}

struct CapturingProvider {
    requests: Arc<Mutex<Vec<LlmRequest>>>,
    reply: Reply,
}

#[async_trait]
impl ModelProvider for CapturingProvider {
    fn provider_id(&self) -> &str {
        "capturing"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        self.requests.lock().unwrap().push(req);
        match &self.reply {
            Reply::Summary(text) => Ok(LlmResponse {
                model_id: "model-test".into(),
                assistant_text: text.clone(),
                reasoning: Some("short hidden reasoning".into()),
                tool_calls: vec![],
                usage: TokenUsage {
                    input_tokens: 9_876,
                    output_tokens: 345,
                    cache_read_tokens: 400,
                    cache_write_tokens: 12,
                    cost_micros: 42,
                },
                finish_reason: FinishReason::Stop,
            }),
            Reply::Fatal(message) => Err(ProviderError::Fatal(message.clone())),
            Reply::Transient(message) => Err(ProviderError::Transient(message.clone())),
            Reply::Cancelled => Err(ProviderError::Cancelled),
        }
    }
}

fn fact(seq: u64, payload: Fact) -> FactEnvelope {
    FactEnvelope {
        global_seq: seq,
        thread_id: ThreadId::from("th_compact"),
        thread_seq: seq,
        fact_id: FactId::from(format!("f_{seq}")),
        fact_type: payload.fact_type().to_owned(),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from("corr_compact"),
        idempotency_key: None,
        created_at_ms: seq as i64 * 1000,
        payload,
    }
}

fn composite_turn(seq: u64) -> Vec<FactEnvelope> {
    vec![
        fact(
            seq,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline(format!("turn {seq} user question")).unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        fact(
            seq + 1,
            Fact::TurnStarted {
                initial_checkpoint_id: None,
            },
        ),
        fact(
            seq + 2,
            Fact::LlmCallCommitted {
                step_index: 1,
                epoch_id: EpochId::from("ep_test"),
                model_id: "model-test".into(),
                assistant_text: PayloadOrCas::try_inline(format!("turn {seq} assistant closing"))
                    .unwrap(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            },
        ),
        fact(
            seq + 3,
            Fact::TurnCompleted {
                final_checkpoint_id: None,
                total_steps: 1,
            },
        ),
    ]
}

fn sample_facts() -> Vec<FactEnvelope> {
    let mut facts = Vec::new();
    for seq in [1, 5, 9, 13] {
        facts.extend(composite_turn(seq));
    }
    facts
}

fn sample_epoch() -> ContextEpochProjection {
    ContextEpochProjection {
        epoch_id: EpochId::from("ep_test"),
        thread_id: ThreadId::from("th_compact"),
        epoch_index: 1,
        model_id: "model-test".into(),
        manifest: EpochManifest {
            harness_config_hash: "a".repeat(64),
            tool_manifest_hash: "b".repeat(64),
        },
        handoff_cas_hash: None,
        rollup: EpochRollup::default(),
        start_seq: 1,
        end_seq: None,
        status: "active".into(),
        created_at_ms: 0,
        closed_at_ms: None,
    }
}

fn sample_input(tokens_before: u64, context_window: u64) -> CompactionInput {
    let epoch = sample_epoch();
    let facts = sample_facts();
    CompactionInput {
        model_id: "model-test".into(),
        manifest: epoch.manifest.clone(),
        source_thread_id: epoch.thread_id.to_string(),
        source_epoch_id: epoch.epoch_id.to_string(),
        source_seq_start: epoch.start_seq,
        source_seq_end: 16,
        instructions: Some("focus on pending validation work".into()),
        anchors_markdown:
            "- branch: rewrite\n- modified file: crates/xylitol-providers/src/compaction.rs\n"
                .into(),
        transcript: render_fact_transcript(&facts, &epoch),
        recent_turns: extract_recent_user_turns(&facts, &epoch, DEFAULT_RETAINED_USER_TURNS),
        previous_summary: Some("Earlier checkpoint: immutable constraints stay in force.".into()),
        tokens_before_estimate: tokens_before,
        max_output_tokens: DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS,
        context_window_tokens: context_window,
    }
}

fn plugin(reply: Reply) -> (SummaryCompactionPlugin, Arc<Mutex<Vec<LlmRequest>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    (
        SummaryCompactionPlugin::new(Arc::new(CapturingProvider {
            requests: Arc::clone(&requests),
            reply,
        })),
        requests,
    )
}

#[tokio::test]
async fn summary_plugin_retains_latest_three_user_turns_and_closing_messages() {
    let summary = "\
## Current progress
- Kept the newest user turns and closing messages.
## Immutable facts
- Keep exact paths and passing verification commands.
## Next steps
- Run the validation gate.";
    let (plugin, requests) = plugin(Reply::Summary(summary.into()));
    let output = plugin
        .compact(sample_input(10_000, 200_000), CancellationToken::new())
        .await
        .expect("compaction succeeds");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.fingerprint.model_id, "model-test");
    assert!(
        request.tools.is_empty(),
        "summary helper must not receive tools"
    );
    assert_eq!(
        request.system_blocks,
        vec![COMPACTION_SYSTEM_PROMPT.to_owned()]
    );
    assert_eq!(request.messages.len(), 1);
    let ProviderMessage::User { content, .. } = &request.messages[0] else {
        panic!("summary request uses a single user instruction");
    };
    assert!(content.contains("You are performing a CONTEXT CHECKPOINT COMPACTION."));
    assert!(content.contains("Earlier checkpoint: immutable constraints stay in force."));
    assert!(content.contains("focus on pending validation work"));
    assert!(content.contains("turn 1 user question"));
    assert!(content.contains("turn 13 assistant closing"));
    assert_eq!(request.temperature, Some(0.0));
    assert_eq!(
        request.max_output_tokens,
        Some(DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS)
    );

    assert!(!output.handoff_text.contains("turn 1 user question"));
    assert!(!output.handoff_text.contains("turn 1 assistant closing"));
    assert!(output.handoff_text.contains("<compacted-summary>"));
    assert!(
        output
            .handoff_text
            .contains("## Immutable workspace anchors")
    );
    assert!(
        output
            .handoff_text
            .contains("crates/xylitol-providers/src/compaction.rs")
    );
    assert!(output.handoff_text.contains("<recent-messages>"));
    assert!(output.handoff_text.contains("turn 5 user question"));
    assert!(output.handoff_text.contains("turn 5 assistant closing"));
    assert!(output.handoff_text.contains("turn 9 user question"));
    assert!(output.handoff_text.contains("turn 9 assistant closing"));
    assert!(output.handoff_text.contains("turn 13 user question"));
    assert!(output.handoff_text.contains("turn 13 assistant closing"));
    assert!(output.handoff_text.contains("thread_seq `1..=16`"));

    assert_eq!(output.retained_user_turns, 3);
    assert_eq!(output.tokens_before_estimate, 10_000);
    assert!(output.tokens_after_estimate < output.tokens_before_estimate);
    assert!(output.ratio < 1.0);
    assert_eq!(output.usage.input_tokens, 9_876);
    assert_eq!(output.usage.output_tokens, 345);
    assert_eq!(output.usage.cache_read_tokens, 400);
    assert_eq!(output.audit.response.tool_calls, 0);
    assert_eq!(
        output.audit.response.reasoning.as_deref(),
        Some("short hidden reasoning")
    );
    assert!(output.audit.request.tools.is_empty());
    assert!(output.audit.shrink_proof);
    assert!(output.audit.shrink_proof_applicable);
    assert!(
        output
            .audit
            .guarantees
            .iter()
            .any(|entry| entry.contains("当前 [[ContextEpoch]] 保持不变"))
    );

    let metadata = compaction_metadata(&output, Some("audit_cas"), "model-test");
    assert_eq!(metadata["tokens_approximate"], true);
    assert_eq!(metadata["usage_exact"], true);
    assert_eq!(metadata["usage"]["input_tokens"], 9_876);
    assert_eq!(metadata["audit_cas_ref"], "audit_cas");
    assert_eq!(metadata["retained_user_turns"], 3);
}

#[tokio::test]
async fn provider_failures_are_typed_and_retryable_without_partial_state() {
    let error = plugin(Reply::Fatal("missing API key for provider `mock`".into()))
        .0
        .compact(sample_input(10_000, 200_000), CancellationToken::new())
        .await
        .expect_err("missing credentials fail compaction");
    assert!(matches!(error, CompactionError::MissingAccess(_)));
    assert!(error.retryable());
    assert_eq!(error.code(), "compaction_missing_access");
    assert!(error.to_string().contains("current epoch kept"));
    assert!(matches!(
        error.to_core_error(),
        CoreError::InvalidOperation(_)
    ));

    let transient = plugin(Reply::Transient("429 rate limited".into()))
        .0
        .compact(sample_input(10_000, 200_000), CancellationToken::new())
        .await
        .expect_err("transient provider failure");
    assert_eq!(transient.code(), "compaction_provider_error");
    assert!(transient.retryable());

    let empty = plugin(Reply::Summary("   ".into()))
        .0
        .compact(sample_input(10_000, 200_000), CancellationToken::new())
        .await
        .expect_err("empty summary fails compaction");
    assert_eq!(empty.code(), "compaction_empty_summary");
    assert!(empty.retryable());

    let cancelled = plugin(Reply::Cancelled)
        .0
        .compact(sample_input(10_000, 200_000), CancellationToken::new())
        .await
        .expect_err("cancelled provider call");
    assert_eq!(cancelled, CompactionError::Cancelled);
    assert!(!cancelled.retryable());
    assert!(matches!(
        cancelled.to_core_error(),
        CoreError::Provider(ProviderError::Cancelled)
    ));
}

#[tokio::test]
async fn summary_size_and_shrink_proof_fail_before_any_epoch_switch() {
    let too_large = plugin(Reply::Summary("short summary".into()))
        .0
        .compact(sample_input(800, 1_200), CancellationToken::new())
        .await
        .expect_err("insufficient output headroom");
    assert!(matches!(too_large, CompactionError::SummaryTooLarge { .. }));
    assert!(too_large.retryable());
    assert_eq!(too_large.code(), "compaction_summary_too_large");

    let huge = "x".repeat(120_000);
    let not_shrinking = plugin(Reply::Summary(huge))
        .0
        .compact(sample_input(10_000, 200_000), CancellationToken::new())
        .await
        .expect_err("summary that increases context is rejected");
    assert!(matches!(
        not_shrinking,
        CompactionError::NotShrinking { .. }
    ));
    assert!(not_shrinking.retryable());
    assert_eq!(not_shrinking.code(), "compaction_not_shrinking");
}

#[test]
fn recent_turn_extraction_uses_turn_boundaries_and_keeps_closing_messages() {
    let epoch = sample_epoch();
    let facts = sample_facts();
    let turns = extract_recent_user_turns(&facts, &epoch, 3);
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0].user, "turn 5 user question");
    assert_eq!(turns[0].closing, "turn 5 assistant closing");
    assert_eq!(turns[1].user, "turn 9 user question");
    assert_eq!(turns[1].closing, "turn 9 assistant closing");
    assert_eq!(turns[2].user, "turn 13 user question");
    assert_eq!(turns[2].closing, "turn 13 assistant closing");
    assert_eq!(turns[2].ordinal, 3);
    assert!(turns[2].closing_seq.is_some());
}

#[tokio::test]
async fn oversized_transcript_is_middle_truncated_to_fit_the_summary_budget() {
    let mut input = sample_input(12_000, 4_096);
    input.max_output_tokens = 4_096;
    input.transcript = format!(
        "early architecture decision\n{}\nlatest closing request",
        "old irrelevant transcript line\n".repeat(4_000)
    );
    let (plugin, requests) = plugin(Reply::Summary("short merged summary".into()));
    let output = plugin
        .compact(input, CancellationToken::new())
        .await
        .expect("oversized transcript is budgeted instead of failing");
    let requests = requests.lock().unwrap();
    let ProviderMessage::User { content, .. } = &requests[0].messages[0] else {
        panic!("user prompt");
    };
    assert!(content.contains("early architecture decision"));
    assert!(content.contains("latest closing request"));
    assert!(content.contains("transcript middle omitted"));
    assert!(content.chars().count() < 4_096 * 3);
    assert!(output.tokens_before_estimate > output.tokens_after_estimate);
    assert!(!output.handoff_text.contains("transcript middle omitted"));
}
