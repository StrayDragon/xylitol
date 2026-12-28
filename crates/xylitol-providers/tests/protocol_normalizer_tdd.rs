use async_trait::async_trait;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_providers::*;
use xylitol_sdk::*;
use xylitol_storage::SqliteStorage;

const LEGACY_PSEUDO_MARKERS: [&str; 3] = [
    "[historical_tool_call",
    "historical_tool_result:",
    "historical_tool_aborted:",
];

fn tool_call(id: &str, wire_name: &str, args: &str) -> ProviderToolCall {
    ProviderToolCall {
        tool_call_id: ToolCallId::from(id),
        wire_name: wire_name.into(),
        arguments_json: args.into(),
    }
}

fn assistant(calls: Vec<ProviderToolCall>) -> ProviderMessage {
    ProviderMessage::Assistant {
        content: String::new(),
        tool_calls: calls,
    }
}

fn tool_result(id: &str, wire_name: &str, content: &str) -> ProviderMessage {
    ProviderMessage::ToolResult {
        tool_call_id: ToolCallId::from(id),
        wire_name: wire_name.into(),
        is_error: false,
        content: content.into(),
    }
}

fn user(content: &str) -> ProviderMessage {
    ProviderMessage::User {
        content: content.into(),
        attachments: vec![],
    }
}

fn mapped_id(raw: &str, dialect: ProviderDialect) -> ToolCallId {
    let normalized = normalize_messages_for_dialect(
        &[
            assistant(vec![tool_call(raw, "bash", "{}")]),
            tool_result(raw, "bash", "ok"),
        ],
        dialect,
    );
    let ProviderMessage::Assistant { tool_calls, .. } = &normalized[0] else {
        panic!("expected assistant message");
    };
    let ProviderMessage::ToolResult { tool_call_id, .. } = &normalized[1] else {
        panic!("expected tool result");
    };
    assert_eq!(
        tool_calls[0].tool_call_id, *tool_call_id,
        "assistant call and tool result must share the remapped id"
    );
    tool_call_id.clone()
}

#[test]
fn openai_tool_call_id_over_40_chars_is_deterministically_remapped() {
    let raw = "x".repeat(48);
    let first = mapped_id(&raw, ProviderDialect::OpenAiResponses);
    let second = mapped_id(&raw, ProviderDialect::OpenAiResponses);
    assert_eq!(first, second, "remap must be deterministic");
    assert_ne!(first, ToolCallId::from(raw.as_str()));
    assert!(first.as_str().starts_with("tc_"));
    assert_eq!(first.as_str().len(), 19);
    assert!(first.as_str().len() <= 40);

    let valid = "a".repeat(40);
    assert_eq!(
        mapped_id(&valid, ProviderDialect::OpenAiResponses),
        ToolCallId::from(valid.as_str())
    );
}

#[test]
fn anthropic_tool_call_id_illegal_or_over_64_chars_is_remapped() {
    let illegal = "bad.id/with spaces";
    let too_long = "b".repeat(65);
    let empty = "";
    for raw in [illegal, too_long.as_str(), empty] {
        let mapped = mapped_id(raw, ProviderDialect::AnthropicMessages);
        assert_ne!(mapped, ToolCallId::from(raw));
        assert!(mapped.as_str().starts_with("tc_"));
        assert_eq!(mapped.as_str().len(), 19);
        assert!(mapped.as_str().len() <= 64);
        assert!(
            mapped
                .as_str()
                .bytes()
                .all(|byte| { byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' })
        );
    }

    let valid = format!("{}{}", "a".repeat(60), "_-Z9");
    assert_eq!(valid.len(), 64);
    assert_eq!(
        mapped_id(&valid, ProviderDialect::AnthropicMessages),
        ToolCallId::from(valid.as_str())
    );
}

#[test]
fn valid_same_dialect_tool_call_ids_are_preserved_and_idempotent() {
    let valid = "toolu_valid_ID-123";
    let messages = vec![
        user("run"),
        assistant(vec![tool_call(valid, "bash", "{}")]),
        tool_result(valid, "bash", "ok"),
    ];
    for dialect in [
        ProviderDialect::OpenAiResponses,
        ProviderDialect::AnthropicMessages,
    ] {
        let once = normalize_messages_for_dialect(&messages, dialect);
        let twice = normalize_messages_for_dialect(&once, dialect);
        let ProviderMessage::Assistant { tool_calls, .. } = &once[1] else {
            panic!("expected assistant");
        };
        assert_eq!(tool_calls[0].tool_call_id, ToolCallId::from(valid));
        let ProviderMessage::Assistant {
            tool_calls: repeated,
            ..
        } = &twice[1]
        else {
            panic!("expected assistant");
        };
        assert_eq!(repeated[0].tool_call_id, ToolCallId::from(valid));
        assert!(matches!(
            &twice[2],
            ProviderMessage::ToolResult { tool_call_id, .. }
                if tool_call_id == &ToolCallId::from(valid)
        ));
    }
}

#[test]
fn foreign_provider_options_are_stripped_for_target_dialect() {
    let options = BTreeMap::from([
        (
            "anthropic".into(),
            serde_json::json!({"thinking": {"type": "enabled", "budget_tokens": 1024}}),
        ),
        (
            "openai".into(),
            serde_json::json!({
                "reasoning": {"effort": "high", "encrypted_content": "opaque-secret"}
            }),
        ),
        ("native_defer_loading".into(), serde_json::json!(true)),
    ]);

    let for_openai = strip_foreign_provider_options(&options, ProviderDialect::OpenAiResponses);
    assert!(!for_openai.contains_key("anthropic"));
    assert!(for_openai.contains_key("openai"));
    assert!(for_openai.contains_key("native_defer_loading"));

    let for_anthropic =
        strip_foreign_provider_options(&options, ProviderDialect::AnthropicMessages);
    assert!(!for_anthropic.contains_key("openai"));
    assert!(for_anthropic.contains_key("anthropic"));
    assert!(for_anthropic.contains_key("native_defer_loading"));
    let serialized = serde_json::to_string(&for_anthropic).expect("serialize stripped options");
    assert!(!serialized.contains("opaque-secret"));
    assert!(!serialized.contains("encrypted_content"));
}

#[test]
fn encoders_strip_foreign_options_before_building_wire_requests() {
    let fingerprint = CachePrefixFingerprint {
        model_id: "claude-opus".into(),
        manifest: EpochManifest {
            harness_config_hash: "c".repeat(64),
            tool_manifest_hash: "t".repeat(64),
        },
    };
    let anthropic_req = LlmRequest {
        fingerprint: fingerprint.clone(),
        system_blocks: vec!["sys".into()],
        messages: vec![user("hi")],
        tools: vec![],
        max_output_tokens: None,
        temperature: None,
        provider_options: BTreeMap::from([(
            "openai".into(),
            serde_json::json!({"reasoning": {"effort": "high", "encrypted_content": "secret"}}),
        )]),
        immutable_prefix_messages: None,
    };
    let wire_json = build_anthropic_wire_request(&anthropic_req)
        .to_json_value()
        .expect("anthropic wire json");
    assert!(wire_json.get("reasoning").is_none());
    assert!(wire_json.get("thinking").is_none());
    assert!(!wire_json.to_string().contains("secret"));

    let openai_req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "gpt-5.4".into(),
            manifest: fingerprint.manifest.clone(),
        },
        system_blocks: vec!["sys".into()],
        messages: vec![user("hi")],
        tools: vec![],
        max_output_tokens: None,
        temperature: None,
        provider_options: BTreeMap::from([(
            "anthropic".into(),
            serde_json::json!({"thinking": {"type": "enabled"}}),
        )]),
        immutable_prefix_messages: None,
    };
    let create = build_create_response(&openai_req);
    let body = serde_json::to_value(&create).expect("serialize openai request");
    assert!(body.get("thinking").is_none());
    assert!(!body.to_string().contains("\"thinking\""));
}

#[test]
fn orphan_tool_use_is_repaired_with_structured_error_result() {
    let missing = "tc_missing";
    let messages = vec![
        user("go"),
        assistant(vec![
            tool_call("tc_ok", "read", "{}"),
            tool_call(missing, "bash", "{\"cmd\":\"ls\"}"),
        ]),
        tool_result("tc_ok", "read", "content"),
    ];
    let normalized = normalize_messages_for_dialect(&messages, ProviderDialect::AnthropicMessages);
    assert_eq!(normalized.len(), 4);
    assert!(matches!(&normalized[0], ProviderMessage::User { content, .. } if content == "go"));
    let ProviderMessage::Assistant { tool_calls, .. } = &normalized[1] else {
        panic!("expected assistant");
    };
    assert_eq!(tool_calls.len(), 2);
    let ProviderMessage::ToolResult {
        tool_call_id,
        wire_name,
        is_error,
        content,
    } = &normalized[3]
    else {
        panic!("expected synthesized tool result");
    };
    assert_eq!(tool_call_id, &ToolCallId::from(missing));
    assert_eq!(wire_name, "bash");
    assert!(*is_error);
    assert_eq!(content, "tool execution did not complete");

    for message in &normalized {
        let rendered = format!("{message:?}");
        for marker in LEGACY_PSEUDO_MARKERS {
            assert!(
                !rendered.contains(marker),
                "normalizer must not emit pseudo-tool text: {rendered}"
            );
        }
    }
}

#[test]
fn orphan_tool_results_are_dropped() {
    let messages = vec![
        tool_result("tc_leading_orphan", "read", "stray"),
        user("go"),
        tool_result("tc_between_orphan", "read", "stray"),
        assistant(vec![tool_call("tc_live", "bash", "{}")]),
        tool_result("tc_live", "bash", "ok"),
        tool_result("tc_trailing_orphan", "read", "stray"),
    ];
    let normalized = normalize_messages_for_dialect(&messages, ProviderDialect::OpenAiResponses);
    let ids: Vec<String> = normalized
        .iter()
        .filter_map(|message| match message {
            ProviderMessage::ToolResult { tool_call_id, .. } => {
                Some(tool_call_id.as_str().to_owned())
            }
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["tc_live".to_owned()]);
}

#[test]
fn read_only_fact_between_tool_results_keeps_native_pairing() {
    let messages = vec![
        assistant(vec![
            tool_call("tc_1", "bash", "{}"),
            tool_call("tc_2", "bash", "{}"),
        ]),
        tool_result("tc_1", "bash", "first"),
        ProviderMessage::ReadOnlyHistoricalFact {
            label: "hook:after_tool".into(),
            body: "hook body".into(),
        },
        tool_result("tc_2", "bash", "second"),
    ];
    let normalized = normalize_messages_for_dialect(&messages, ProviderDialect::AnthropicMessages);
    assert_eq!(normalized.len(), 4);
    assert!(matches!(
        &normalized[0],
        ProviderMessage::Assistant { tool_calls, .. } if tool_calls.len() == 2
    ));
    assert!(matches!(
        &normalized[1],
        ProviderMessage::ToolResult {
            tool_call_id,
            content,
            is_error,
            ..
        } if tool_call_id == &ToolCallId::from("tc_1")
            && content == "first"
            && !*is_error
    ));
    assert!(matches!(
        &normalized[2],
        ProviderMessage::ToolResult {
            tool_call_id,
            content,
            is_error,
            ..
        } if tool_call_id == &ToolCallId::from("tc_2")
            && content == "second"
            && !*is_error
    ));
    assert!(matches!(
        &normalized[3],
        ProviderMessage::ReadOnlyHistoricalFact { label, body }
            if label == "hook:after_tool" && body == "hook body"
    ));
    let tool_results: Vec<&ProviderMessage> = normalized
        .iter()
        .filter(|message| matches!(message, ProviderMessage::ToolResult { .. }))
        .collect();
    assert_eq!(tool_results.len(), 2);
    assert!(tool_results.iter().all(|message| !matches!(
        message,
        ProviderMessage::ToolResult { content, .. }
            if content == "tool execution did not complete"
    )));
}

#[test]
fn adjacent_same_role_plain_text_messages_are_merged() {
    let messages = vec![
        user("first"),
        user("second"),
        ProviderMessage::Assistant {
            content: "left".into(),
            tool_calls: vec![],
        },
        ProviderMessage::Assistant {
            content: "right".into(),
            tool_calls: vec![],
        },
    ];
    let normalized = normalize_messages_for_dialect(&messages, ProviderDialect::OpenAiResponses);
    assert_eq!(normalized.len(), 2);
    assert!(
        matches!(&normalized[0], ProviderMessage::User { content, .. } if content == "first\n\nsecond")
    );
    assert!(matches!(
        &normalized[1],
        ProviderMessage::Assistant { content, tool_calls } if content == "left\n\nright" && tool_calls.is_empty()
    ));
}

fn make_fact_env(seq: u64, payload: Fact) -> FactEnvelope {
    FactEnvelope {
        global_seq: seq,
        thread_id: ThreadId::from("th_norm"),
        thread_seq: seq,
        fact_id: FactId::from(format!("f_{seq}")),
        fact_type: payload.fact_type().to_owned(),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from("corr_norm"),
        idempotency_key: None,
        created_at_ms: seq as i64 * 1000,
        payload,
    }
}

fn make_llm_call_fact(seq: u64, text: &str) -> FactEnvelope {
    make_fact_env(
        seq,
        Fact::LlmCallCommitted {
            step_index: seq as u32,
            epoch_id: EpochId::from("ep_norm"),
            model_id: "test-model".into(),
            assistant_text: PayloadOrCas::try_inline(text).unwrap(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
    )
}

fn make_epoch(model_id: &str, start_seq: u64) -> ContextEpochProjection {
    ContextEpochProjection {
        epoch_id: EpochId::from("ep_norm"),
        thread_id: ThreadId::from("th_norm"),
        epoch_index: 1,
        model_id: model_id.into(),
        manifest: EpochManifest {
            harness_config_hash: "a".repeat(64),
            tool_manifest_hash: "b".repeat(64),
        },
        handoff_cas_hash: None,
        rollup: EpochRollup::default(),
        start_seq,
        end_seq: None,
        status: "active".into(),
        created_at_ms: 1000,
        closed_at_ms: None,
    }
}

fn make_thread() -> ThreadProjection {
    ThreadProjection {
        thread_id: ThreadId::from("th_norm"),
        session_id: None,
        project_root: "/workspace/demo".into(),
        worktree_path: None,
        parent_thread_id: None,
        fork_at_seq: None,
        status: ThreadStatus::Running,
        head_thread_seq: 10,
        active_epoch_id: Some(EpochId::from("ep_norm")),
        active_correlation_id: Some(CorrelationId::from("corr_norm")),
        last_checkpoint_id: None,
        total_input_tokens: 0,
        total_output_tokens: 0,
        total_cached_tokens: 0,
        total_cost_micros: 0,
        consecutive_failures: 0,
        title: None,
        created_at_ms: 1000,
        updated_at_ms: 2000,
    }
}

fn make_tool_desc(wire_name: &str) -> ToolDescriptor {
    let schema = serde_json::json!({"type": "object"});
    let description = "test tool";
    ToolDescriptor {
        plugin_id: "test".into(),
        wire_name: wire_name.into(),
        version: "1.0.0".into(),
        schema_digest: compute_tool_schema_digest(description, &schema),
        description: description.into(),
        json_schema: schema,
        side_effect: SideEffectClass::ReadOnly,
        idempotent_hint: true,
    }
}

#[test]
fn tool_call_aborted_maps_to_native_structured_error_result() {
    let facts = vec![
        make_fact_env(
            1,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("run").unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        make_fact_env(
            2,
            Fact::LlmCallCommitted {
                step_index: 0,
                epoch_id: EpochId::from("ep_norm"),
                model_id: "claude-opus".into(),
                assistant_text: PayloadOrCas::try_inline("calling").unwrap(),
                reasoning: None,
                tool_calls: vec![PlannedToolProposal {
                    tool_call_id: ToolCallId::from("tc_abort"),
                    wire_name: "bash".into(),
                    arguments: PayloadOrCas::try_inline("{\"cmd\":\"sleep\"}").unwrap(),
                }],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::ToolUse,
            },
        ),
        make_fact_env(
            3,
            Fact::ToolCallAborted {
                tool_call_id: ToolCallId::from("tc_abort"),
                wire_name: "bash".into(),
                reason: AbortReason::Cancelled,
                partial_output: Some(PayloadOrCas::try_inline("half done").unwrap()),
                duration_ms: 5,
            },
        ),
    ];
    let epoch = make_epoch("claude-opus", 1);
    let active: BTreeSet<&str> = ["bash"].into_iter().collect();
    let messages = project_messages_lossless(&facts, &epoch, &active, 0);
    let ProviderMessage::Assistant { tool_calls, .. } = &messages[1] else {
        panic!("expected native assistant tool call");
    };
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_call_id, ToolCallId::from("tc_abort"));
    let ProviderMessage::ToolResult {
        tool_call_id,
        is_error,
        content,
        ..
    } = &messages[2]
    else {
        panic!("expected native tool result");
    };
    assert_eq!(tool_call_id, &ToolCallId::from("tc_abort"));
    assert!(*is_error);
    assert!(content.contains("tool execution aborted: cancelled"));
    assert!(content.contains("half done"));

    let rendered = serde_json::to_string(&messages).expect("serialize projected messages");
    for marker in LEGACY_PSEUDO_MARKERS {
        assert!(
            !rendered.contains(marker),
            "projector must never emit pseudo-tool text: {marker}"
        );
    }
}

#[test]
fn tool_call_planned_emits_native_assistant_call_and_completion_result() {
    let facts = vec![
        make_fact_env(
            1,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("plan").unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        make_fact_env(
            2,
            Fact::ToolCallPlanned {
                step_index: 0,
                tool_call_id: ToolCallId::from("tc_plan"),
                wire_name: "bash".into(),
                plugin_id: "shell".into(),
                tool_version: "1.0.0".into(),
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
                arguments: PayloadOrCas::try_inline("{\"cmd\":\"ls\"}").unwrap(),
            },
        ),
        make_fact_env(
            3,
            Fact::ToolCallCompleted {
                tool_call_id: ToolCallId::from("tc_plan"),
                wire_name: "bash".into(),
                is_error: false,
                output: PayloadOrCas::try_inline("ok").unwrap(),
                exit_code: Some(0),
                duration_ms: 1,
                recovered: false,
            },
        ),
    ];
    let epoch = make_epoch("claude-opus", 1);
    let active: BTreeSet<&str> = ["bash"].into_iter().collect();
    let messages = project_messages_lossless(&facts, &epoch, &active, 0);
    assert!(matches!(&messages[0], ProviderMessage::User { content, .. } if content == "plan"));
    let ProviderMessage::Assistant { tool_calls, .. } = &messages[1] else {
        panic!("expected native assistant tool call from ToolCallPlanned");
    };
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_call_id, ToolCallId::from("tc_plan"));
    assert_eq!(tool_calls[0].wire_name, "bash");
    assert_eq!(tool_calls[0].arguments_json, "{\"cmd\":\"ls\"}");
    assert!(matches!(
        &messages[2],
        ProviderMessage::ToolResult { tool_call_id, content, .. }
            if tool_call_id == &ToolCallId::from("tc_plan") && content == "ok"
    ));
}

#[test]
fn orphan_tool_planned_is_repaired_by_normalizer_after_projection() {
    let facts = vec![
        make_fact_env(
            1,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("run").unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        make_fact_env(
            2,
            Fact::ToolCallPlanned {
                step_index: 0,
                tool_call_id: ToolCallId::from("tc_unclosed"),
                wire_name: "bash".into(),
                plugin_id: "shell".into(),
                tool_version: "1.0.0".into(),
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
                arguments: PayloadOrCas::try_inline("{}").unwrap(),
            },
        ),
    ];
    let epoch = make_epoch("claude-opus", 1);
    let active: BTreeSet<&str> = ["bash"].into_iter().collect();
    let projected = project_messages_lossless(&facts, &epoch, &active, 0);
    let normalized = normalize_messages_for_dialect(&projected, ProviderDialect::AnthropicMessages);
    assert_eq!(normalized.len(), 3);
    let ProviderMessage::ToolResult {
        tool_call_id,
        is_error,
        content,
        ..
    } = &normalized[2]
    else {
        panic!("expected synthesized error tool result");
    };
    assert_eq!(tool_call_id, &ToolCallId::from("tc_unclosed"));
    assert!(*is_error);
    assert_eq!(content, "tool execution did not complete");
}

#[test]
fn projector_never_folds_removed_tools_into_pseudo_text() {
    let facts = vec![
        make_fact_env(
            1,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("inspect").unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        make_fact_env(
            2,
            Fact::LlmCallCommitted {
                step_index: 0,
                epoch_id: EpochId::from("ep_norm"),
                model_id: "qwen3-coder-local".into(),
                assistant_text: PayloadOrCas::try_inline("reading").unwrap(),
                reasoning: None,
                tool_calls: vec![
                    PlannedToolProposal {
                        tool_call_id: ToolCallId::from("tc_removed"),
                        wire_name: "read".into(),
                        arguments: PayloadOrCas::try_inline("{\"path\":\"a\"}").unwrap(),
                    },
                    PlannedToolProposal {
                        tool_call_id: ToolCallId::from("tc_aborted_removed"),
                        wire_name: "edit".into(),
                        arguments: PayloadOrCas::try_inline("{}").unwrap(),
                    },
                ],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::ToolUse,
            },
        ),
        make_fact_env(
            3,
            Fact::ToolCallCompleted {
                tool_call_id: ToolCallId::from("tc_removed"),
                wire_name: "read".into(),
                is_error: false,
                output: PayloadOrCas::try_inline("body").unwrap(),
                exit_code: Some(0),
                duration_ms: 1,
                recovered: false,
            },
        ),
        make_fact_env(
            4,
            Fact::ToolCallAborted {
                tool_call_id: ToolCallId::from("tc_aborted_removed"),
                wire_name: "edit".into(),
                reason: AbortReason::DecisionDenied,
                partial_output: None,
                duration_ms: 1,
            },
        ),
    ];
    let epoch = make_epoch("claude-opus", 1);
    let active: BTreeSet<&str> = ["bash"].into_iter().collect();
    let messages = project_messages_lossless(&facts, &epoch, &active, 0);
    assert!(matches!(
        &messages[1],
        ProviderMessage::Assistant { tool_calls, .. } if tool_calls.len() == 2
    ));
    assert!(matches!(
        &messages[2],
        ProviderMessage::ToolResult { tool_call_id, wire_name, .. }
            if tool_call_id == &ToolCallId::from("tc_removed") && wire_name == "read"
    ));
    assert!(matches!(
        &messages[3],
        ProviderMessage::ToolResult { tool_call_id, is_error, .. }
            if tool_call_id == &ToolCallId::from("tc_aborted_removed") && *is_error
    ));
    let rendered = serde_json::to_string(&messages).expect("serialize projected messages");
    for marker in LEGACY_PSEUDO_MARKERS {
        assert!(
            !rendered.contains(marker),
            "removed tools must stay native, found pseudo marker {marker}"
        );
    }
}

fn config_with_preamble(preamble: &str) -> HarnessConfigSnapshot {
    let mut config = HarnessConfigSnapshot {
        schema_version: 1,
        profile_name: "neutral".into(),
        model_id: "test-model".into(),
        context_mode: ContextEvolutionMode::Neutral,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: BTreeMap::new(),
    };
    config.extensions.insert(
        PROVIDER_EXTENSIONS_NAMESPACE.into(),
        serde_json::json!({ "system_preamble": preamble }),
    );
    config
}

#[tokio::test]
async fn epoch_prefix_drift_warning_counter_tracks_static_and_message_drift() {
    let dir = TempDir::new().expect("temp dir");
    let storage = Arc::new(SqliteStorage::open(dir.path()).expect("open storage"));
    let cas: Arc<dyn CasStore> = storage;
    let projector = EpochProjector::new(cas, Arc::new(ModelCatalog::builtin()));
    let manifest = ToolManifestSnapshot::canonical(1, vec![make_tool_desc("bash")]);
    let epoch = make_epoch("test-model", 1);
    let user_fact = make_fact_env(
        1,
        Fact::UserInputAccepted {
            content: PayloadOrCas::try_inline("hello").unwrap(),
            attachments: vec![],
            source: "test".into(),
        },
    );
    let step_one_facts = vec![user_fact.clone()];
    let step_two_facts = vec![
        user_fact.clone(),
        make_fact_env(
            2,
            Fact::LlmCallCommitted {
                step_index: 0,
                epoch_id: epoch.epoch_id.clone(),
                model_id: "test-model".into(),
                assistant_text: PayloadOrCas::try_inline("step two").unwrap(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            },
        ),
    ];
    let mutated_step_two_facts = vec![
        user_fact.clone(),
        make_fact_env(
            2,
            Fact::LlmCallCommitted {
                step_index: 0,
                epoch_id: epoch.epoch_id.clone(),
                model_id: "test-model".into(),
                assistant_text: PayloadOrCas::try_inline("step two mutated").unwrap(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            },
        ),
    ];
    let meter = ResourceMeter::default();

    projector
        .project(
            &make_thread(),
            &epoch,
            &step_one_facts,
            &config_with_preamble("stable"),
            &manifest,
            &meter,
        )
        .await
        .expect("step 1 projection");
    assert_eq!(projector.drift_warning_count(), 0);

    projector
        .project(
            &make_thread(),
            &epoch,
            &step_two_facts,
            &config_with_preamble("stable"),
            &manifest,
            &meter,
        )
        .await
        .expect("step 2 append projection");
    assert_eq!(
        projector.drift_warning_count(),
        0,
        "appending a new message must not count as prefix drift"
    );

    projector
        .project(
            &make_thread(),
            &epoch,
            &mutated_step_two_facts,
            &config_with_preamble("stable"),
            &manifest,
            &meter,
        )
        .await
        .expect("step 3 message drift projection");
    assert_eq!(
        projector.drift_warning_count(),
        1,
        "mutating a step-2 appended message must drift on step 3"
    );

    projector
        .project(
            &make_thread(),
            &epoch,
            &step_two_facts,
            &config_with_preamble("mutated"),
            &manifest,
            &meter,
        )
        .await
        .expect("static drift projection");
    assert_eq!(projector.drift_warning_count(), 2);
}

fn guard_config(max_consecutive_compactions: u32) -> HarnessConfigSnapshot {
    let mut config = HarnessConfigSnapshot {
        schema_version: 1,
        profile_name: "guided".into(),
        model_id: "test-model".into(),
        context_mode: ContextEvolutionMode::Guided,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: BTreeMap::new(),
    };
    config.extensions.insert(
        PROVIDER_EXTENSIONS_NAMESPACE.into(),
        serde_json::json!({
            "context_window": 6000,
            "window_policy": {
                "clear_ratio": 0.2,
                "compact_ratio": 0.3,
                "emergency_compact_ratio": 0.3,
                "keep_recent_steps": 4,
                "max_consecutive_compactions": max_consecutive_compactions,
                "expose_meter": false
            }
        }),
    );
    config
}

struct CountingSummaryProvider {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl ModelProvider for CountingSummaryProvider {
    fn provider_id(&self) -> &str {
        "counting_summary"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(LlmResponse {
            model_id: req.fingerprint.model_id,
            assistant_text: "summary".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        })
    }
}

#[test]
fn window_policy_defaults_max_consecutive_compactions_to_three() {
    let policy: WindowPolicyConfig =
        serde_json::from_value(serde_json::json!({})).expect("deserialize default policy");
    assert_eq!(policy.max_consecutive_compactions, 3);
    assert_eq!(WindowPolicyConfig::default().max_consecutive_compactions, 3);
}

#[tokio::test]
async fn default_window_guard_caps_consecutive_compactions_and_resets_on_new_user_input() {
    let calls = Arc::new(AtomicUsize::new(0));
    let guard = DefaultWindowGuard::new(
        Arc::new(CountingSummaryProvider {
            calls: Arc::clone(&calls),
        }),
        Arc::new(ModelCatalog::builtin()),
    );
    let config = guard_config(2);
    let req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "test-model".into(),
            manifest: EpochManifest {
                harness_config_hash: "a".repeat(64),
                tool_manifest_hash: "b".repeat(64),
            },
        },
        system_blocks: vec!["sys".into()],
        messages: vec![user("long context ".repeat(600).as_str())],
        tools: vec![],
        max_output_tokens: None,
        temperature: None,
        provider_options: BTreeMap::new(),
        immutable_prefix_messages: None,
    };
    let mut epoch = make_epoch("test-model", 1);
    let facts = vec![
        make_fact_env(
            1,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("start").unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        make_llm_call_fact(2, "step one"),
        make_llm_call_fact(3, "step two"),
    ];
    let cancel = CancellationToken::new();

    let first = guard
        .evaluate_and_compact(
            &make_thread(),
            &epoch,
            &facts,
            &config,
            &req,
            cancel.clone(),
        )
        .await
        .expect("first compaction")
        .expect("first plan allowed");
    assert_eq!(
        first.next_rollup.extensions[COMPACTION_STREAK_KEY],
        serde_json::json!({"count": 0, "last_user_seq": 1})
    );
    epoch.rollup = first.next_rollup.clone();
    epoch.start_seq = 2;

    let second = guard
        .evaluate_and_compact(
            &make_thread(),
            &epoch,
            &facts,
            &config,
            &req,
            cancel.clone(),
        )
        .await
        .expect("second compaction")
        .expect("second plan allowed");
    assert_eq!(
        second.next_rollup.extensions[COMPACTION_STREAK_KEY],
        serde_json::json!({"count": 1, "last_user_seq": 1})
    );
    epoch.rollup = second.next_rollup.clone();
    epoch.start_seq = 3;
    let calls_before_cap = calls.load(Ordering::Relaxed);

    let capped = guard
        .evaluate_and_compact(
            &make_thread(),
            &epoch,
            &facts,
            &config,
            &req,
            cancel.clone(),
        )
        .await
        .expect("cap evaluation");
    assert!(capped.is_none(), "streak reaching cap must skip compaction");
    assert_eq!(
        calls.load(Ordering::Relaxed),
        calls_before_cap,
        "capped compaction must not invoke the summarizer"
    );

    let mut facts_with_new_user = facts.clone();
    facts_with_new_user.push(make_fact_env(
        4,
        Fact::UserInputAccepted {
            content: PayloadOrCas::try_inline("new user turn").unwrap(),
            attachments: vec![],
            source: "test".into(),
        },
    ));
    let resumed = guard
        .evaluate_and_compact(
            &make_thread(),
            &epoch,
            &facts_with_new_user,
            &config,
            &req,
            cancel,
        )
        .await
        .expect("reset evaluation")
        .expect("new user input must reset the streak and allow compaction");
    assert_eq!(
        resumed.next_rollup.extensions[COMPACTION_STREAK_KEY],
        serde_json::json!({"count": 0, "last_user_seq": 4})
    );
}

fn wire_request(
    model_id: &str,
    messages: Vec<ProviderMessage>,
    tools: Vec<ToolDescriptor>,
) -> LlmRequest {
    LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: model_id.into(),
            manifest: EpochManifest {
                harness_config_hash: "c".repeat(64),
                tool_manifest_hash: "t".repeat(64),
            },
        },
        system_blocks: vec!["shared system prefix".into()],
        messages,
        tools,
        max_output_tokens: Some(1024),
        temperature: None,
        provider_options: BTreeMap::from([("reasoning_effort".into(), serde_json::json!("high"))]),
        immutable_prefix_messages: None,
    }
}

fn fork_request(mut req: LlmRequest, tail: &str) -> LlmRequest {
    let prefix_len = req.messages.len();
    req.messages.push(user(tail));
    req.immutable_prefix_messages = Some(prefix_len);
    req
}

#[test]
fn normalizer_can_preserve_adjacent_user_boundary_without_merging_tail() {
    let messages = vec![user("first"), user("second")];
    let merged = normalize_messages_for_dialect(&messages, ProviderDialect::OpenAiResponses);
    assert_eq!(merged.len(), 1);
    let preserved = normalize_messages_for_dialect_with_prefix(
        &messages,
        ProviderDialect::OpenAiResponses,
        Some(1),
    );
    assert_eq!(preserved.len(), 2);
    assert!(matches!(&preserved[0], ProviderMessage::User { content, .. } if content == "first"));
    assert!(matches!(&preserved[1], ProviderMessage::User { content, .. } if content == "second"));
}

#[test]
fn openai_wire_prefix_stays_identical_when_tail_is_appended() {
    let tools = vec![make_tool_desc("read")];
    let messages = vec![
        user("first user request"),
        assistant(vec![tool_call(
            "tc_read",
            "read",
            "{\"path\":\"src/lib.rs\"}",
        )]),
        tool_result("tc_read", "read", "file body"),
        user("last user request"),
    ];
    let base = wire_request("gpt-5.4", messages.clone(), tools.clone());
    let fork = fork_request(base.clone(), "compaction instruction");
    let base_wire = serde_json::to_value(build_create_response(&base)).unwrap();
    let fork_wire = serde_json::to_value(build_create_response(&fork)).unwrap();

    let base_input = base_wire["input"].as_array().expect("base input items");
    let fork_input = fork_wire["input"].as_array().expect("fork input items");
    assert!(fork_input.len() > base_input.len());
    assert_eq!(&fork_input[..base_input.len()], &base_input[..]);
    for field in [
        "instructions",
        "tools",
        "prompt_cache_key",
        "reasoning",
        "model",
    ] {
        assert_eq!(
            fork_wire.get(field),
            base_wire.get(field),
            "OpenAI wire field `{field}` must stay identical"
        );
    }
    assert_eq!(fork.messages.len(), base.messages.len() + 1);
    assert!(matches!(
        fork.messages.last().unwrap(),
        ProviderMessage::User { .. }
    ));
    assert_eq!(fork.immutable_prefix_messages, Some(base.messages.len()));
}

#[test]
fn openai_wire_prefix_does_not_merge_adjacent_user_prefix_and_tail() {
    let messages = vec![user("first"), user("second")];
    let base = wire_request("gpt-5.4", messages.clone(), vec![]);
    let fork = fork_request(base.clone(), "compaction instruction");
    let base_wire = serde_json::to_value(build_create_response(&base)).unwrap();
    let fork_wire = serde_json::to_value(build_create_response(&fork)).unwrap();
    let base_input = base_wire["input"].as_array().unwrap();
    let fork_input = fork_wire["input"].as_array().unwrap();
    assert_eq!(base_input.len(), 1);
    assert_eq!(fork_input.len(), 2);
    assert_eq!(fork_input[0], base_input[0]);
    assert!(fork_input[1].to_string().contains("compaction instruction"));
}

#[test]
fn anthropic_wire_prefix_keeps_original_cache_breakpoint_and_appends_only_tail_blocks() {
    let tools = vec![make_tool_desc("read")];
    let messages = vec![
        user("first user request"),
        assistant(vec![tool_call(
            "tc_read",
            "read",
            "{\"path\":\"src/lib.rs\"}",
        )]),
        tool_result("tc_read", "read", "file body"),
        user("last user request"),
    ];
    let base = wire_request("claude-opus", messages.clone(), tools.clone());
    let fork = fork_request(base.clone(), "compaction instruction");
    let base_wire = build_anthropic_wire_request(&base).to_json_value().unwrap();
    let fork_wire = build_anthropic_wire_request(&fork).to_json_value().unwrap();

    let base_messages = base_wire["messages"].as_array().unwrap();
    let fork_messages = fork_wire["messages"].as_array().unwrap();
    assert_eq!(base_messages.len(), 3);
    assert_eq!(fork_messages.len(), 3);
    assert_eq!(base_messages[0], fork_messages[0]);
    assert_eq!(base_messages[1], fork_messages[1]);
    assert!(
        base_messages[1]["content"]
            .to_string()
            .contains("cache_control")
    );
    assert_eq!(base_messages[1], fork_messages[1]);
    let base_blocks = base_messages[2]["content"].as_array().unwrap();
    let fork_blocks = fork_messages[2]["content"].as_array().unwrap();
    assert_eq!(fork_blocks.len(), base_blocks.len() + 1);
    assert_eq!(&fork_blocks[..base_blocks.len()], &base_blocks[..]);
    assert!(
        fork_blocks
            .last()
            .unwrap()
            .to_string()
            .contains("compaction instruction")
    );
    for field in ["system", "tools", "model"] {
        assert_eq!(
            fork_wire.get(field),
            base_wire.get(field),
            "Anthropic wire field `{field}` must stay identical"
        );
    }
    assert_eq!(fork.immutable_prefix_messages, Some(base.messages.len()));
}

#[test]
fn anthropic_wire_with_assistant_tail_keeps_prefix_messages_verbatim_and_adds_new_user_group() {
    let messages = vec![
        user("first user request"),
        ProviderMessage::Assistant {
            content: "assistant closing".into(),
            tool_calls: vec![],
        },
    ];
    let base = wire_request("claude-opus", messages.clone(), vec![]);
    let fork = fork_request(base.clone(), "compaction instruction");
    let base_wire = build_anthropic_wire_request(&base).to_json_value().unwrap();
    let fork_wire = build_anthropic_wire_request(&fork).to_json_value().unwrap();
    let base_messages = base_wire["messages"].as_array().unwrap();
    let fork_messages = fork_wire["messages"].as_array().unwrap();
    assert_eq!(base_messages.len(), 2);
    assert_eq!(fork_messages.len(), 3);
    assert_eq!(&fork_messages[..2], &base_messages[..]);
    assert_eq!(fork_messages[2]["role"], "user");
    assert!(
        fork_messages[2]
            .to_string()
            .contains("compaction instruction")
    );
}

#[test]
fn anthropic_wire_prefix_ending_in_user_appends_block_without_rewriting_existing_blocks() {
    let messages = vec![user("first"), user("second")];
    let base = wire_request("claude-opus", messages.clone(), vec![]);
    let fork = fork_request(base.clone(), "compaction instruction");
    let base_wire = build_anthropic_wire_request(&base).to_json_value().unwrap();
    let fork_wire = build_anthropic_wire_request(&fork).to_json_value().unwrap();
    let base_blocks = base_wire["messages"][0]["content"].as_array().unwrap();
    let fork_blocks = fork_wire["messages"][0]["content"].as_array().unwrap();
    assert_eq!(base_blocks.len(), 1);
    assert_eq!(fork_blocks.len(), 2);
    assert_eq!(fork_blocks[0], base_blocks[0]);
    assert!(
        fork_blocks[1]
            .to_string()
            .contains("compaction instruction")
    );
}
