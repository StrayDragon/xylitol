use async_trait::async_trait;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;
use xylitol_providers::*;
use xylitol_sdk::*;
use xylitol_storage::SqliteStorage;

const SAMPLE_YAML: &str = r#"
schema_version: 1
default_provider: magpie_openai
default_model: claude-opus

providers:
  magpie_openai:
    dialect: openai_responses
    base_url: "http://127.0.0.1:8787/v1"
    api_key: "test-openai-key"
  anthropic_direct:
    dialect: anthropic_messages
    base_url: "https://api.anthropic.com"
    api_key: "test-anthropic-key"

_default_budget: &default_budget
  max_steps_per_turn: 64
  max_wall_time_ms: 1800000
  max_consecutive_failures: 5
  max_provider_retries: 3

profiles:
  neutral:
    context_mode: neutral
    budget: *default_budget
    system_preamble: ""
  frontier:
    context_mode: frontier
    budget: *default_budget
    window_policy:
      emergency_compact_ratio: 0.92
      expose_meter: true
    provider_options:
      anthropic:
        native_defer_loading: true
  guided:
    context_mode: guided
    budget: *default_budget
    window_policy:
      clear_ratio: 0.72
      compact_ratio: 0.82

models:
  claude-opus:
    provider: anthropic_direct
    profile: frontier
  qwen3-coder-local:
    provider: magpie_openai
    profile: guided
    context_window: 32768
    max_output_tokens: 4096
  my-private-reasoning:
    like: claude-opus
    provider: magpie_openai
    context_window: 131072

hooks:
  - id: rust-check
    trigger:
      on: on_turn_settling
    command: "cargo check --quiet"
    timeout_ms: 60000
    on_failure: feed_back_to_model

extensions:
  magpie:
    routing_tier: "fast-fallback"
  code_graph_plugin:
    enabled: true
    max_hops: 4
"#;

fn make_tool_desc(
    plugin_id: &str,
    wire_name: &str,
    version: &str,
    description: &str,
    schema: serde_json::Value,
) -> ToolDescriptor {
    ToolDescriptor {
        plugin_id: plugin_id.into(),
        wire_name: wire_name.into(),
        version: version.into(),
        schema_digest: compute_tool_schema_digest(description, &schema),
        description: description.into(),
        json_schema: schema,
        side_effect: SideEffectClass::ReadOnly,
        idempotent_hint: true,
    }
}

fn make_fact_env(seq: u64, payload: Fact) -> FactEnvelope {
    FactEnvelope {
        global_seq: seq,
        thread_id: ThreadId::from("th_unit"),
        thread_seq: seq,
        fact_id: FactId::from(format!("f_{seq}")),
        fact_type: payload.fact_type().to_owned(),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from("corr_unit"),
        idempotency_key: None,
        created_at_ms: seq as i64 * 1000,
        payload,
    }
}

fn make_epoch(
    model_id: &str,
    start_seq: u64,
    rollup: EpochRollup,
    handoff_cas_hash: Option<String>,
) -> ContextEpochProjection {
    ContextEpochProjection {
        epoch_id: EpochId::from("ep_1"),
        thread_id: ThreadId::from("th_unit"),
        epoch_index: 1,
        model_id: model_id.into(),
        manifest: EpochManifest {
            harness_config_hash: "a".repeat(64),
            tool_manifest_hash: "b".repeat(64),
        },
        handoff_cas_hash,
        rollup,
        start_seq,
        end_seq: None,
        status: "active".into(),
        created_at_ms: 1000,
        closed_at_ms: None,
    }
}

fn make_thread() -> ThreadProjection {
    ThreadProjection {
        thread_id: ThreadId::from("th_unit"),
        session_id: None,
        project_root: "/workspace/demo".into(),
        worktree_path: None,
        parent_thread_id: None,
        fork_at_seq: None,
        status: ThreadStatus::Running,
        head_thread_seq: 10,
        active_epoch_id: Some(EpochId::from("ep_1")),
        active_correlation_id: Some(CorrelationId::from("corr_unit")),
        last_checkpoint_id: None,
        total_input_tokens: 1000,
        total_output_tokens: 200,
        total_cached_tokens: 500,
        total_cost_micros: 180_000,
        consecutive_failures: 0,
        title: None,
        created_at_ms: 1000,
        updated_at_ms: 2000,
    }
}

#[test]
fn yaml_config_supports_anchors_like_neutral_fallback_and_extensions() {
    let cfg = ProvidersConfigFile::from_yaml_str(SAMPLE_YAML).expect("parse sample yaml");
    let catalog = ModelCatalog::builtin();

    let opus = cfg
        .resolve_model("claude-opus", &catalog)
        .expect("resolve claude-opus");
    assert_eq!(opus.provider_name, "anthropic_direct");
    assert_eq!(opus.profile_name, "frontier");
    assert_eq!(opus.snapshot.context_mode, ContextEvolutionMode::Frontier);
    assert!(opus.native_defer_loading);
    assert!(native_defer_loading_enabled(&opus.snapshot));
    assert_eq!(opus.snapshot.hooks.len(), 1);
    assert_eq!(opus.snapshot.hooks[0].id, "rust-check");
    assert_eq!(
        opus.snapshot.extensions["code_graph_plugin"]["max_hops"],
        serde_json::json!(4)
    );
    assert_eq!(
        opus.snapshot.extensions[PROVIDER_EXTENSIONS_NAMESPACE]["native_defer_loading"],
        serde_json::json!(true)
    );

    let private_like = cfg
        .resolve_model("my-private-reasoning", &catalog)
        .expect("resolve like model");
    assert_eq!(private_like.provider_name, "magpie_openai");
    assert_eq!(private_like.profile_name, "frontier");
    assert_eq!(private_like.context_window, Some(131_072));
    assert!(private_like.native_defer_loading);
    assert_eq!(
        private_like.snapshot.extensions[PROVIDER_EXTENSIONS_NAMESPACE]["context_window"],
        serde_json::json!(131_072)
    );

    let unlisted = cfg
        .resolve_model("my-lab-unlisted-70b", &catalog)
        .expect("unlisted private model falls back to neutral without error");
    assert_eq!(unlisted.provider_name, "magpie_openai");
    assert_eq!(unlisted.profile_name, "neutral");
    assert_eq!(
        unlisted.snapshot.context_mode,
        ContextEvolutionMode::Neutral
    );
    assert!(!unlisted.native_defer_loading);
    assert!(!native_defer_loading_enabled(&unlisted.snapshot));
    assert_eq!(unlisted.snapshot.budget.max_steps_per_turn, 64);
}

#[test]
fn yaml_config_rejects_cyclic_like_inheritance() {
    let bad = r#"
schema_version: 1
default_provider: p1
providers:
  p1:
    dialect: openai_responses
models:
  a: { like: b }
  b: { like: a }
"#;
    let cfg = ProvidersConfigFile::from_yaml_str(bad).expect("parse yaml");
    let catalog = ModelCatalog::builtin();
    assert!(cfg.resolve_model("a", &catalog).is_err());
}

#[test]
fn canonical_json_hash_is_deterministic_regardless_of_object_key_order() {
    let a = serde_json::json!({
        "z": 1,
        "a": { "d": true, "b": [1, {"y": 2, "x": 3}] }
    });
    let b = serde_json::json!({
        "a": { "b": [1, {"x": 3, "y": 2}], "d": true },
        "z": 1
    });
    assert_eq!(canonical_json_bytes(&a), canonical_json_bytes(&b));
}

#[test]
fn catalog_supports_overlay_file_and_integer_cost_micros() {
    let dir = TempDir::new().expect("temp dir");
    let overlay_path = dir.path().join("models-dev.json");
    std::fs::write(
        &overlay_path,
        r#"{
            "custom-fast": {
                "context_window": 65536,
                "max_output_tokens": 8192,
                "input_micros_per_mtok": 1000000,
                "output_micros_per_mtok": 4000000,
                "cache_read_micros_per_mtok": 100000,
                "supports_prompt_cache": true,
                "supports_defer_loading": false
            }
        }"#,
    )
    .expect("write overlay");

    let catalog = ModelCatalog::builtin()
        .with_overlay_file(&overlay_path)
        .expect("load overlay");
    let entry = catalog.get("custom-fast").expect("custom entry exists");
    assert_eq!(entry.context_window, Some(65_536));
    assert!(entry.supports_prompt_cache);

    let cost = catalog.estimate_cost_micros(
        "custom-fast",
        &TokenUsage {
            input_tokens: 500_000,
            output_tokens: 250_000,
            cache_read_tokens: 1_000_000,
            cache_write_tokens: 0,
            cost_micros: 0,
        },
    );
    assert_eq!(cost, 500_000 + 1_000_000 + 100_000);
}

#[tokio::test]
async fn epoch_manifest_detects_tool_upgrade_and_config_drift() {
    let dir = TempDir::new().expect("temp dir");
    let storage = SqliteStorage::open(dir.path()).expect("open storage");

    let cfg = ProvidersConfigFile::from_yaml_str(SAMPLE_YAML)
        .expect("yaml")
        .resolve_model("claude-opus", &ModelCatalog::builtin())
        .expect("resolve");

    let read_v1 = make_tool_desc(
        "fs-plugin",
        "read",
        "1.0.0",
        "Read file contents",
        serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}}),
    );
    let read_v2 = make_tool_desc(
        "fs-plugin",
        "read",
        "1.1.0",
        "Read file contents with optional pagination offset",
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "offset": {"type": "integer"}
            }
        }),
    );
    assert_eq!(read_v1.wire_name, "read");
    assert_eq!(read_v2.wire_name, "read");
    assert_ne!(read_v1.schema_digest, read_v2.schema_digest);

    let (m1, snap1) = materialize_epoch_manifest(&storage, &cfg.snapshot, vec![read_v1])
        .await
        .expect("m1");
    let (m2, _) = materialize_epoch_manifest(&storage, &cfg.snapshot, vec![read_v2])
        .await
        .expect("m2");

    assert_eq!(m1.harness_config_hash, m2.harness_config_hash);
    assert_ne!(m1.tool_manifest_hash, m2.tool_manifest_hash);
    assert_eq!(snap1.tools[0].wire_name, "read");

    let mut active = make_epoch("claude-opus", 1, EpochRollup::default(), None);
    active.manifest = m1.clone();
    assert_eq!(detect_epoch_drift(&active, "claude-opus", &m1), None);
    assert_eq!(
        detect_epoch_drift(&active, "claude-opus", &m2),
        Some(EpochOpenReason::ToolManifestChanged)
    );
    assert_eq!(
        detect_epoch_drift(&active, "qwen3-coder-local", &m1),
        Some(EpochOpenReason::ModelOrConfigSwitch)
    );
}

#[tokio::test]
async fn lossless_projector_folds_missing_and_orphan_tools_handles_extensions_and_rewind() {
    let dir = TempDir::new().expect("temp dir");
    let storage = Arc::new(SqliteStorage::open(dir.path()).expect("open storage"));

    let big_output = "X".repeat(CAS_INLINE_THRESHOLD_BYTES + 2048);
    let big_ref = storage
        .put_bytes(big_output.as_bytes(), "text/plain")
        .await
        .expect("put big cas");

    let facts = vec![
        make_fact_env(
            1,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("inspect lib.rs").unwrap(),
                attachments: vec![],
                source: "cli".into(),
            },
        ),
        make_fact_env(
            2,
            Fact::LlmCallCommitted {
                step_index: 0,
                epoch_id: EpochId::from("ep_1"),
                model_id: "qwen3-coder-local".into(),
                assistant_text: PayloadOrCas::try_inline("reading file").unwrap(),
                reasoning: None,
                tool_calls: vec![
                    PlannedToolProposal {
                        tool_call_id: ToolCallId::from("tc_read"),
                        wire_name: "read".into(),
                        arguments: PayloadOrCas::try_inline(r#"{"path":"src/lib.rs"}"#).unwrap(),
                    },
                    PlannedToolProposal {
                        tool_call_id: ToolCallId::from("tc_bash_orphan"),
                        wire_name: "bash".into(),
                        arguments: PayloadOrCas::try_inline(r#"{"cmd":"pwd"}"#).unwrap(),
                    },
                    PlannedToolProposal {
                        tool_call_id: ToolCallId::from("tc_bash_live"),
                        wire_name: "bash".into(),
                        arguments: PayloadOrCas::try_inline(r#"{"cmd":"ls"}"#).unwrap(),
                    },
                ],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::ToolUse,
            },
        ),
        make_fact_env(
            3,
            Fact::ToolCallCompleted {
                tool_call_id: ToolCallId::from("tc_read"),
                wire_name: "read".into(),
                is_error: false,
                output: PayloadOrCas::Cas(big_ref.clone()),
                exit_code: Some(0),
                duration_ms: 10,
                recovered: false,
            },
        ),
        make_fact_env(
            4,
            Fact::ToolCallCompleted {
                tool_call_id: ToolCallId::from("tc_bash_live"),
                wire_name: "bash".into(),
                is_error: false,
                output: PayloadOrCas::try_inline("Cargo.toml\nsrc").unwrap(),
                exit_code: Some(0),
                duration_ms: 12,
                recovered: false,
            },
        ),
        make_fact_env(
            5,
            Fact::ProjectRewound {
                from_checkpoint_id: CheckpointId::from("ckpt_2"),
                to_checkpoint_id: CheckpointId::from("ckpt_1"),
                scope: RewindScope::FullProject,
                invalidated_verification_ids: vec!["v_old".into()],
                diff_summary: ProjectDiffSummary::default(),
            },
        ),
        make_fact_env(
            6,
            Fact::ExtensionFact {
                namespace: "hook".into(),
                ext_type: "on_turn_settling".into(),
                critical: false,
                cas_refs: vec![],
                data: serde_json::json!({"hook_id": "rust-check", "succeeded": true}),
            },
        ),
        make_fact_env(
            7,
            Fact::ExtensionFact {
                namespace: "context.delta".into(),
                ext_type: "mcp".into(),
                critical: false,
                cas_refs: vec![],
                data: serde_json::json!({"server": "docs", "note": "tools updated"}),
            },
        ),
    ];

    let active_tools: BTreeSet<&str> = ["bash", "mcp_gateway"].into_iter().collect();
    let epoch = make_epoch(
        "claude-opus",
        1,
        EpochRollup {
            goal: "refactor parser".into(),
            verifications: vec![
                VerificationEvidence {
                    id: "v_old".into(),
                    command_or_source: "cargo test".into(),
                    summary: "old pass".into(),
                    fact_id: FactId::from("f_old"),
                    checkpoint_id: None,
                    status: VerificationStatus::Invalidated {
                        by_fact_id: FactId::from("f_5"),
                        reason: "rewound".into(),
                    },
                    recorded_at_ms: 100,
                },
                VerificationEvidence {
                    id: "v_new".into(),
                    command_or_source: "cargo check".into(),
                    summary: "fresh pass".into(),
                    fact_id: FactId::from("f_6"),
                    checkpoint_id: None,
                    status: VerificationStatus::Valid,
                    recorded_at_ms: 200,
                },
            ],
            ..Default::default()
        },
        None,
    );

    let msgs = project_messages_lossless(&facts, &epoch, &active_tools, 4);
    assert!(matches!(&msgs[0], ProviderMessage::User { content } if content == "inspect lib.rs"));
    match &msgs[1] {
        ProviderMessage::Assistant {
            content,
            tool_calls,
        } => {
            assert_eq!(tool_calls.len(), 1);
            assert_eq!(tool_calls[0].tool_call_id, ToolCallId::from("tc_bash_live"));
            assert!(content.contains("[historical_tool_call read "));
            assert!(content.contains("[historical_tool_call bash "));
        }
        other => panic!("expected assistant message, got {other:?}"),
    }
    match &msgs[2] {
        ProviderMessage::ReadOnlyHistoricalFact { label, body } => {
            assert_eq!(label, "historical_tool_result:read");
            assert!(body.contains("[cleared tool output"));
            assert!(body.contains(&big_ref.blake3[..12]));
        }
        other => panic!("expected cleared historical tool result, got {other:?}"),
    }
    assert!(matches!(
        &msgs[3],
        ProviderMessage::ToolResult { tool_call_id, .. }
            if tool_call_id == &ToolCallId::from("tc_bash_live")
    ));
    assert!(matches!(
        &msgs[4],
        ProviderMessage::ReadOnlyHistoricalFact { label, .. } if label == "project_rewound"
    ));
    assert!(matches!(
        &msgs[5],
        ProviderMessage::ReadOnlyHistoricalFact { label, .. } if label == "hook:on_turn_settling"
    ));
    assert!(matches!(
        &msgs[6],
        ProviderMessage::ReadOnlyHistoricalFact { label, .. } if label == "context.delta:mcp"
    ));

    let cfg = ProvidersConfigFile::from_yaml_str(SAMPLE_YAML)
        .expect("yaml")
        .resolve_model("claude-opus", &ModelCatalog::builtin())
        .expect("resolve");
    let projector = EpochProjector::new(storage, Arc::new(ModelCatalog::builtin()));
    let manifest = ToolManifestSnapshot::canonical(
        1,
        vec![make_tool_desc(
            "shell",
            "bash",
            "1.0.0",
            "Run shell",
            serde_json::json!({"type": "object"}),
        )],
    );
    let meter = ResourceMeter {
        total_cost_micros: 180_000,
        active_context_tokens_est: 42_000,
        context_window_limit: Some(200_000),
        elapsed_ms: 12_000,
        ..Default::default()
    };
    let req = projector
        .project(
            &make_thread(),
            &epoch,
            &facts,
            &cfg.snapshot,
            &manifest,
            &meter,
        )
        .await
        .expect("project");

    let sys_joined = req.system_blocks.join("\n");
    assert!(sys_joined.contains("refactor parser"));
    assert!(sys_joined.contains("fresh pass"));
    assert!(!sys_joined.contains("old pass"));
    assert!(
        !sys_joined.contains("[meter]"),
        "volatile [meter] must never sit in system_blocks and bust prompt cache"
    );
    assert!(matches!(
        req.messages.last(),
        Some(ProviderMessage::ReadOnlyHistoricalFact { label, body })
            if label == "meter" && body.contains("[meter] ctx=42000/200000")
    ));

    let meter_later = ResourceMeter {
        total_cost_micros: 250_000,
        active_context_tokens_est: 55_000,
        context_window_limit: Some(200_000),
        elapsed_ms: 99_000,
        ..Default::default()
    };
    let req_later = projector
        .project(
            &make_thread(),
            &epoch,
            &facts,
            &cfg.snapshot,
            &manifest,
            &meter_later,
        )
        .await
        .expect("project later");
    assert_eq!(
        req.system_blocks, req_later.system_blocks,
        "system_blocks prefix must stay byte-identical across meter ticks"
    );
}

#[test]
fn openai_wire_mapping_sets_prompt_cache_key_store_false_and_folds_historical_fact() {
    let req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "gpt-5.4".into(),
            manifest: EpochManifest {
                harness_config_hash: "c".repeat(64),
                tool_manifest_hash: "t".repeat(64),
            },
        },
        system_blocks: vec!["You are helpful.".into()],
        messages: vec![
            ProviderMessage::User {
                content: "hi".into(),
            },
            ProviderMessage::ReadOnlyHistoricalFact {
                label: "historical_tool_result:read".into(),
                body: "fn main() {}".into(),
            },
        ],
        tools: vec![make_tool_desc(
            "shell",
            "bash",
            "1.0.0",
            "Run bash",
            serde_json::json!({"type": "object"}),
        )],
        max_output_tokens: Some(1024),
        temperature: Some(0.2),
        provider_options: BTreeMap::from([
            (
                "openai".into(),
                serde_json::json!({"reasoning": {"effort": "high"}}),
            ),
            ("native_defer_loading".into(), serde_json::json!(true)),
        ]),
    };

    let body = build_create_response(&req);
    assert_eq!(body.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(body.store, Some(false));
    assert_eq!(body.stream, Some(true));
    assert_eq!(body.instructions.as_deref(), Some("You are helpful."));
    assert!(
        body.prompt_cache_key
            .as_deref()
            .is_some_and(|k| k.starts_with("xylitol:"))
    );
    let json = serde_json::to_value(&body).expect("serialize responses req");
    let input_arr = json["input"].as_array().expect("input items array");
    assert_eq!(input_arr.len(), 2);
    assert!(
        input_arr[1]["content"]
            .as_str()
            .is_some_and(|s| s.contains("[historical_fact:historical_tool_result:read]"))
    );
}

#[test]
fn anthropic_wire_mapping_sets_cache_breakpoints_defer_loading_and_compaction() {
    let req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "claude-opus".into(),
            manifest: EpochManifest {
                harness_config_hash: "c".repeat(64),
                tool_manifest_hash: "t".repeat(64),
            },
        },
        system_blocks: vec!["Block 1".into(), "Block 2".into()],
        messages: vec![
            ProviderMessage::User {
                content: "first".into(),
            },
            ProviderMessage::ReadOnlyHistoricalFact {
                label: "context.delta:mcp".into(),
                body: "added docs".into(),
            },
            ProviderMessage::Assistant {
                content: "calling bash".into(),
                tool_calls: vec![ProviderToolCall {
                    tool_call_id: ToolCallId::from("tu_1"),
                    wire_name: "bash".into(),
                    arguments_json: r#"{"cmd":"ls"}"#.into(),
                }],
            },
            ProviderMessage::ToolResult {
                tool_call_id: ToolCallId::from("tu_1"),
                wire_name: "bash".into(),
                is_error: false,
                content: "ok".into(),
            },
        ],
        tools: vec![
            make_tool_desc(
                "builtin",
                "bash",
                "1.0.0",
                "Run shell",
                serde_json::json!({"type": "object", "properties": {"cmd": {"type": "string"}}}),
            ),
            make_tool_desc(
                "mcp:docs",
                "docs_search",
                "1.0.0",
                "Search docs",
                serde_json::json!({"type": "object", "properties": {"q": {"type": "string"}}}),
            ),
        ],
        max_output_tokens: Some(2048),
        temperature: None,
        provider_options: BTreeMap::from([(
            "anthropic".into(),
            serde_json::json!({
                "native_defer_loading": true,
                "compaction": {"enabled": true}
            }),
        )]),
    };

    let wire = build_anthropic_wire_request(&req);
    let json = wire.to_json_value().expect("serialize anthropic wire");

    // ~keep 验证最后一条 system block 带 ephemeral 缓存断点。
    let sys = json["system"].as_array().expect("system blocks");
    assert_eq!(sys.len(), 2);
    assert!(sys[0].get("cache_control").is_none());
    assert_eq!(sys[1]["cache_control"]["type"], "ephemeral");

    // ~keep 验证连续两条 user（User + ReadOnlyHistoricalFact）已合并，避免违反 Anthropic 交替约束。
    let msgs = json["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0]["role"], "user");
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(msgs[2]["role"], "user");

    // ~keep 验证非 deferred 工具带 cache_control，MCP 工具带 defer_loading 且附带原生工具搜索声明。
    let tools = json["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 3);
    assert_eq!(tools[0]["name"], "bash");
    assert_eq!(tools[0]["cache_control"]["type"], "ephemeral");
    assert_eq!(tools[1]["name"], "docs_search");
    assert_eq!(tools[1]["defer_loading"], true);
    assert!(tools[1].get("cache_control").is_none());
    assert!(
        tools[2]["type"]
            .as_str()
            .is_some_and(|t| t.starts_with("tool_search_tool_bm25"))
    );

    assert_eq!(json["compaction"]["enabled"], true);
}

#[derive(Clone)]
struct MockCaptureState {
    last_body: Arc<Mutex<Option<serde_json::Value>>>,
    sse_payload: Arc<String>,
    status: StatusCode,
}

async fn mock_sse_handler(
    State(state): State<MockCaptureState>,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    *state.last_body.lock().unwrap() = Some(body);
    if state.status != StatusCode::OK {
        return (
            state.status,
            [("content-type", "application/json")],
            r#"{"error":{"type":"invalid_request_error","message":"mock error"}}"#.to_owned(),
        )
            .into_response();
    }
    (
        StatusCode::OK,
        [("content-type", "text/event-stream")],
        (*state.sse_payload).clone(),
    )
        .into_response()
}

async fn spawn_mock_server(
    path: &str,
    sse_payload: String,
    status: StatusCode,
) -> (String, Arc<Mutex<Option<serde_json::Value>>>) {
    let captured = Arc::new(Mutex::new(None));
    let state = MockCaptureState {
        last_body: Arc::clone(&captured),
        sse_payload: Arc::new(sse_payload),
        status,
    };
    let app = Router::new()
        .route(path, post(mock_sse_handler))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), captured)
}

#[tokio::test]
async fn openai_provider_streams_sse_parses_tool_calls_and_maps_errors() {
    let sse = concat!(
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"sequence_number\":1,\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"Hello \"}\n\n",
        "event: response.reasoning_summary_text.delta\n",
        "data: {\"type\":\"response.reasoning_summary_text.delta\",\"sequence_number\":2,\"item_id\":\"rs_1\",\"output_index\":0,\"summary_index\":0,\"delta\":\"thinking\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"sequence_number\":3,\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"world\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"sequence_number\":4,\"response\":{\"id\":\"resp_1\",\"object\":\"response\",\"created_at\":1700000000,\"status\":\"completed\",\"model\":\"gpt-5.4\",\"output\":[{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hello world\",\"annotations\":[]}]},{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_42\",\"name\":\"bash\",\"arguments\":\"{\\\"cmd\\\":\\\"ls\\\"}\",\"status\":\"completed\"}],\"usage\":{\"input_tokens\":100,\"input_tokens_details\":{\"cached_tokens\":40},\"output_tokens\":20,\"output_tokens_details\":{\"reasoning_tokens\":5},\"total_tokens\":120}}}\n\n",
    );
    let (base, captured) = spawn_mock_server("/v1/responses", sse.into(), StatusCode::OK).await;
    let provider = OpenAiResponsesProvider::new(
        "mock_openai",
        format!("{base}/v1"),
        "sk-test",
        Arc::new(ModelCatalog::builtin()),
    );

    let req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "gpt-5.4".into(),
            manifest: EpochManifest {
                harness_config_hash: "c".repeat(64),
                tool_manifest_hash: "t".repeat(64),
            },
        },
        system_blocks: vec!["sys".into()],
        messages: vec![ProviderMessage::User {
            content: "hi".into(),
        }],
        tools: vec![],
        max_output_tokens: Some(128),
        temperature: None,
        provider_options: BTreeMap::new(),
    };

    let (tx, mut rx) = mpsc::channel(16);
    let resp = provider
        .complete(req.clone(), tx, CancellationToken::new())
        .await
        .expect("complete");
    assert_eq!(resp.assistant_text, "Hello world");
    assert_eq!(resp.reasoning.as_deref(), Some("thinking"));
    assert_eq!(resp.tool_calls.len(), 1);
    assert_eq!(resp.tool_calls[0].tool_call_id, ToolCallId::from("call_42"));
    assert_eq!(resp.tool_calls[0].wire_name, "bash");
    assert_eq!(resp.usage.input_tokens, 100);
    assert_eq!(resp.usage.cache_read_tokens, 40);
    assert_eq!(resp.usage.output_tokens, 20);
    assert_eq!(resp.finish_reason, FinishReason::ToolUse);

    let mut deltas = Vec::new();
    while let Ok(d) = rx.try_recv() {
        deltas.push(d);
    }
    assert_eq!(deltas.len(), 3);
    assert!(captured.lock().unwrap().is_some());

    let cancel = CancellationToken::new();
    cancel.cancel();
    let (tx2, _rx2) = mpsc::channel(4);
    let err = provider
        .complete(req.clone(), tx2, cancel)
        .await
        .expect_err("cancelled");
    assert!(matches!(err, ProviderError::Cancelled));

    let (base_429, _) = spawn_mock_server(
        "/v1/responses",
        String::new(),
        StatusCode::TOO_MANY_REQUESTS,
    )
    .await;
    let p_429 = OpenAiResponsesProvider::new(
        "mock_429",
        format!("{base_429}/v1"),
        "sk-test",
        Arc::new(ModelCatalog::builtin()),
    );
    let (tx3, _rx3) = mpsc::channel(4);
    let err_429 = p_429
        .complete(req, tx3, CancellationToken::new())
        .await
        .expect_err("429 transient");
    assert!(matches!(err_429, ProviderError::Transient(_)));
}

#[tokio::test]
async fn anthropic_provider_streams_sse_and_router_dispatches_by_model() {
    let sse = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_01\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"model\":\"claude-opus\",\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":80,\"cache_creation_input_tokens\":20,\"cache_read_input_tokens\":50,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"plan\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Done!\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_9\",\"name\":\"bash\",\"input\":{}}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"cmd\\\":\\\"echo hi\\\"}\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":33}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    let (base, captured) = spawn_mock_server("/v1/messages", sse.into(), StatusCode::OK).await;
    let anthropic_provider = Arc::new(
        AnthropicMessagesProvider::new(
            "anthropic_direct",
            base,
            "sk-ant-test",
            Arc::new(ModelCatalog::builtin()),
        )
        .expect("build anthropic provider"),
    );

    let router = ProviderRouter::new(
        BTreeMap::from([(
            "anthropic_direct".into(),
            anthropic_provider as Arc<dyn ModelProvider>,
        )]),
        BTreeMap::from([("claude-opus".into(), "anthropic_direct".into())]),
        "anthropic_direct",
    );

    let req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "claude-opus".into(),
            manifest: EpochManifest {
                harness_config_hash: "c".repeat(64),
                tool_manifest_hash: "t".repeat(64),
            },
        },
        system_blocks: vec!["sys".into()],
        messages: vec![ProviderMessage::User {
            content: "run".into(),
        }],
        tools: vec![],
        max_output_tokens: Some(256),
        temperature: None,
        provider_options: BTreeMap::new(),
    };

    let (tx, mut rx) = mpsc::channel(16);
    let resp = router
        .complete(req, tx, CancellationToken::new())
        .await
        .expect("anthropic sse");
    assert_eq!(resp.model_id, "claude-opus");
    assert_eq!(resp.assistant_text, "Done!");
    assert_eq!(resp.reasoning.as_deref(), Some("plan"));
    assert_eq!(resp.tool_calls.len(), 1);
    assert_eq!(resp.tool_calls[0].tool_call_id, ToolCallId::from("toolu_9"));
    assert_eq!(resp.tool_calls[0].arguments_json, r#"{"cmd":"echo hi"}"#);
    assert_eq!(resp.usage.input_tokens, 80);
    assert_eq!(resp.usage.cache_read_tokens, 50);
    assert_eq!(resp.usage.cache_write_tokens, 20);
    assert_eq!(resp.usage.output_tokens, 33);
    assert_eq!(resp.finish_reason, FinishReason::ToolUse);

    let mut deltas = Vec::new();
    while let Ok(d) = rx.try_recv() {
        deltas.push(d);
    }
    assert_eq!(deltas.len(), 2);
    assert!(captured.lock().unwrap().is_some());
}

const PROFILE_SELECTION_YAML: &str = r#"
schema_version: 1
default_provider: local_gateway
providers:
  local_gateway:
    dialect: openai_responses
profiles:
  frontier:
    context_mode: frontier
    tools:
      include: ["bash", "read", "edit", "write"]
      wire_map:
        edit: "builtin.edit@latest"
  k32_flash:
    context_mode: guided
    tools:
      include: ["bash", "read", "edit", "write", "glob", "grep"]
      exclude: ["plugin_mount"]
      wire_map:
        edit: "builtin.edit.guided@1.0"
    governance:
      effort_escalator:
        base_effort: low
        escalated_effort: high
        consecutive_tool_errors: 2
        escalate_on_hook_failure: true
      reasoning_breaker:
        enabled: true
        max_reasoning_chars_without_output: 4096
        max_reflection_markers: 6
        repeat_window_chars: 120
        repeat_threshold: 3
        convergence_max_output_tokens: 1024
      scoped_budget_gate:
        enabled: true
        max_readonly_calls_per_turn: 12
        allowed_extra_roots: []
      prompt_compiler:
        enabled: false
  child_profile:
    like: k32_flash_base
    tools:
      include: ["bash"]
models:
  frontier-model:
    profile: frontier
  k32-model:
    profile: k32_flash
  inherited-model:
    like: k32_flash_base
  child-model:
    profile: child_profile
"#;

#[test]
fn u9_profile_tools_governance_and_builtin_like_template_resolve() {
    let cfg = ProvidersConfigFile::from_yaml_str(PROFILE_SELECTION_YAML).expect("parse profiles");
    let catalog = ModelCatalog::builtin();

    let frontier = cfg
        .resolve_model("frontier-model", &catalog)
        .expect("resolve frontier");
    let frontier_tools = configured_profile_tools(&frontier.snapshot).expect("read frontier tools");
    assert_eq!(
        frontier_tools.include,
        vec!["bash", "read", "edit", "write"]
    );
    assert!(frontier_tools.exclude.is_empty());
    assert_eq!(
        frontier_tools.wire_map.get("edit").map(String::as_str),
        Some("builtin.edit@latest")
    );
    assert!(
        configured_governance(&frontier.snapshot)
            .expect("frontier governance")
            .effort_escalator
            .is_none()
    );

    let k32 = cfg
        .resolve_model("k32-model", &catalog)
        .expect("resolve k32_flash");
    assert_eq!(k32.profile_name, "k32_flash");
    let k32_tools = configured_profile_tools(&k32.snapshot).expect("k32 tools");
    assert_eq!(
        k32_tools.include,
        vec!["bash", "read", "edit", "write", "glob", "grep"]
    );
    assert_eq!(k32_tools.exclude, vec!["plugin_mount"]);
    assert_eq!(
        k32_tools.wire_map.get("edit").map(String::as_str),
        Some("builtin.edit.guided@1.0")
    );
    let k32_governance = configured_governance(&k32.snapshot).expect("k32 governance");
    let effort = k32_governance
        .effort_escalator
        .as_ref()
        .expect("effort escalator");
    assert_eq!(effort.base_effort, "low");
    assert_eq!(effort.escalated_effort, "high");
    assert_eq!(effort.consecutive_tool_errors, 2);
    assert!(effort.escalate_on_hook_failure);
    let breaker = k32_governance
        .reasoning_breaker
        .as_ref()
        .expect("reasoning breaker");
    assert!(breaker.enabled);
    assert_eq!(breaker.max_reasoning_chars_without_output, 4096);
    assert_eq!(breaker.max_reflection_markers, 6);
    assert_eq!(breaker.repeat_window_chars, 120);
    assert_eq!(breaker.repeat_threshold, 3);
    assert_eq!(breaker.convergence_max_output_tokens, 1024);
    let gate = k32_governance
        .scoped_budget_gate
        .as_ref()
        .expect("scoped budget gate");
    assert!(gate.enabled);
    assert_eq!(gate.max_readonly_calls_per_turn, 12);
    assert!(gate.allowed_extra_roots.is_empty());
    assert!(
        !k32_governance
            .prompt_compiler
            .as_ref()
            .expect("prompt compiler config")
            .enabled
    );
    assert_eq!(
        k32.snapshot.extensions[PROVIDER_EXTENSIONS_NAMESPACE]["governance"]["reasoning_breaker"]["enabled"],
        serde_json::json!(true)
    );

    let inherited = cfg
        .resolve_model("inherited-model", &catalog)
        .expect("resolve builtin like");
    assert_eq!(inherited.profile_name, BUILTIN_K32_FLASH_PROFILE);
    assert_eq!(
        inherited.snapshot.context_mode,
        ContextEvolutionMode::Guided
    );
    assert!(inherited.system_preamble.contains("Draft-chain reasoning"));
    assert!(inherited.system_preamble.contains("Hard exploration fence"));
    let inherited_tools = configured_profile_tools(&inherited.snapshot).expect("inherited tools");
    assert!(inherited_tools.include.contains(&"grep".to_owned()));
    assert!(inherited_tools.include.contains(&"glob".to_owned()));
    let inherited_governance =
        configured_governance(&inherited.snapshot).expect("inherited governance");
    assert_eq!(
        inherited_governance
            .effort_escalator
            .expect("inherited effort escalator")
            .base_effort,
        "low"
    );
    assert!(
        inherited_governance
            .reasoning_breaker
            .expect("inherited reasoning breaker")
            .enabled
    );
    assert!(
        inherited_governance
            .scoped_budget_gate
            .expect("inherited scoped gate")
            .enabled
    );

    let child = cfg
        .resolve_model("child-model", &catalog)
        .expect("resolve profile like");
    assert_eq!(child.profile_name, "child_profile");
    assert_eq!(child.snapshot.context_mode, ContextEvolutionMode::Guided);
    assert!(child.system_preamble.contains("Reflection cap"));
    let child_tools = configured_profile_tools(&child.snapshot).expect("child tools");
    assert_eq!(child_tools.include, vec!["bash"]);
    assert!(
        configured_governance(&child.snapshot)
            .expect("child governance")
            .reasoning_breaker
            .expect("inherited breaker")
            .enabled
    );
}

#[test]
fn u9_invalid_tools_and_governance_config_are_explicit_errors() {
    let bad_tools = r#"
schema_version: 1
default_provider: p1
providers:
  p1:
    dialect: openai_responses
profiles:
  broken:
    tools:
      include: "bash"
"#;
    assert!(
        ProvidersConfigFile::from_yaml_str(bad_tools).is_err(),
        "tools.include with wrong type must be rejected"
    );

    let bad_governance = r#"
schema_version: 1
default_provider: p1
providers:
  p1:
    dialect: openai_responses
profiles:
  broken:
    governance:
      reasoning_breaker:
        max_reflection_markers: "six"
"#;
    assert!(
        ProvidersConfigFile::from_yaml_str(bad_governance).is_err(),
        "governance field with wrong type must be rejected"
    );

    let cfg = ProvidersConfigFile::from_yaml_str(PROFILE_SELECTION_YAML).expect("parse profiles");
    let mut snapshot = cfg
        .resolve_model("k32-model", &ModelCatalog::builtin())
        .expect("resolve k32")
        .snapshot;
    let providers_ext = snapshot
        .extensions
        .get_mut(PROVIDER_EXTENSIONS_NAMESPACE)
        .expect("providers extension");
    providers_ext["tools"] = serde_json::json!("not-an-object");
    providers_ext["governance"] = serde_json::json!({"reasoning_breaker": "bad"});
    assert!(configured_profile_tools(&snapshot).is_err());
    assert!(configured_governance(&snapshot).is_err());
}

fn context_delta_fact(seq: u64, ext_type: &str, data: serde_json::Value) -> FactEnvelope {
    make_fact_env(
        seq,
        Fact::ExtensionFact {
            namespace: "context.delta".into(),
            ext_type: ext_type.into(),
            critical: false,
            cas_refs: vec![],
            data,
        },
    )
}

fn guided_config_with_tiny_window() -> HarnessConfigSnapshot {
    let mut config = HarnessConfigSnapshot {
        schema_version: 1,
        profile_name: "guided".into(),
        model_id: "k32-test".into(),
        context_mode: ContextEvolutionMode::Guided,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: BTreeMap::new(),
    };
    config.extensions.insert(
        PROVIDER_EXTENSIONS_NAMESPACE.into(),
        serde_json::json!({
            "system_preamble": "stable preamble",
            "context_window": 1,
            "window_policy": {
                "clear_ratio": 0.72,
                "compact_ratio": 0.0,
                "emergency_compact_ratio": 0.0,
                "keep_recent_steps": 4,
                "expose_meter": false
            }
        }),
    );
    config
}

struct FixedSummaryProvider {
    text: String,
}

#[async_trait]
impl ModelProvider for FixedSummaryProvider {
    fn provider_id(&self) -> &str {
        "fixed_summary"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        Ok(LlmResponse {
            model_id: req.fingerprint.model_id,
            assistant_text: self.text.clone(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        })
    }
}

#[tokio::test]
async fn u1_same_epoch_context_delta_prefix_is_byte_stable_and_append_only() {
    let dir = TempDir::new().expect("temp dir");
    let storage = Arc::new(SqliteStorage::open(dir.path()).expect("open storage"));
    let projector = EpochProjector::new(storage, Arc::new(ModelCatalog::builtin()));
    let config = guided_config_with_tiny_window();
    let manifest = ToolManifestSnapshot::canonical(
        1,
        vec![make_tool_desc(
            "test",
            "read",
            "1.0.0",
            "read",
            serde_json::json!({"type": "object"}),
        )],
    );
    let meter = ResourceMeter::default();
    let mut epoch = make_epoch("k32-test", 1, EpochRollup::default(), None);
    epoch.epoch_id = EpochId::from("ep_u1");
    let open_fact = make_fact_env(
        2,
        Fact::ContextEpochOpened {
            epoch_id: epoch.epoch_id.clone(),
            epoch_index: 1,
            model_id: "k32-test".into(),
            manifest: epoch.manifest.clone(),
            start_seq: 1,
            handoff_cas_ref: None,
            rollup: EpochRollup::default(),
            open_reason: EpochOpenReason::Initial,
        },
    );
    let base = vec![
        make_fact_env(
            1,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("inspect src").unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        open_fact,
        context_delta_fact(
            3,
            "file_drift",
            serde_json::json!({
                "key": "file:src/lib.rs",
                "action": "update",
                "content_hash": "h1",
                "rendered_text": "file v1"
            }),
        ),
        make_fact_env(
            4,
            Fact::LlmCallCommitted {
                step_index: 0,
                epoch_id: epoch.epoch_id.clone(),
                model_id: "k32-test".into(),
                assistant_text: PayloadOrCas::try_inline("step one").unwrap(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            },
        ),
        context_delta_fact(
            5,
            "time_context",
            serde_json::json!({
                "key": "time:clock",
                "action": "update",
                "content_hash": "t1",
                "rendered_text": "10:00"
            }),
        ),
    ];
    let mut step1 = base.clone();
    step1.push(context_delta_fact(
        6,
        "file_drift",
        serde_json::json!({
            "key": "file:src/lib.rs",
            "action": "update",
            "content_hash": "h2",
            "rendered_text": "file v2"
        }),
    ));
    let mut step2 = step1.clone();
    step2.push(context_delta_fact(
        7,
        "time_context",
        serde_json::json!({
            "key": "time:clock",
            "action": "supersede",
            "content_hash": "t2",
            "rendered_text": "10:16 elapsed 16m"
        }),
    ));
    let mut step3 = step2.clone();
    step3.push(context_delta_fact(
        8,
        "mcp",
        serde_json::json!({
            "key": "mcp:hub",
            "action": "remove",
            "content_hash": "m0",
            "rendered_text": "The earlier instructions supplied by MCP server 'docs' no longer apply."
        }),
    ));

    let variants = [base.clone(), step1, step2, step3];
    let mut previous_system: Option<Vec<String>> = None;
    let mut previous_messages: Option<Vec<u8>> = None;
    let mut previous_len = 0usize;
    for (index, facts) in variants.iter().enumerate() {
        let req = projector
            .project(&make_thread(), &epoch, facts, &config, &manifest, &meter)
            .await
            .expect("project");
        if let Some(system) = &previous_system {
            assert_eq!(
                &req.system_blocks, system,
                "system prefix drifted at {index}"
            );
        }
        if let Some(previous) = &previous_messages {
            let current_prefix = &req.messages[..previous_len];
            assert_eq!(
                &serde_json::to_vec(current_prefix).unwrap(),
                previous,
                "message prefix drifted at {index}"
            );
        }
        previous_system = Some(req.system_blocks.clone());
        previous_len = req.messages.len();
        previous_messages = Some(serde_json::to_vec(&req.messages).unwrap());
    }

    let final_req = projector
        .project(
            &make_thread(),
            &epoch,
            &variants[3],
            &config,
            &manifest,
            &meter,
        )
        .await
        .expect("project final");
    let delta_bodies: Vec<String> = final_req
        .messages
        .iter()
        .filter_map(|message| match message {
            ProviderMessage::ReadOnlyHistoricalFact { label, body }
                if label.starts_with("context.delta:") =>
            {
                Some(body.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        delta_bodies,
        vec![
            "file v1".to_owned(),
            "10:00".to_owned(),
            "file v2".to_owned(),
            "10:16 elapsed 16m".to_owned(),
            "The earlier instructions supplied by MCP server 'docs' no longer apply.".to_owned(),
        ],
        "same-epoch context deltas must remain appended without treeshake"
    );
}

#[test]
fn u2_cross_epoch_treeshake_keeps_latest_history_and_appends_current_region() {
    let mut epoch = make_epoch("k32-test", 1, EpochRollup::default(), None);
    epoch.epoch_id = EpochId::from("ep_u2_new");
    let legacy_one = serde_json::json!({"server": "docs", "note": "legacy one"});
    let legacy_two = serde_json::json!({"server": "legacy", "note": "legacy two"});
    let facts = vec![
        make_fact_env(
            1,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("hello").unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        context_delta_fact(2, "mcp", legacy_one.clone()),
        context_delta_fact(
            3,
            "file_drift",
            serde_json::json!({
                "key": "file:src/a.rs",
                "action": "update",
                "rendered_text": "A v1"
            }),
        ),
        context_delta_fact(
            4,
            "time_context",
            serde_json::json!({
                "key": "time:clock",
                "action": "update",
                "rendered_text": "10:00"
            }),
        ),
        context_delta_fact(
            5,
            "file_drift",
            serde_json::json!({
                "key": "file:src/a.rs",
                "action": "update",
                "rendered_text": "A v2"
            }),
        ),
        context_delta_fact(6, "mcp", legacy_two.clone()),
        context_delta_fact(
            7,
            "time_context",
            serde_json::json!({
                "key": "time:clock",
                "action": "remove",
                "rendered_text": "time withdrawn"
            }),
        ),
        make_fact_env(
            10,
            Fact::ContextEpochOpened {
                epoch_id: epoch.epoch_id.clone(),
                epoch_index: 2,
                model_id: "k32-test".into(),
                manifest: epoch.manifest.clone(),
                start_seq: 1,
                handoff_cas_ref: None,
                rollup: EpochRollup::default(),
                open_reason: EpochOpenReason::ModelOrConfigSwitch,
            },
        ),
        context_delta_fact(
            11,
            "file_drift",
            serde_json::json!({
                "key": "file:src/a.rs",
                "action": "supersede",
                "rendered_text": "A v3"
            }),
        ),
        context_delta_fact(
            12,
            "file_drift",
            serde_json::json!({
                "key": "file:src/a.rs",
                "action": "update",
                "rendered_text": "A v4"
            }),
        ),
        context_delta_fact(
            13,
            "time_context",
            serde_json::json!({
                "key": "time:clock",
                "action": "remove",
                "rendered_text": "current time withdrawn"
            }),
        ),
    ];
    let active_tools: BTreeSet<&str> = ["read"].into_iter().collect();
    let messages = project_messages_lossless(&facts, &epoch, &active_tools, 0);
    assert_eq!(messages.len(), 7);
    assert!(matches!(&messages[0], ProviderMessage::User { content } if content == "hello"));
    assert!(matches!(
        &messages[1],
        ProviderMessage::ReadOnlyHistoricalFact { body, .. } if body == &legacy_one.to_string()
    ));
    assert!(matches!(
        &messages[2],
        ProviderMessage::ReadOnlyHistoricalFact { body, .. } if body == "A v2"
    ));
    assert!(matches!(
        &messages[3],
        ProviderMessage::ReadOnlyHistoricalFact { body, .. } if body == &legacy_two.to_string()
    ));
    assert!(matches!(
        &messages[4],
        ProviderMessage::ReadOnlyHistoricalFact { body, .. } if body == "A v3"
    ));
    assert!(matches!(
        &messages[5],
        ProviderMessage::ReadOnlyHistoricalFact { body, .. } if body == "A v4"
    ));
    assert!(matches!(
        &messages[6],
        ProviderMessage::ReadOnlyHistoricalFact { body, .. } if body == "current time withdrawn"
    ));
}

#[tokio::test]
async fn u2_compaction_snapshots_surviving_context_delta_and_rehydrates() {
    let dir = TempDir::new().expect("temp dir");
    let storage = Arc::new(SqliteStorage::open(dir.path()).expect("open storage"));
    let cas_store: Arc<dyn CasStore> = storage.clone();
    let projector = EpochProjector::new(cas_store, Arc::new(ModelCatalog::builtin()));
    let config = guided_config_with_tiny_window();
    let manifest = ToolManifestSnapshot::canonical(
        1,
        vec![make_tool_desc(
            "test",
            "read",
            "1.0.0",
            "read",
            serde_json::json!({"type": "object"}),
        )],
    );
    let mut epoch_old = make_epoch(
        "k32-test",
        1,
        EpochRollup {
            goal: "ship snapshot".into(),
            ..Default::default()
        },
        None,
    );
    epoch_old.epoch_id = EpochId::from("ep_u2_old");
    let facts = vec![
        make_fact_env(
            1,
            Fact::ContextEpochOpened {
                epoch_id: epoch_old.epoch_id.clone(),
                epoch_index: 1,
                model_id: "k32-test".into(),
                manifest: epoch_old.manifest.clone(),
                start_seq: 1,
                handoff_cas_ref: None,
                rollup: epoch_old.rollup.clone(),
                open_reason: EpochOpenReason::Initial,
            },
        ),
        make_fact_env(
            2,
            Fact::UserInputAccepted {
                content: PayloadOrCas::try_inline("hi").unwrap(),
                attachments: vec![],
                source: "test".into(),
            },
        ),
        context_delta_fact(
            3,
            "file_drift",
            serde_json::json!({
                "key": "file:src/a.rs",
                "action": "update",
                "rendered_text": "A v1"
            }),
        ),
        context_delta_fact(
            4,
            "time_context",
            serde_json::json!({
                "key": "time:clock",
                "action": "update",
                "rendered_text": "10:00"
            }),
        ),
        context_delta_fact(
            5,
            "file_drift",
            serde_json::json!({
                "key": "file:src/a.rs",
                "action": "update",
                "rendered_text": "A v2"
            }),
        ),
        context_delta_fact(
            6,
            "git_state",
            serde_json::json!({
                "key": "git:head",
                "action": "update",
                "rendered_text": "head old"
            }),
        ),
        context_delta_fact(
            7,
            "git_state",
            serde_json::json!({
                "key": "git:head",
                "action": "remove",
                "rendered_text": "git withdrawn"
            }),
        ),
    ];
    let req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "k32-test".into(),
            manifest: epoch_old.manifest.clone(),
        },
        system_blocks: vec!["summarize me".into()],
        messages: vec![ProviderMessage::User {
            content: "retain important context ".repeat(20),
        }],
        tools: vec![],
        max_output_tokens: None,
        temperature: None,
        provider_options: BTreeMap::new(),
    };
    let guard = DefaultWindowGuard::new(
        Arc::new(FixedSummaryProvider {
            text: "compacted summary".into(),
        }),
        Arc::new(ModelCatalog::builtin()),
    );
    let plan = guard
        .evaluate_and_compact_with_facts(
            &facts,
            &make_thread(),
            &epoch_old,
            &config,
            &req,
            CancellationToken::new(),
        )
        .await
        .expect("compact")
        .expect("compaction plan");
    let snapshot = plan
        .next_rollup
        .extensions
        .get(CONTEXT_DELTA_SNAPSHOT_KEY)
        .expect("snapshot extension");
    let entries = snapshot.as_array().expect("snapshot array");
    let keys: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry.get("key").and_then(|v| v.as_str()))
        .collect();
    assert_eq!(keys, vec!["file:src/a.rs", "time:clock"]);
    let rendered: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry.get("rendered_text").and_then(|v| v.as_str()))
        .collect();
    assert_eq!(rendered, vec!["A v2", "10:00"]);
    assert!(
        serde_json::to_vec(snapshot).unwrap().len() <= CONTEXT_DELTA_SNAPSHOT_MAX_BYTES,
        "snapshot must stay within its byte budget"
    );

    let handoff_ref = storage
        .put_bytes(plan.handoff_text.as_bytes(), "text/markdown")
        .await
        .expect("put handoff");
    let mut epoch_new = make_epoch(
        "k32-test",
        8,
        plan.next_rollup.clone(),
        Some(handoff_ref.blake3),
    );
    epoch_new.epoch_id = EpochId::from("ep_u2_new");
    epoch_new.epoch_index = 2;
    let mut new_facts = facts.clone();
    new_facts.push(make_fact_env(
        8,
        Fact::ContextEpochOpened {
            epoch_id: epoch_new.epoch_id.clone(),
            epoch_index: 2,
            model_id: "k32-test".into(),
            manifest: epoch_new.manifest.clone(),
            start_seq: 8,
            handoff_cas_ref: None,
            rollup: plan.next_rollup.clone(),
            open_reason: EpochOpenReason::Compacted,
        },
    ));
    let rehydrated_req = projector
        .project(
            &make_thread(),
            &epoch_new,
            &new_facts,
            &config,
            &manifest,
            &ResourceMeter::default(),
        )
        .await
        .expect("project compacted epoch");
    let system_text = rehydrated_req.system_blocks.join("\n");
    assert!(system_text.contains("compacted summary"));
    assert!(system_text.contains("## Restored Environment Context"));
    assert!(system_text.contains("[context.delta:file:src/a.rs]\nA v2"));
    assert!(system_text.contains("[context.delta:time:clock]\n10:00"));
    assert!(!system_text.contains("A v1"));
    assert!(!system_text.contains("git:head"));
    assert!(!system_text.contains("git withdrawn"));

    let mut oversized_facts = Vec::new();
    oversized_facts.push(make_fact_env(
        1,
        Fact::ContextEpochOpened {
            epoch_id: epoch_old.epoch_id.clone(),
            epoch_index: 1,
            model_id: "k32-test".into(),
            manifest: epoch_old.manifest.clone(),
            start_seq: 1,
            handoff_cas_ref: None,
            rollup: EpochRollup::default(),
            open_reason: EpochOpenReason::Initial,
        },
    ));
    for (index, key) in ["file:a", "file:b", "file:c"].iter().enumerate() {
        oversized_facts.push(context_delta_fact(
            index as u64 + 2,
            "file_drift",
            serde_json::json!({
                "key": key,
                "action": "update",
                "rendered_text": "X".repeat(5_000)
            }),
        ));
    }
    let oversized = build_context_delta_snapshot(&oversized_facts, &epoch_old);
    assert!(!oversized.is_empty());
    assert!(
        serde_json::to_vec(&oversized).unwrap().len() <= CONTEXT_DELTA_SNAPSHOT_MAX_BYTES,
        "oversized snapshot must be capped"
    );
    let mut sorted_keys: Vec<String> = oversized
        .iter()
        .filter_map(|entry| {
            entry
                .get("key")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned)
        })
        .collect();
    let original_keys = sorted_keys.clone();
    sorted_keys.sort();
    assert_eq!(original_keys, sorted_keys);
}

#[test]
fn u10_anthropic_passes_thinking_and_output_config() {
    let req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "claude-opus".into(),
            manifest: EpochManifest {
                harness_config_hash: "a".repeat(64),
                tool_manifest_hash: "b".repeat(64),
            },
        },
        system_blocks: vec!["sys".into()],
        messages: vec![ProviderMessage::User {
            content: "hello".into(),
        }],
        tools: vec![],
        max_output_tokens: None,
        temperature: None,
        provider_options: BTreeMap::from([(
            "anthropic".into(),
            serde_json::json!({
                "thinking": {"type": "enabled", "budget_tokens": 2048},
                "output_config": {"effort": "high"}
            }),
        )]),
    };
    let wire = build_anthropic_wire_request(&req);
    let json = wire.to_json_value().expect("anthropic json");
    assert_eq!(json["thinking"]["type"], "enabled");
    assert_eq!(json["thinking"]["budget_tokens"], 2048);
    assert_eq!(json["output_config"]["effort"], "high");
}

fn user_fact(seq: u64, text: &str) -> FactEnvelope {
    make_fact_env(
        seq,
        Fact::UserInputAccepted {
            content: PayloadOrCas::try_inline(text).unwrap(),
            attachments: vec![],
            source: "test".into(),
        },
    )
}

fn tool_completed_fact(seq: u64, tool_call_id: &str, is_error: bool) -> FactEnvelope {
    make_fact_env(
        seq,
        Fact::ToolCallCompleted {
            tool_call_id: ToolCallId::from(tool_call_id),
            wire_name: "read".into(),
            is_error,
            output: PayloadOrCas::try_inline("output").unwrap(),
            exit_code: Some(if is_error { 1 } else { 0 }),
            duration_ms: 1,
            recovered: false,
        },
    )
}

fn hook_fact(seq: u64, succeeded: bool) -> FactEnvelope {
    make_fact_env(
        seq,
        Fact::ExtensionFact {
            namespace: "hook".into(),
            ext_type: "on_turn_settling".into(),
            critical: false,
            cas_refs: vec![],
            data: serde_json::json!({"hook_id": "check", "succeeded": succeeded}),
        },
    )
}

fn governance_request(model_id: &str, governance: GovernanceConfig) -> LlmRequest {
    LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: model_id.into(),
            manifest: EpochManifest {
                harness_config_hash: "a".repeat(64),
                tool_manifest_hash: "b".repeat(64),
            },
        },
        system_blocks: vec!["You are a coding agent.".into()],
        messages: vec![ProviderMessage::User {
            content: "solve the task".into(),
        }],
        tools: vec![make_tool_desc(
            "test",
            "read",
            "1.0.0",
            "read a file",
            serde_json::json!({"type": "object"}),
        )],
        max_output_tokens: Some(2048),
        temperature: None,
        provider_options: BTreeMap::from([
            (
                "xylitol".into(),
                serde_json::json!({
                    "governance": serde_json::to_value(&governance).unwrap()
                }),
            ),
            (
                "openai".into(),
                serde_json::json!({"reasoning": {"effort": "low"}}),
            ),
            (
                "anthropic".into(),
                serde_json::json!({
                    "thinking": {"type": "enabled", "budget_tokens": 1024},
                    "output_config": {"effort": "low"}
                }),
            ),
        ]),
    }
}

#[test]
fn u10_effort_escalator_escalates_on_tail_errors_and_hook_failure() {
    let cfg = EffortEscalatorConfig::default();
    let mut options = BTreeMap::new();
    let normal = vec![
        user_fact(1, "work"),
        hook_fact(2, true),
        tool_completed_fact(3, "tc_ok_or_single_fail", true),
    ];
    assert!(!apply_effort_escalation(&cfg, &normal, &mut options));
    assert_eq!(options["openai"]["reasoning"]["effort"], "low");
    assert_eq!(options["anthropic"]["output_config"]["effort"], "low");

    let mut options = BTreeMap::new();
    let consecutive_errors = vec![
        user_fact(1, "work"),
        tool_completed_fact(2, "tc_err_1", true),
        tool_completed_fact(3, "tc_err_2", true),
    ];
    assert!(apply_effort_escalation(
        &cfg,
        &consecutive_errors,
        &mut options
    ));
    assert_eq!(options["openai"]["reasoning"]["effort"], "high");
    assert_eq!(options["anthropic"]["output_config"]["effort"], "high");

    let openai_json = serde_json::to_value(&build_create_response(&governance_request(
        "gpt-5.4",
        GovernanceConfig::default(),
    )))
    .unwrap();
    assert_eq!(openai_json["reasoning"]["effort"], "low");
    let mut escalated_options = options.clone();
    let openai_req = LlmRequest {
        provider_options: std::mem::take(&mut escalated_options),
        ..governance_request("gpt-5.4", GovernanceConfig::default())
    };
    let openai_json = serde_json::to_value(&build_create_response(&openai_req)).unwrap();
    assert_eq!(openai_json["reasoning"]["effort"], "high");

    let anthropic_req = LlmRequest {
        provider_options: options,
        ..governance_request("claude-opus", GovernanceConfig::default())
    };
    let anthropic_json = build_anthropic_wire_request(&anthropic_req)
        .to_json_value()
        .unwrap();
    assert_eq!(anthropic_json["output_config"]["effort"], "high");

    let mut options = BTreeMap::new();
    let hook_failed = vec![user_fact(1, "work"), hook_fact(2, false)];
    assert!(apply_effort_escalation(&cfg, &hook_failed, &mut options));
    assert_eq!(options["openai"]["reasoning"]["effort"], "high");
    assert_eq!(options["anthropic"]["output_config"]["effort"], "high");

    let mut options = BTreeMap::new();
    let previous_turn_errors = vec![
        tool_completed_fact(1, "old_1", true),
        tool_completed_fact(2, "old_2", true),
        user_fact(3, "new turn"),
        tool_completed_fact(4, "new_ok", false),
    ];
    assert!(!apply_effort_escalation(
        &cfg,
        &previous_turn_errors,
        &mut options
    ));
    assert_eq!(options["openai"]["reasoning"]["effort"], "low");
}

#[derive(Clone)]
enum EmittedDelta {
    Reasoning(String),
    Text(String),
}

enum FirstBehavior {
    WaitForCancel {
        deltas: Vec<EmittedDelta>,
    },
    ReturnOk {
        deltas: Vec<EmittedDelta>,
        assistant_text: String,
    },
}

enum ConvergeBehavior {
    Ok { text: String, usage: TokenUsage },
    Fail,
}

struct LoopProviderState {
    first: FirstBehavior,
    converge: ConvergeBehavior,
    calls: AtomicUsize,
    converge_calls: AtomicUsize,
    converge_req: Mutex<Option<LlmRequest>>,
    started: Notify,
}

struct LoopProvider {
    state: Arc<LoopProviderState>,
}

fn emitted_delta(delta: EmittedDelta) -> EphemeralDelta {
    match delta {
        EmittedDelta::Reasoning(text) => EphemeralDelta::ReasoningDelta {
            thread_id: ThreadId::from(""),
            correlation_id: CorrelationId::from(""),
            step_index: 0,
            delta: text,
        },
        EmittedDelta::Text(text) => EphemeralDelta::AssistantTextDelta {
            thread_id: ThreadId::from(""),
            correlation_id: CorrelationId::from(""),
            step_index: 0,
            delta: text,
        },
    }
}

#[async_trait]
impl ModelProvider for LoopProvider {
    fn provider_id(&self) -> &str {
        "loop_provider"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        if self.state.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            match &self.state.first {
                FirstBehavior::WaitForCancel { deltas } => {
                    for delta in deltas {
                        let _ = delta_tx.try_send(emitted_delta(delta.clone()));
                    }
                    self.state.started.notify_one();
                    cancel.cancelled().await;
                    return Err(ProviderError::Cancelled);
                }
                FirstBehavior::ReturnOk {
                    deltas,
                    assistant_text,
                } => {
                    for delta in deltas {
                        let _ = delta_tx.try_send(emitted_delta(delta.clone()));
                    }
                    self.state.started.notify_one();
                    return Ok(LlmResponse {
                        model_id: req.fingerprint.model_id,
                        assistant_text: assistant_text.clone(),
                        reasoning: None,
                        tool_calls: vec![],
                        usage: TokenUsage {
                            input_tokens: 100,
                            output_tokens: 50,
                            ..Default::default()
                        },
                        finish_reason: FinishReason::Stop,
                    });
                }
            }
        }
        self.state.converge_calls.fetch_add(1, Ordering::SeqCst);
        self.state.converge_req.lock().unwrap().replace(req.clone());
        match &self.state.converge {
            ConvergeBehavior::Ok { text, usage } => {
                let _ = delta_tx.try_send(emitted_delta(EmittedDelta::Text(text.clone())));
                Ok(LlmResponse {
                    model_id: req.fingerprint.model_id,
                    assistant_text: text.clone(),
                    reasoning: None,
                    tool_calls: vec![],
                    usage: usage.clone(),
                    finish_reason: FinishReason::Stop,
                })
            }
            ConvergeBehavior::Fail => Err(ProviderError::Fatal("convergence failed".into())),
        }
    }
}

fn make_loop_provider(
    first: FirstBehavior,
    converge: ConvergeBehavior,
) -> (Arc<LoopProvider>, Arc<LoopProviderState>) {
    let state = Arc::new(LoopProviderState {
        first,
        converge,
        calls: AtomicUsize::new(0),
        converge_calls: AtomicUsize::new(0),
        converge_req: Mutex::new(None),
        started: Notify::new(),
    });
    (
        Arc::new(LoopProvider {
            state: Arc::clone(&state),
        }),
        state,
    )
}

fn breaker_config() -> ReasoningBreakerConfig {
    ReasoningBreakerConfig::default()
}

fn governance_with_breaker(config: ReasoningBreakerConfig) -> GovernanceConfig {
    GovernanceConfig {
        reasoning_breaker: Some(config),
        ..Default::default()
    }
}

#[tokio::test]
async fn u11_reasoning_breaker_triggers_on_reflection_loop_and_conserves_budget() {
    let req = governance_request("claude-opus", governance_with_breaker(breaker_config()));
    let reasoning_chunk = "wait, actually, hold on, let me double-check, let me re-check, 等等, ";
    let (provider, state) = make_loop_provider(
        FirstBehavior::WaitForCancel {
            deltas: vec![EmittedDelta::Reasoning(reasoning_chunk.into())],
        },
        ConvergeBehavior::Ok {
            text: "converged answer".into(),
            usage: TokenUsage {
                input_tokens: 30,
                output_tokens: 10,
                cache_read_tokens: 5,
                cache_write_tokens: 2,
                cost_micros: 777,
            },
        },
    );
    let breaker = Arc::new(ReasoningBreakerProvider::new(
        provider,
        Arc::new(ModelCatalog::builtin()),
    ));
    let (tx, _rx) = mpsc::channel(128);
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        breaker.complete(req.clone(), tx, CancellationToken::new()),
    )
    .await
    .expect("reasoning breaker timed out")
    .expect("reasoning breaker must converge successfully");

    assert_eq!(response.assistant_text, "converged answer");
    assert_eq!(response.tool_calls.len(), 0);
    assert_eq!(state.calls.load(Ordering::SeqCst), 2);
    assert_eq!(state.converge_calls.load(Ordering::SeqCst), 1);
    let converge_req = state
        .converge_req
        .lock()
        .unwrap()
        .clone()
        .expect("converge request captured");
    assert_eq!(converge_req.max_output_tokens, Some(1024));
    assert_eq!(
        converge_req.provider_options["openai"]["reasoning"]["effort"],
        "none"
    );
    assert!(
        converge_req.provider_options["anthropic"]
            .get("thinking")
            .is_none()
    );
    assert_eq!(
        converge_req.provider_options["anthropic"]["output_config"]["effort"],
        "none"
    );
    assert!(matches!(
        converge_req.messages.last(),
        Some(ProviderMessage::ReadOnlyHistoricalFact { label, .. })
            if label == CONVERGENCE_INSTRUCTION_LABEL
    ));

    let initial_input = estimate_request_tokens(&req);
    let initial_output = (reasoning_chunk.chars().count() as u64).div_ceil(3);
    let mut expected_initial = TokenUsage {
        input_tokens: initial_input,
        output_tokens: initial_output,
        ..Default::default()
    };
    expected_initial.cost_micros =
        ModelCatalog::builtin().estimate_cost_micros("claude-opus", &expected_initial);
    assert_eq!(response.usage.input_tokens, initial_input + 30);
    assert_eq!(response.usage.output_tokens, initial_output + 10);
    assert_eq!(response.usage.cache_read_tokens, 5);
    assert_eq!(response.usage.cache_write_tokens, 2);
    assert_eq!(
        response.usage.cost_micros,
        expected_initial.cost_micros + 777
    );
    assert!(response.usage.input_tokens > 30);
    assert!(response.usage.output_tokens > 10);
    assert!(response.usage.cost_micros > 777);
}

#[tokio::test]
async fn u11_reasoning_breaker_triggers_on_long_and_repeating_reasoning() {
    let long_reasoning = "x".repeat(4096);
    let req = governance_request("claude-opus", governance_with_breaker(breaker_config()));
    let (provider, state) = make_loop_provider(
        FirstBehavior::WaitForCancel {
            deltas: vec![EmittedDelta::Reasoning(long_reasoning)],
        },
        ConvergeBehavior::Ok {
            text: "short answer".into(),
            usage: TokenUsage::default(),
        },
    );
    let breaker = Arc::new(ReasoningBreakerProvider::new(
        provider,
        Arc::new(ModelCatalog::builtin()),
    ));
    let (tx, _rx) = mpsc::channel(128);
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        breaker.complete(req, tx, CancellationToken::new()),
    )
    .await
    .expect("long reasoning timed out")
    .expect("long reasoning must converge");
    assert_eq!(response.assistant_text, "short answer");
    assert_eq!(state.converge_calls.load(Ordering::SeqCst), 1);

    let repeated = "a".repeat(120).repeat(3);
    let req = governance_request("claude-opus", governance_with_breaker(breaker_config()));
    let (provider, state) = make_loop_provider(
        FirstBehavior::WaitForCancel {
            deltas: vec![EmittedDelta::Reasoning(repeated)],
        },
        ConvergeBehavior::Ok {
            text: "repeat answer".into(),
            usage: TokenUsage::default(),
        },
    );
    let breaker = Arc::new(ReasoningBreakerProvider::new(
        provider,
        Arc::new(ModelCatalog::builtin()),
    ));
    let (tx, _rx) = mpsc::channel(128);
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        breaker.complete(req, tx, CancellationToken::new()),
    )
    .await
    .expect("repeating reasoning timed out")
    .expect("repeating reasoning must converge");
    assert_eq!(response.assistant_text, "repeat answer");
    assert_eq!(state.converge_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn u11_assistant_output_prevents_false_break() {
    let req = governance_request("claude-opus", governance_with_breaker(breaker_config()));
    let (provider, state) = make_loop_provider(
        FirstBehavior::ReturnOk {
            deltas: vec![
                EmittedDelta::Text("final answer".into()),
                EmittedDelta::Reasoning("x".repeat(5000)),
            ],
            assistant_text: "final answer".into(),
        },
        ConvergeBehavior::Fail,
    );
    let breaker = Arc::new(ReasoningBreakerProvider::new(
        provider,
        Arc::new(ModelCatalog::builtin()),
    ));
    let (tx, mut rx) = mpsc::channel(128);
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        breaker.complete(req, tx, CancellationToken::new()),
    )
    .await
    .expect("assistant output test timed out")
    .expect("assistant output must not be killed");
    assert_eq!(response.assistant_text, "final answer");
    assert_eq!(state.calls.load(Ordering::SeqCst), 1);
    assert_eq!(state.converge_calls.load(Ordering::SeqCst), 0);
    let mut saw_text = false;
    while let Ok(delta) = rx.try_recv() {
        if let EphemeralDelta::AssistantTextDelta { delta, .. } = delta
            && delta == "final answer"
        {
            saw_text = true;
        }
    }
    assert!(saw_text, "assistant text delta must be forwarded");
}

#[tokio::test]
async fn u11_external_cancel_is_not_swallowed() {
    let req = governance_request("claude-opus", governance_with_breaker(breaker_config()));
    let (provider, state) = make_loop_provider(
        FirstBehavior::WaitForCancel {
            deltas: vec![EmittedDelta::Reasoning("still thinking".into())],
        },
        ConvergeBehavior::Ok {
            text: "should not happen".into(),
            usage: TokenUsage::default(),
        },
    );
    let breaker = Arc::new(ReasoningBreakerProvider::new(
        provider,
        Arc::new(ModelCatalog::builtin()),
    ));
    let cancel = CancellationToken::new();
    let (tx, _rx) = mpsc::channel(128);
    let task = {
        let breaker = Arc::clone(&breaker);
        let cancel = cancel.clone();
        tokio::spawn(async move { breaker.complete(req, tx, cancel).await })
    };
    state.started.notified().await;
    cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("external cancel timed out")
        .expect("task join");
    assert!(matches!(result, Err(ProviderError::Cancelled)));
    assert_eq!(state.converge_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn u11_convergence_failure_falls_back_without_turning_turn_cancelled() {
    let reasoning_chunk = "wait, actually, hold on, wait, actually, hold on";
    let req = governance_request("claude-opus", governance_with_breaker(breaker_config()));
    let (provider, state) = make_loop_provider(
        FirstBehavior::WaitForCancel {
            deltas: vec![EmittedDelta::Reasoning(reasoning_chunk.into())],
        },
        ConvergeBehavior::Fail,
    );
    let breaker = Arc::new(ReasoningBreakerProvider::new(
        provider,
        Arc::new(ModelCatalog::builtin()),
    ));
    let (tx, _rx) = mpsc::channel(128);
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        breaker.complete(req.clone(), tx, CancellationToken::new()),
    )
    .await
    .expect("fallback timed out")
    .expect("convergence failure must degrade to Ok response");
    assert!(!response.assistant_text.is_empty());
    assert_eq!(response.finish_reason, FinishReason::Stop);
    assert!(response.tool_calls.is_empty());
    assert_eq!(state.converge_calls.load(Ordering::SeqCst), 1);
    assert_eq!(response.usage.input_tokens, estimate_request_tokens(&req));
    assert_eq!(
        response.usage.output_tokens,
        (reasoning_chunk.chars().count() as u64).div_ceil(3)
    );
}
