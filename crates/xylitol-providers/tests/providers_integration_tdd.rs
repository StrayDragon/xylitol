use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::*;
use xylitol_providers::*;
use xylitol_sdk::*;
use xylitol_storage::{DefaultSnapshotDriver, SqliteStorage};

const INTEGRATION_YAML: &str = r#"
schema_version: 1
default_provider: local_gateway
default_model: qwen3-coder-local

providers:
  local_gateway:
    dialect: openai_responses
    base_url: "http://127.0.0.1:8787/v1"
    api_key: "dummy"
  anthropic_direct:
    dialect: anthropic_messages
    base_url: "https://api.anthropic.com"
    api_key: "dummy"

_default_budget: &default_budget
  max_steps_per_turn: 16
  max_wall_time_ms: 600000
  max_consecutive_failures: 4
  max_provider_retries: 2

profiles:
  neutral:
    context_mode: neutral
    budget: *default_budget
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
      clear_ratio: 0.60
      compact_ratio: 0.80

models:
  qwen3-coder-local:
    provider: local_gateway
    profile: guided
    context_window: 32768
  claude-opus:
    provider: anthropic_direct
    profile: frontier
    context_window: 200000
  my-private-reasoning:
    like: claude-opus
    provider: local_gateway
    context_window: 131072

extensions:
  code_graph_plugin:
    enabled: true
    max_hops: 4
"#;

struct EchoTool {
    desc: ToolDescriptor,
    response_text: String,
}

impl EchoTool {
    fn new(
        plugin_id: &str,
        wire_name: &str,
        version: &str,
        description: &str,
        schema: serde_json::Value,
        response_text: &str,
    ) -> Arc<Self> {
        Arc::new(Self {
            desc: ToolDescriptor {
                plugin_id: plugin_id.into(),
                wire_name: wire_name.into(),
                version: version.into(),
                schema_digest: compute_tool_schema_digest(description, &schema),
                description: description.into(),
                json_schema: schema,
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
            },
            response_text: response_text.into(),
        })
    }
}

#[async_trait]
impl Tool for EchoTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.desc
    }

    async fn execute(
        &self,
        _ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::try_inline(self.response_text.clone())
                .map_err(|e| ToolError::Execution(e.to_string()))?,
            exit_code: Some(0),
        })
    }
}

type ScriptedResponseFn =
    Box<dyn Fn(&LlmRequest, &mpsc::Sender<EphemeralDelta>) -> LlmResponse + Send + Sync>;

struct RecordingProvider {
    id: String,
    seen_requests: Arc<Mutex<Vec<LlmRequest>>>,
    script: Mutex<Vec<ScriptedResponseFn>>,
}

impl RecordingProvider {
    fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            seen_requests: Arc::new(Mutex::new(Vec::new())),
            script: Mutex::new(Vec::new()),
        }
    }

    fn push_reply<F>(&self, f: F)
    where
        F: Fn(&LlmRequest, &mpsc::Sender<EphemeralDelta>) -> LlmResponse + Send + Sync + 'static,
    {
        self.script.lock().unwrap().push(Box::new(f));
    }

    fn seen(&self) -> Vec<LlmRequest> {
        self.seen_requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelProvider for RecordingProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    async fn complete(
        &self,
        req: LlmRequest,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        self.seen_requests.lock().unwrap().push(req.clone());
        let handler = {
            let mut q = self.script.lock().unwrap();
            if q.is_empty() {
                None
            } else {
                Some(q.remove(0))
            }
        };
        if let Some(f) = handler {
            return Ok(f(&req, &delta_tx));
        }
        Ok(LlmResponse {
            model_id: req.fingerprint.model_id,
            assistant_text: "default ok".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage {
                input_tokens: 100,
                output_tokens: 20,
                ..Default::default()
            },
            finish_reason: FinishReason::Stop,
        })
    }
}

async fn boot_engine(
    data_dir: &TempDir,
    provider: Arc<dyn ModelProvider>,
    initial_config: HarnessConfigSnapshot,
) -> (Arc<CoreEngine>, Arc<SqliteStorage>, Arc<ModelCatalog>) {
    let storage = Arc::new(SqliteStorage::open(data_dir.path()).expect("open storage"));
    let snapshots = Arc::new(DefaultSnapshotDriver::new(
        Arc::clone(&storage) as Arc<dyn CasStore>,
        storage.paths().tmp_dir.clone(),
    ));
    let catalog = Arc::new(ModelCatalog::builtin());
    let projector = Arc::new(EpochProjector::new(
        Arc::clone(&storage) as Arc<dyn CasStore>,
        Arc::clone(&catalog),
    ));

    let engine = CoreEngine::new(CoreDependencies {
        store: Arc::clone(&storage) as Arc<dyn FactStore>,
        cas: Arc::clone(&storage) as Arc<dyn CasStore>,
        snapshots,
        exec_driver: None,
        decision_gate: None,
        provider,
        projector: Some(projector),
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(1_700_000_000_000))),
        default_config: initial_config,
        fact_bus_capacity: 256,
        delta_bus_capacity: 256,
        retry_base_backoff: Duration::ZERO,
    });
    (engine, storage, catalog)
}

#[tokio::test]
async fn scenario_1_model_switch_preserves_native_tools_and_restores_on_switch_back() {
    let data_dir = TempDir::new().expect("data dir");
    let proj_dir = TempDir::new().expect("proj dir");
    let cfg_file = ProvidersConfigFile::from_yaml_str(INTEGRATION_YAML).expect("yaml");
    let catalog = ModelCatalog::builtin();

    let local_cfg = cfg_file
        .resolve_model("qwen3-coder-local", &catalog)
        .expect("local");
    let opus_cfg = cfg_file
        .resolve_model("claude-opus", &catalog)
        .expect("opus");

    let local_provider = Arc::new(RecordingProvider::new("local_gateway"));
    let anthropic_provider = Arc::new(RecordingProvider::new("anthropic_direct"));

    // ~keep 场景 1 第 1 轮：本地模型调用 read 与 edit 工具后正常收束。
    local_provider.push_reply(|req, tx| {
        let _ = tx.try_send(EphemeralDelta::AssistantTextDelta {
            thread_id: ThreadId::from(""),
            correlation_id: CorrelationId::from(""),
            step_index: 999,
            delta: "checking files".into(),
        });
        LlmResponse {
            model_id: req.fingerprint.model_id.clone(),
            assistant_text: "checking files".into(),
            reasoning: None,
            tool_calls: vec![
                ProviderToolCall {
                    tool_call_id: ToolCallId::from("tc_read_1"),
                    wire_name: "read".into(),
                    arguments_json: r#"{"path":"main.rs"}"#.into(),
                },
                ProviderToolCall {
                    tool_call_id: ToolCallId::from("tc_edit_1"),
                    wire_name: "edit".into(),
                    arguments_json: r#"{"path":"main.rs"}"#.into(),
                },
            ],
            usage: TokenUsage {
                input_tokens: 150,
                output_tokens: 40,
                ..Default::default()
            },
            finish_reason: FinishReason::ToolUse,
        }
    });
    local_provider.push_reply(|req, _| LlmResponse {
        model_id: req.fingerprint.model_id.clone(),
        assistant_text: "local edits complete".into(),
        reasoning: None,
        tool_calls: vec![],
        usage: TokenUsage {
            input_tokens: 260,
            output_tokens: 30,
            ..Default::default()
        },
        finish_reason: FinishReason::Stop,
    });

    // ~keep 切至 Frontier 后第 2 轮仅收到一次正常推理请求，零摘要 LLM 调用。
    anthropic_provider.push_reply(|req, _| LlmResponse {
        model_id: req.fingerprint.model_id.clone(),
        assistant_text: "frontier review complete".into(),
        reasoning: None,
        tool_calls: vec![],
        usage: TokenUsage {
            input_tokens: 320,
            output_tokens: 45,
            ..Default::default()
        },
        finish_reason: FinishReason::Stop,
    });

    let router = Arc::new(ProviderRouter::new(
        BTreeMap::from([
            (
                "local_gateway".into(),
                Arc::clone(&local_provider) as Arc<dyn ModelProvider>,
            ),
            (
                "anthropic_direct".into(),
                Arc::clone(&anthropic_provider) as Arc<dyn ModelProvider>,
            ),
        ]),
        BTreeMap::from([
            ("qwen3-coder-local".into(), "local_gateway".into()),
            ("claude-opus".into(), "anthropic_direct".into()),
        ]),
        "local_gateway",
    ));

    let (engine, storage, _) = boot_engine(&data_dir, router, local_cfg.snapshot.clone()).await;
    engine.register_tool(EchoTool::new(
        "fs",
        "read",
        "1.0.0",
        "Read file",
        serde_json::json!({"type": "object"}),
        "fn main() {}",
    ));
    engine.register_tool(EchoTool::new(
        "fs",
        "edit",
        "1.0.0",
        "Edit file",
        serde_json::json!({"type": "object"}),
        "edited ok",
    ));

    let thread = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_s1")),
            session_id: None,
            project_root: proj_dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: Some("migrate api".into()),
        })
        .await
        .expect("create thread");

    let mut delta_rx = engine.event_bus().subscribe_deltas();

    let submit1 = engine
        .submit_input(SubmitInputRequest {
            thread_id: thread.thread_id.clone(),
            content: "read and edit main.rs".into(),
            attachments: vec![],
            source: "cli".into(),
            idempotency_key: None,
        })
        .await
        .expect("turn 1");
    let corr1 = match submit1 {
        SubmitInputOutcome::TurnStarted { correlation_id } => correlation_id,
        other => panic!("unexpected outcome: {other:?}"),
    };
    engine.wait_turn_idle(&thread.thread_id).await;

    // ~keep 验证 CoreEngine 转发协程已为 Provider 发射的 EphemeralDelta 盖上权威 thread_id/correlation_id/step_index。
    let mut stamped_text_delta = false;
    while let Ok(delta) = delta_rx.try_recv() {
        if let EphemeralDelta::AssistantTextDelta {
            thread_id,
            correlation_id,
            step_index,
            delta,
        } = delta
            && delta == "checking files"
        {
            assert_eq!(thread_id, thread.thread_id);
            assert_eq!(correlation_id, corr1);
            assert_eq!(step_index, 0);
            stamped_text_delta = true;
        }
    }
    assert!(stamped_text_delta);

    let ep1 = storage
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("get ep1")
        .expect("ep1 exists");
    assert_eq!(ep1.epoch_index, 1);
    assert_eq!(ep1.start_seq, 1);
    let fact_count_after_turn1 = storage
        .read_thread_facts(&thread.thread_id, 0, 200)
        .await
        .expect("facts")
        .len();

    // ~keep 切换至 Frontier 模型，并替换工具面为 {bash, mcp_gateway}（移除 read/edit）。
    engine.set_default_config(opus_cfg.snapshot.clone());
    engine.replace_tools(vec![
        EchoTool::new(
            "shell",
            "bash",
            "1.0.0",
            "Run shell",
            serde_json::json!({"type": "object"}),
            "ok",
        ),
        EchoTool::new(
            "mcp",
            "mcp_gateway",
            "1.0.0",
            "MCP gateway",
            serde_json::json!({"type": "object"}),
            "ok",
        ),
    ]);

    engine
        .submit_input(SubmitInputRequest {
            thread_id: thread.thread_id.clone(),
            content: "review previous edits".into(),
            attachments: vec![],
            source: "cli".into(),
            idempotency_key: None,
        })
        .await
        .expect("turn 2");
    engine.wait_turn_idle(&thread.thread_id).await;

    let ep2 = storage
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("get ep2")
        .expect("ep2 exists");
    assert_eq!(ep2.epoch_index, 2);
    assert_eq!(ep2.model_id, "claude-opus");
    assert_eq!(ep2.start_seq, ep1.start_seq);

    let opus_reqs = anthropic_provider.seen();
    assert_eq!(opus_reqs.len(), 1, "zero summary LLM call on switch");
    let opus_req = &opus_reqs[0];
    assert!(opus_req.messages.iter().any(|m| matches!(
        m,
        ProviderMessage::Assistant { tool_calls, .. }
            if tool_calls.iter().any(|call| call.wire_name == "read")
    )));
    assert!(opus_req.messages.iter().any(|m| matches!(
        m,
        ProviderMessage::ToolResult { wire_name, .. } if wire_name == "read"
    )));
    assert!(opus_req.messages.iter().all(|m| match m {
        ProviderMessage::Assistant { content, .. } => {
            !content.contains("[historical_tool_call")
        }
        ProviderMessage::ReadOnlyHistoricalFact { label, .. } => {
            !label.starts_with("historical_tool")
        }
        _ => true,
    }));
    // ~keep 确认可合法构造 Anthropic 线协议请求，零未知工具名且连续 user 已合并。
    let wire = build_anthropic_wire_request(opus_req)
        .to_json_value()
        .expect("valid anthropic wire");
    assert!(wire["messages"].as_array().is_some_and(|a| !a.is_empty()));
    assert!(!wire.to_string().contains("[historical_tool_call"));

    // ~keep 双向切回本地小模型与原工具集：facts 不可变且自动恢复原生 read/edit 工具交互视图。
    engine.set_default_config(local_cfg.snapshot.clone());
    engine.replace_tools(vec![
        EchoTool::new(
            "fs",
            "read",
            "1.0.0",
            "Read file",
            serde_json::json!({"type": "object"}),
            "fn main() {}",
        ),
        EchoTool::new(
            "fs",
            "edit",
            "1.0.0",
            "Edit file",
            serde_json::json!({"type": "object"}),
            "edited ok",
        ),
    ]);
    engine
        .submit_input(SubmitInputRequest {
            thread_id: thread.thread_id.clone(),
            content: "continue locally".into(),
            attachments: vec![],
            source: "cli".into(),
            idempotency_key: None,
        })
        .await
        .expect("turn 3");
    engine.wait_turn_idle(&thread.thread_id).await;

    let ep3 = storage
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("get ep3")
        .expect("ep3 exists");
    assert_eq!(ep3.epoch_index, 3);
    assert_eq!(ep3.start_seq, ep1.start_seq);

    let local_reqs = local_provider.seen();
    let switched_back_req = local_reqs.last().expect("turn 3 request");
    assert!(switched_back_req.messages.iter().any(|m| matches!(
        m,
        ProviderMessage::ToolResult { wire_name, .. } if wire_name == "read"
    )));

    let all_facts = storage
        .read_thread_facts(&thread.thread_id, 0, 500)
        .await
        .expect("all facts");
    assert!(all_facts.len() > fact_count_after_turn1);
}

#[tokio::test]
async fn scenario_2_tool_upgrade_opens_new_epoch_and_preserves_old_manifest_through_gc() {
    let data_dir = TempDir::new().expect("data dir");
    let proj_dir = TempDir::new().expect("proj dir");
    let cfg = ProvidersConfigFile::from_yaml_str(INTEGRATION_YAML)
        .expect("yaml")
        .resolve_model("claude-opus", &ModelCatalog::builtin())
        .expect("opus");

    let provider = Arc::new(RecordingProvider::new("anthropic_direct"));
    let (engine, storage, _) = boot_engine(
        &data_dir,
        Arc::clone(&provider) as Arc<dyn ModelProvider>,
        cfg.snapshot.clone(),
    )
    .await;

    engine.register_tool(EchoTool::new(
        "fs",
        "read",
        "1.0.0",
        "Read file",
        serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        "content v1",
    ));

    let thread = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_s2")),
            session_id: None,
            project_root: proj_dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .expect("create");

    let ep1 = storage
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("ep1")
        .expect("exists");

    // ~keep 模拟工具插件升级（wire_name 仍为干净的 "read"，version/description/schema 演进）。
    engine.register_tool(EchoTool::new(
        "fs",
        "read",
        "1.1.0",
        "Read file with offset",
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "offset": {"type": "integer"}
            }
        }),
        "content v2",
    ));

    engine
        .submit_input(SubmitInputRequest {
            thread_id: thread.thread_id.clone(),
            content: "resume after upgrade".into(),
            attachments: vec![],
            source: "cli".into(),
            idempotency_key: None,
        })
        .await
        .expect("submit");
    engine.wait_turn_idle(&thread.thread_id).await;

    let ep2 = storage
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("ep2")
        .expect("exists");
    assert_eq!(ep2.epoch_index, 2);
    assert_eq!(ep2.start_seq, ep1.start_seq);
    assert_eq!(
        ep2.manifest.harness_config_hash,
        ep1.manifest.harness_config_hash
    );
    assert_ne!(
        ep2.manifest.tool_manifest_hash,
        ep1.manifest.tool_manifest_hash
    );

    // ~keep 验证离线 Mark-and-Sweep GC 保留旧纪元的工具清单快照，确保历史 100% 可复现。
    let gc = storage.mark_and_sweep_gc(Duration::ZERO).await.expect("gc");
    assert!(gc.reachable_blobs >= 3);
    let old_manifest_bytes = storage
        .get_bytes(&ep1.manifest.tool_manifest_hash)
        .await
        .expect("read old manifest")
        .expect("old manifest retained in cas");
    let old_manifest: ToolManifestSnapshot =
        serde_json::from_slice(&old_manifest_bytes).expect("decode old manifest");
    assert_eq!(old_manifest.tools[0].version, "1.0.0");
    assert_eq!(old_manifest.tools[0].wire_name, "read");
}

#[tokio::test]
async fn scenario_3_and_4_unlisted_model_like_and_plugin_extensions_passthrough() {
    let data_dir = TempDir::new().expect("data dir");
    let proj_dir = TempDir::new().expect("proj dir");
    let cfg_file = ProvidersConfigFile::from_yaml_str(INTEGRATION_YAML).expect("yaml");
    let catalog = ModelCatalog::builtin();

    let zero_cfg = cfg_file
        .resolve_model("totally-unknown-private-model", &catalog)
        .expect("zero config neutral");
    let like_cfg = cfg_file
        .resolve_model("my-private-reasoning", &catalog)
        .expect("like claude-opus");

    let provider = Arc::new(RecordingProvider::new("local_gateway"));
    let (engine, storage, _) = boot_engine(
        &data_dir,
        Arc::clone(&provider) as Arc<dyn ModelProvider>,
        zero_cfg.snapshot.clone(),
    )
    .await;

    let thread = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_s34")),
            session_id: None,
            project_root: proj_dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .expect("create");

    engine
        .submit_input(SubmitInputRequest {
            thread_id: thread.thread_id.clone(),
            content: "hello unknown model".into(),
            attachments: vec![],
            source: "cli".into(),
            idempotency_key: None,
        })
        .await
        .expect("turn 1");
    engine.wait_turn_idle(&thread.thread_id).await;

    let ep1 = storage
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("ep1")
        .expect("exists");
    assert_eq!(ep1.model_id, "totally-unknown-private-model");

    // ~keep 场景 4：修改未来插件私有段 extensions.code_graph_plugin.max_hops，验证零内核改动即可透传并触发新纪元留痕。
    let mut updated_like = like_cfg.snapshot.clone();
    updated_like.extensions.insert(
        "code_graph_plugin".into(),
        serde_json::json!({"enabled": true, "max_hops": 8}),
    );
    engine.set_default_config(updated_like);

    engine
        .submit_input(SubmitInputRequest {
            thread_id: thread.thread_id.clone(),
            content: "run with like model and new plugin extension".into(),
            attachments: vec![],
            source: "cli".into(),
            idempotency_key: None,
        })
        .await
        .expect("turn 2");
    engine.wait_turn_idle(&thread.thread_id).await;

    let ep2 = storage
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("ep2")
        .expect("exists");
    assert_eq!(ep2.epoch_index, 2);
    assert_eq!(ep2.model_id, "my-private-reasoning");
    assert_ne!(
        ep2.manifest.harness_config_hash,
        ep1.manifest.harness_config_hash
    );

    let cfg_bytes = storage
        .get_bytes(&ep2.manifest.harness_config_hash)
        .await
        .expect("read cfg")
        .expect("cfg blob exists");
    let stored_cfg: HarnessConfigSnapshot = serde_json::from_slice(&cfg_bytes).expect("decode cfg");
    assert_eq!(
        stored_cfg.extensions["code_graph_plugin"]["max_hops"],
        serde_json::json!(8)
    );
}

#[tokio::test]
async fn window_guard_compacts_guided_epoch_when_window_exceeded_and_preserves_valid_rollup() {
    let data_dir = TempDir::new().expect("data dir");
    let proj_dir = TempDir::new().expect("proj dir");

    let tight_yaml = r#"
schema_version: 1
default_provider: local_gateway
providers:
  local_gateway:
    dialect: openai_responses
profiles:
  guided:
    context_mode: guided
    window_policy:
      clear_ratio: 0.40
      compact_ratio: 0.25
models:
  tiny-local:
    provider: local_gateway
    profile: guided
    context_window: 4096
extensions:
  xylitol.compaction:
    retain_user_turns: 0
"#;
    let cfg = ProvidersConfigFile::from_yaml_str(tight_yaml)
        .expect("yaml")
        .resolve_model("tiny-local", &ModelCatalog::builtin())
        .expect("resolve");

    let provider = Arc::new(RecordingProvider::new("local_gateway"));
    provider.push_reply(|req, _| LlmResponse {
        model_id: req.fingerprint.model_id.clone(),
        assistant_text: "Summary: user requested long task".into(),
        reasoning: None,
        tool_calls: vec![],
        usage: TokenUsage {
            input_tokens: 50,
            output_tokens: 15,
            ..Default::default()
        },
        finish_reason: FinishReason::Stop,
    });
    provider.push_reply(|req, _| LlmResponse {
        model_id: req.fingerprint.model_id.clone(),
        assistant_text: "final answer after compact".into(),
        reasoning: None,
        tool_calls: vec![],
        usage: TokenUsage {
            input_tokens: 60,
            output_tokens: 15,
            ..Default::default()
        },
        finish_reason: FinishReason::Stop,
    });

    let (engine, storage, catalog) = boot_engine(
        &data_dir,
        Arc::clone(&provider) as Arc<dyn ModelProvider>,
        cfg.snapshot.clone(),
    )
    .await;
    struct CoreGuardAdapter(DefaultWindowGuard);

    #[async_trait]
    impl ContextWindowGuard for CoreGuardAdapter {
        async fn maybe_compact(
            &self,
            thread: &ThreadProjection,
            epoch: &ContextEpochProjection,
            facts: &[FactEnvelope],
            config: &HarnessConfigSnapshot,
            req: &LlmRequest,
            cancel: CancellationToken,
        ) -> Result<Option<CompactionDecision>, CoreError> {
            let plan = self
                .0
                .evaluate_and_compact(thread, epoch, facts, config, req, cancel)
                .await?;
            Ok(plan.map(|p| CompactionDecision {
                strategy: p.strategy,
                handoff_text: p.handoff_text,
                next_rollup: p.next_rollup,
                tokens_before: p.tokens_before,
                tokens_after: p.tokens_after,
            }))
        }
    }

    engine.set_window_guard(Arc::new(CoreGuardAdapter(DefaultWindowGuard::new(
        Arc::clone(&provider) as Arc<dyn ModelProvider>,
        catalog,
    ))));

    let thread = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_compact")),
            session_id: None,
            project_root: proj_dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: Some("stay within tiny window".into()),
        })
        .await
        .expect("create");

    engine
        .commit_fact(AppendFactCommand {
            thread_id: thread.thread_id.clone(),
            expected_thread_seq: thread.head_thread_seq,
            fact_id: FactId::from("f_ctx_delta"),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from("corr_ctx_delta"),
            idempotency_key: None,
            created_at_ms: 1_700_000_000_000,
            payload: Fact::ExtensionFact {
                namespace: "context.delta".into(),
                ext_type: "file_drift".into(),
                critical: false,
                cas_refs: vec![],
                data: serde_json::json!({
                    "key": "file:src/demo.rs",
                    "action": "update",
                    "content_hash": "ctx-hash",
                    "rendered_text": "active baseline from integration test"
                }),
            },
        })
        .await
        .expect("commit context delta");

    let long_input = "very long prompt context ".repeat(120);
    engine
        .submit_input(SubmitInputRequest {
            thread_id: thread.thread_id.clone(),
            content: long_input,
            attachments: vec![],
            source: "cli".into(),
            idempotency_key: None,
        })
        .await
        .expect("submit");
    engine.wait_turn_idle(&thread.thread_id).await;

    let active = storage
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("active")
        .expect("exists");
    assert_eq!(active.epoch_index, 2);
    assert!(active.handoff_cas_hash.is_some());
    assert_eq!(active.rollup.goal, "stay within tiny window");
    let snapshot = active
        .rollup
        .extensions
        .get(CONTEXT_DELTA_SNAPSHOT_KEY)
        .expect("context.delta snapshot must be persisted during compaction");
    let snapshot_entries = snapshot.as_array().expect("snapshot array");
    assert!(snapshot_entries.iter().any(|entry| {
        entry.get("key").and_then(|v| v.as_str()) == Some("file:src/demo.rs")
            && entry.get("rendered_text").and_then(|v| v.as_str())
                == Some("active baseline from integration test")
    }));

    let reqs = provider.seen();
    assert_eq!(reqs.len(), 2, "1 summary call + 1 compacted main call");
    let main_sys = reqs[1].system_blocks.join("\n");
    assert!(main_sys.contains("Summary: user requested long task"));
    assert!(main_sys.contains("stay within tiny window"));
    assert!(main_sys.contains("Restored Environment Context"));
    assert!(
        main_sys
            .contains("[context.delta:file:src/demo.rs]\nactive baseline from integration test")
    );
}
