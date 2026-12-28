//! 跨 crate 集成测试（I1、I2）：多线程 Profile 隔离、Turn 边界插件挂载、Prompt Cache 前缀与压缩回水。

use async_trait::async_trait;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_core::{CompactionDecision, ContextWindowGuard, CreateThreadRequest, ManualClock};
use xylitol_host::*;
use xylitol_providers::{
    COMPACTION_USER_INSTRUCTION, CONTEXT_DELTA_SNAPSHOT_KEY, DefaultWindowGuard, ModelCatalog,
    configured_profile_tools,
};
use xylitol_sdk::*;

struct StaticTool {
    descriptor: ToolDescriptor,
    output: String,
}

#[async_trait]
impl Tool for StaticTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        _ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::try_inline(self.output.clone()).unwrap(),
            exit_code: Some(0),
        })
    }
}

fn static_tool_descriptor(plugin_id: &str, version: &str, wire_name: &str) -> ToolDescriptor {
    ToolDescriptor {
        plugin_id: plugin_id.into(),
        wire_name: wire_name.into(),
        version: version.into(),
        schema_digest: "digest".into(),
        description: format!("static test tool {wire_name}"),
        json_schema: serde_json::json!({"type": "object"}),
        side_effect: SideEffectClass::ReadOnly,
        idempotent_hint: true,
    }
}

fn register_plugin_tool(
    runtime: &HostRuntime,
    plugin_id: &str,
    version: &str,
    wire_name: &str,
    control_plane: ControlPlane,
    default_enabled: bool,
    output: &str,
) {
    let tool = Arc::new(StaticTool {
        descriptor: static_tool_descriptor(plugin_id, version, wire_name),
        output: output.into(),
    });
    runtime
        .register_tool(
            PluginMountDescriptor {
                plugin_id: plugin_id.into(),
                version: version.into(),
                kind: PluginCapabilityKind::Tool,
                control_plane,
                default_enabled,
                description: format!("static test tool {wire_name}"),
            },
            tool,
        )
        .unwrap();
}

fn make_tool_ctx(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    project_root: &Path,
) -> ToolExecContext {
    let (delta_tx, _rx) = mpsc::channel(8);
    ToolExecContext {
        thread_id: thread_id.clone(),
        correlation_id: CorrelationId::from("corr_integration"),
        tool_call_id: ToolCallId::from("tc_integration"),
        exec_idempotency_key: IdempotencyKey::from("attempt:1"),
        effective_project_root: project_root.to_path_buf(),
        exec_driver: runtime.engine().exec_driver().clone(),
        cas: runtime.engine().cas().clone(),
        delta_tx,
        cancel: CancellationToken::new(),
    }
}

async fn submit_input(
    dispatcher: &HostDispatcher,
    thread_id: &ThreadId,
    content: &str,
) -> HostRequestEnvelope {
    let env = HostRequestEnvelope {
        request_id: format!("req_{}", Uuid::now_v7()),
        request: HostRequest::SubmitInput {
            thread_id: thread_id.clone(),
            content: content.into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        },
    };
    let frame = dispatcher.handle_rpc(env.clone()).await;
    assert!(
        matches!(&frame, HostFrame::Response { ok: true, .. }),
        "submit failed: {frame:?}"
    );
    env
}

async fn commit_extension_fact(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    namespace: &str,
    ext_type: &str,
    data: serde_json::Value,
) {
    let latest = runtime
        .engine()
        .store()
        .get_thread(thread_id)
        .await
        .unwrap()
        .unwrap();
    runtime
        .engine()
        .commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from(format!("corr_{}", Uuid::now_v7())),
            idempotency_key: None,
            created_at_ms: latest.updated_at_ms,
            payload: Fact::ExtensionFact {
                namespace: namespace.into(),
                ext_type: ext_type.into(),
                critical: false,
                cas_refs: vec![],
                data,
            },
        })
        .await
        .unwrap();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProviderMode {
    MultiThread,
    PromptCache,
}

struct IntegrationProvider {
    mode: ProviderMode,
    seen: Mutex<Vec<LlmRequest>>,
    next_call_id: AtomicUsize,
}

impl IntegrationProvider {
    fn new(mode: ProviderMode) -> Self {
        Self {
            mode,
            seen: Mutex::new(Vec::new()),
            next_call_id: AtomicUsize::new(1),
        }
    }

    fn seen_requests(&self) -> Vec<LlmRequest> {
        self.seen.lock().unwrap().clone()
    }

    fn tool_call(
        &self,
        model_id: String,
        wire_name: &str,
        arguments: serde_json::Value,
    ) -> LlmResponse {
        let id = self.next_call_id.fetch_add(1, Ordering::SeqCst);
        LlmResponse {
            model_id,
            assistant_text: String::new(),
            reasoning: None,
            tool_calls: vec![ProviderToolCall {
                tool_call_id: ToolCallId::from(format!("tc_{id}")),
                wire_name: wire_name.into(),
                arguments_json: arguments.to_string(),
            }],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::ToolUse,
        }
    }
}

#[async_trait]
impl ModelProvider for IntegrationProvider {
    fn provider_id(&self) -> &str {
        "integration_provider"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        self.seen.lock().unwrap().push(req.clone());
        if req.immutable_prefix_messages.is_some()
            && matches!(
                req.messages.last(),
                Some(ProviderMessage::User { content, .. })
                    if content.contains("CONTEXT CHECKPOINT COMPACTION")
            )
        {
            return Ok(LlmResponse {
                model_id: req.fingerprint.model_id.clone(),
                assistant_text: "Summary: compacted context".into(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            });
        }
        let last_user = req.messages.iter().rev().find_map(|message| match message {
            ProviderMessage::User { content, .. } => Some(content),
            _ => None,
        });
        let last_is_user = matches!(req.messages.last(), Some(ProviderMessage::User { .. }));
        if last_is_user {
            match self.mode {
                ProviderMode::MultiThread
                    if req.fingerprint.model_id == "worker-a"
                        && last_user.is_some_and(|content| content.contains("turn 1"))
                        && req
                            .tools
                            .iter()
                            .any(|tool| tool.wire_name == "plugin_mount") =>
                {
                    return Ok(self.tool_call(
                        req.fingerprint.model_id.clone(),
                        "plugin_mount",
                        serde_json::json!({
                            "plugin_id": "agent.echo",
                            "action": "enable",
                            "scope": "ephemeral",
                            "ttl_turns": 2
                        }),
                    ));
                }
                ProviderMode::PromptCache
                    if req.fingerprint.model_id == "i2-model"
                        && last_user.is_some_and(|content| content.contains("turn 1"))
                        && req.tools.iter().any(|tool| tool.wire_name == "read") =>
                {
                    return Ok(self.tool_call(
                        req.fingerprint.model_id.clone(),
                        "read",
                        serde_json::json!({"path": "src/lib.rs"}),
                    ));
                }
                _ => {}
            }
        }
        Ok(LlmResponse {
            model_id: req.fingerprint.model_id.clone(),
            assistant_text: "final answer".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        })
    }
}

fn thread_config(model_id: &str, include: Vec<&str>) -> HarnessConfigSnapshot {
    let mut config = HarnessConfigSnapshot {
        schema_version: 1,
        profile_name: model_id.into(),
        model_id: model_id.into(),
        context_mode: ContextEvolutionMode::Neutral,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: BTreeMap::new(),
    };
    config.extensions.insert(
        "xylitol.providers".into(),
        serde_json::json!({
            "tools": {
                "include": include,
                "exclude": [],
                "wire_map": {}
            }
        }),
    );
    config
}

#[tokio::test]
async fn i1_threads_isolate_profiles_and_schedule_plugin_mount_at_turn_boundary() {
    let dir = TempDir::new().unwrap();
    let project_a = dir.path().join("proj-a");
    let project_b = dir.path().join("proj-b");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(IntegrationProvider::new(ProviderMode::MultiThread));
    let dyn_provider: Arc<dyn ModelProvider> = provider.clone();
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.clock = Some(clock);
    cfg.extensions.provider = Some(dyn_provider);
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    register_plugin_tool(
        &runtime,
        "agent.echo",
        "1.0.0",
        "echo",
        ControlPlane::AgentTogglable,
        false,
        "echoed",
    );
    register_plugin_tool(
        &runtime,
        "builtin.keep",
        "1.0.0",
        "keep",
        ControlPlane::HumanOnly,
        true,
        "kept",
    );
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let thread_a_id = ThreadId::from("th_i1_a");
    let thread_b_id = ThreadId::from("th_i1_b");
    let config_a = thread_config(
        "worker-a",
        vec!["keep", "plugin_list", "plugin_mount", "echo"],
    );
    let config_b = thread_config("worker-b", vec!["keep", "plugin_list"]);
    runtime.set_thread_config(&thread_a_id, config_a.clone());
    runtime.set_thread_config(&thread_b_id, config_b.clone());
    let profile_a = configured_profile_tools(&config_a).unwrap();
    let profile_b = configured_profile_tools(&config_b).unwrap();
    let resolved_a = runtime
        .plugin_mount()
        .resolve_tools_for(&thread_a_id, &project_a, &profile_a)
        .unwrap();
    let resolved_b = runtime
        .plugin_mount()
        .resolve_tools_for(&thread_b_id, &project_b, &profile_b)
        .unwrap();
    runtime.engine().set_thread_tools(&thread_a_id, resolved_a);
    runtime.engine().set_thread_tools(&thread_b_id, resolved_b);
    let _thread_a = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_a_id.clone()),
            session_id: None,
            project_root: project_a.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let _thread_b = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_b_id.clone()),
            session_id: None,
            project_root: project_b.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let initial_epoch_a = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_a_id)
        .await
        .unwrap()
        .unwrap();
    let initial_epoch_b = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_b_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial_epoch_a.epoch_index, 1);
    assert_eq!(initial_epoch_b.epoch_index, 1);
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread_a_id, "echo")
            .is_none()
    );

    submit_input(&dispatcher, &thread_a_id, "turn 1: schedule echo").await;
    runtime.engine().wait_turn_idle(&thread_a_id).await;
    let after_turn_1 = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_a_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after_turn_1.epoch_id, initial_epoch_a.epoch_id,
        "mid-turn plugin_mount must not rotate the current ContextEpoch"
    );
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread_a_id, "echo")
            .is_none()
    );
    assert_eq!(
        runtime.plugin_mount().pending_directive_count(&thread_a_id),
        1
    );

    let env_a_turn_2 = HostRequestEnvelope {
        request_id: "req_i1_a2".into(),
        request: HostRequest::SubmitInput {
            thread_id: thread_a_id.clone(),
            content: "turn 2".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        },
    };
    let env_b = HostRequestEnvelope {
        request_id: "req_i1_b1".into(),
        request: HostRequest::SubmitInput {
            thread_id: thread_b_id.clone(),
            content: "thread b task".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        },
    };
    let (frame_a, frame_b) = tokio::join!(
        dispatcher.handle_rpc(env_a_turn_2),
        dispatcher.handle_rpc(env_b)
    );
    assert!(matches!(frame_a, HostFrame::Response { ok: true, .. }));
    assert!(matches!(frame_b, HostFrame::Response { ok: true, .. }));
    runtime.engine().wait_turn_idle(&thread_a_id).await;
    runtime.engine().wait_turn_idle(&thread_b_id).await;

    let epoch_a_turn_2 = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_a_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(epoch_a_turn_2.epoch_index, 2);
    assert_ne!(epoch_a_turn_2.epoch_id, initial_epoch_a.epoch_id);
    assert_ne!(
        epoch_a_turn_2.manifest.tool_manifest_hash,
        initial_epoch_a.manifest.tool_manifest_hash
    );
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread_a_id, "echo")
            .is_some()
    );
    let epoch_b_after_turn = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_b_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(epoch_b_after_turn.epoch_id, initial_epoch_b.epoch_id);
    assert_eq!(
        epoch_b_after_turn.model_id, "worker-b",
        "thread B profile/config must not be affected"
    );
    let b_tools: Vec<String> = runtime
        .engine()
        .list_tools_for(&thread_b_id)
        .iter()
        .map(|tool| tool.descriptor().wire_name.clone())
        .collect();
    assert_eq!(b_tools, vec!["keep".to_owned(), "plugin_list".to_owned()]);
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread_b_id, "echo")
            .is_none()
    );

    let list_tool = PluginListTool::new(Arc::clone(runtime.plugin_mount()));
    let listed = list_tool
        .execute(
            make_tool_ctx(&runtime, &thread_a_id, &project_a),
            serde_json::json!({}),
        )
        .await
        .unwrap();
    let ToolExecOutput::Completed { output, .. } = listed else {
        panic!("expected completed plugin_list");
    };
    let snapshot: serde_json::Value = serde_json::from_str(output.text_or_preview()).unwrap();
    assert!(
        snapshot["fibers"]
            .as_array()
            .is_some_and(|fibers| !fibers.is_empty())
    );
    assert!(snapshot["catalog"].as_array().is_some_and(|catalog| {
        catalog
            .iter()
            .any(|descriptor| descriptor["plugin_id"] == "agent.echo")
    }));
    assert!(snapshot["effective"].as_array().is_some_and(|states| {
        states
            .iter()
            .any(|state| state["plugin_id"] == "agent.echo" && state["enabled"] == true)
    }));

    submit_input(&dispatcher, &thread_a_id, "turn 3").await;
    runtime.engine().wait_turn_idle(&thread_a_id).await;
    let epoch_turn_3 = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_a_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(epoch_turn_3.epoch_id, epoch_a_turn_2.epoch_id);
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread_a_id, "echo")
            .is_some()
    );

    submit_input(&dispatcher, &thread_a_id, "turn 4").await;
    runtime.engine().wait_turn_idle(&thread_a_id).await;
    let epoch_turn_4 = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_a_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(epoch_turn_4.epoch_index, 3);
    assert_ne!(epoch_turn_4.epoch_id, epoch_a_turn_2.epoch_id);
    assert_eq!(
        epoch_turn_4.manifest.tool_manifest_hash,
        initial_epoch_a.manifest.tool_manifest_hash
    );
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread_a_id, "echo")
            .is_none()
    );
    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&thread_a_id, 0, 500)
        .await
        .unwrap();
    assert!(facts.iter().any(|fact| {
        fact.fact_type == "extension.fact"
            && fact.payload_json["namespace"] == "plugin.mount"
            && fact.payload_json["ext_type"] == "scheduled"
    }));
    assert!(facts.iter().any(|fact| {
        fact.fact_type == "extension.fact"
            && fact.payload_json["namespace"] == "plugin.mount"
            && fact.payload_json["ext_type"] == "expired"
            && fact.payload_json["data"]["plugin_id"] == "agent.echo"
    }));
    assert_eq!(
        runtime
            .engine()
            .store()
            .get_active_epoch(&thread_b_id)
            .await
            .unwrap()
            .unwrap()
            .epoch_id,
        initial_epoch_b.epoch_id
    );

    let seen = provider.seen_requests();
    let request_with_turn = |turn: &str| {
        seen.iter().find(|req| {
            req.fingerprint.model_id == "worker-a"
                && req.messages.iter().any(|message| {
                    matches!(message, ProviderMessage::User { content, .. } if content.contains(turn))
                })
                && inspect_turn_marker(req, turn)
        })
    };
    let turn_1 = request_with_turn("turn 1").expect("turn 1 request");
    assert!(!turn_1.tools.iter().any(|tool| tool.wire_name == "echo"));
    let turn_2 = request_with_turn("turn 2").expect("turn 2 request");
    assert!(turn_2.tools.iter().any(|tool| tool.wire_name == "echo"));
    let turn_3 = request_with_turn("turn 3").expect("turn 3 request");
    assert!(turn_3.tools.iter().any(|tool| tool.wire_name == "echo"));
    let turn_4 = request_with_turn("turn 4").expect("turn 4 request");
    assert!(!turn_4.tools.iter().any(|tool| tool.wire_name == "echo"));
    let b_request = seen
        .iter()
        .find(|req| req.fingerprint.model_id == "worker-b")
        .expect("worker-b request");
    assert!(!b_request.tools.iter().any(|tool| tool.wire_name == "echo"));
    runtime.shutdown().await.unwrap();
}

fn inspect_turn_marker(req: &LlmRequest, turn: &str) -> bool {
    req.messages.iter().any(
        |message| matches!(message, ProviderMessage::User { content, .. } if content.contains(turn)),
    )
}

struct I2McpBridge {
    responses: Mutex<VecDeque<Option<serde_json::Value>>>,
}

impl I2McpBridge {
    fn new(responses: Vec<Option<serde_json::Value>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
        }
    }
}

impl McpHostBridge for I2McpBridge {
    fn statuses(&self) -> Vec<McpServerStatus> {
        Vec::new()
    }

    fn next_context_delta(
        &self,
        _last_injected_rev: u64,
        _last_injected_hash: Option<&str>,
        _user_input: &str,
    ) -> Option<serde_json::Value> {
        self.responses.lock().unwrap().pop_front().flatten()
    }
}

fn set_mtime(path: &Path, secs: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

fn request_for_user<'a>(seen: &'a [LlmRequest], turn: &str) -> &'a LlmRequest {
    seen.iter()
        .find(|req| {
            matches!(
                req.messages.last(),
                Some(ProviderMessage::User { content, .. }) if content.contains(turn)
            )
        })
        .unwrap_or_else(|| panic!("request for {turn} not found"))
}

#[tokio::test]
async fn i2_prompt_cache_prefix_and_cross_epoch_treeshake_are_byte_stable() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(project.join("src")).unwrap();
    let lib_file = project.join("src/lib.rs");
    let agents_file = project.join("AGENTS.md");
    fs::write(&lib_file, "one\n").unwrap();
    fs::write(&agents_file, "rule one\n").unwrap();
    let clock = Arc::new(ManualClock::new(1_704_067_200_000 + 10 * 3_600_000));
    let provider = Arc::new(IntegrationProvider::new(ProviderMode::PromptCache));
    let dyn_provider: Arc<dyn ModelProvider> = provider.clone();
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.default_config.model_id = "i2-model".into();
    cfg.default_config.profile_name = "i2".into();
    cfg.extensions.clock = Some(clock.clone());
    cfg.extensions.provider = Some(dyn_provider);
    cfg.extensions.tools.push(Arc::new(StaticTool {
        descriptor: static_tool_descriptor("test.read", "1.0.0", "read"),
        output: "read ok".into(),
    }));
    let mcp = Arc::new(I2McpBridge::new(vec![
        Some(serde_json::json!({
            "revision": 1,
            "content_hash": "hash-one",
            "servers": [
                {"server_id": "docs", "phase": "ready", "instructions_excerpt": "docs first"},
                {"server_id": "code", "phase": "ready", "instructions_excerpt": "code tools"}
            ]
        })),
        Some(serde_json::json!({
            "revision": 2,
            "content_hash": "hash-two",
            "servers": [{"server_id": "code", "phase": "ready", "instructions_excerpt": "code tools"}]
        })),
        Some(serde_json::json!({
            "revision": 3,
            "content_hash": "hash-three",
            "servers": []
        })),
        None,
    ]));
    cfg.extensions.mcp_bridge = Some(mcp);
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_i2")),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    submit_input(&dispatcher, &thread.thread_id, "turn 1").await;
    runtime.engine().wait_turn_idle(&thread.thread_id).await;
    clock.advance_ms(16 * 60_000);
    fs::write(&agents_file, "rule two\n").unwrap();
    set_mtime(&agents_file, 1_100_000);
    commit_extension_fact(
        &runtime,
        &thread.thread_id,
        "ui.surface",
        "surface.present",
        serde_json::json!({"surface_id": "board", "state_text": "state one"}),
    )
    .await;
    submit_input(&dispatcher, &thread.thread_id, "turn 2").await;
    runtime.engine().wait_turn_idle(&thread.thread_id).await;

    clock.advance_ms(16 * 60_000);
    fs::write(&lib_file, "two\n").unwrap();
    set_mtime(&lib_file, 1_200_000);
    fs::remove_file(&agents_file).unwrap();
    commit_extension_fact(
        &runtime,
        &thread.thread_id,
        "ui.surface",
        "close",
        serde_json::json!({"surface_id": "board"}),
    )
    .await;
    submit_input(&dispatcher, &thread.thread_id, "turn 3").await;
    runtime.engine().wait_turn_idle(&thread.thread_id).await;
    let stored_facts = runtime
        .engine()
        .store()
        .read_thread_facts(&thread.thread_id, 0, 500)
        .await
        .unwrap();
    assert!(stored_facts.iter().any(|fact| {
        fact.fact_type == "extension.fact"
            && fact.payload_json["namespace"] == "context.delta"
            && fact.payload_json["ext_type"] == "file_drift"
            && fact.payload_json["cas_refs"]
                .as_array()
                .is_some_and(|refs| !refs.is_empty())
    }));

    let seen = provider.seen_requests();
    assert_eq!(
        seen.len(),
        4,
        "3 turns with one read tool call must yield 4 model steps"
    );
    assert!(
        seen.iter()
            .all(|req| req.fingerprint.model_id == "i2-model")
    );
    for pair in seen.windows(2) {
        assert_eq!(
            serde_json::to_vec(&pair[0].system_blocks).unwrap(),
            serde_json::to_vec(&pair[1].system_blocks).unwrap(),
            "system_blocks prefix must be byte-identical within one epoch"
        );
        let previous = serde_json::to_vec(&pair[0].messages).unwrap();
        let current_prefix =
            serde_json::to_vec(&pair[1].messages[..pair[0].messages.len()]).unwrap();
        assert_eq!(
            previous, current_prefix,
            "messages prefix must be byte-identical within one epoch"
        );
        assert_eq!(pair[0].tools, pair[1].tools);
        assert_eq!(pair[0].fingerprint, pair[1].fingerprint);
    }

    let old_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&thread.thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old_epoch.epoch_index, 1);
    let mut switched = runtime.engine().effective_config(&thread.thread_id);
    switched.model_id = "i2-model-switched".into();
    switched.profile_name = "i2-switched".into();
    runtime.set_thread_config(&thread.thread_id, switched);
    submit_input(&dispatcher, &thread.thread_id, "turn 4").await;
    runtime.engine().wait_turn_idle(&thread.thread_id).await;
    let new_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&thread.thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(new_epoch.epoch_index, 2);
    assert_eq!(new_epoch.model_id, "i2-model-switched");
    assert_ne!(
        new_epoch.manifest.harness_config_hash,
        old_epoch.manifest.harness_config_hash
    );
    let seen = provider.seen_requests();
    let switched_request = seen
        .iter()
        .find(|req| req.fingerprint.model_id == "i2-model-switched")
        .expect("switched epoch request");
    let context_deltas: BTreeMap<String, String> = switched_request
        .messages
        .iter()
        .filter_map(|message| match message {
            ProviderMessage::ReadOnlyHistoricalFact { label, body }
                if label.starts_with("context.delta:") =>
            {
                Some((label.clone(), body.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(context_deltas.len(), 2, "got {context_deltas:?}");
    let file_body = context_deltas
        .get("context.delta:file_drift")
        .expect("latest file drift kept");
    assert!(file_body.contains("+two"));
    let time_body = context_deltas
        .get("context.delta:time_context")
        .expect("latest time context kept");
    assert!(time_body.contains("Current time:"));
    assert!(!context_deltas.contains_key("context.delta:rules_delta"));
    assert!(!context_deltas.contains_key("context.delta:surface_state"));
    assert!(!context_deltas.contains_key("context.delta:mcp"));
    assert!(
        context_deltas
            .values()
            .all(|body| !body.contains("no longer apply"))
    );
    assert!(
        context_deltas
            .values()
            .all(|body| !body.contains("MCP server"))
    );
    let _ = request_for_user(&seen, "turn 4");
    runtime.shutdown().await.unwrap();
}

struct TestWindowGuard(DefaultWindowGuard);

#[async_trait]
impl ContextWindowGuard for TestWindowGuard {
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
        Ok(plan.map(|plan| CompactionDecision {
            strategy: plan.strategy,
            handoff_text: plan.handoff_text,
            next_rollup: plan.next_rollup,
            tokens_before: plan.tokens_before,
            tokens_after: plan.tokens_after,
        }))
    }
}

#[tokio::test]
async fn i2_compaction_persists_context_delta_snapshot_and_rehydrates_new_epoch() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(project.join("src")).unwrap();
    let baseline_bytes = b"baseline line\n";
    fs::write(project.join("src/baseline.rs"), baseline_bytes).unwrap();
    let baseline_hash = blake3::hash(baseline_bytes).to_hex().to_string();
    let provider = Arc::new(IntegrationProvider::new(ProviderMode::PromptCache));
    let dyn_provider: Arc<dyn ModelProvider> = provider.clone();
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.default_config.model_id = "compact-model".into();
    cfg.default_config.profile_name = "compact".into();
    cfg.default_config.context_mode = ContextEvolutionMode::Guided;
    cfg.default_config.extensions.insert(
        "xylitol.providers".into(),
        serde_json::json!({
            "context_window": 4096,
            "window_policy": {
                "clear_ratio": 0.4,
                "compact_ratio": 0.0,
                "emergency_compact_ratio": 0.0,
                "keep_recent_steps": 4,
                "expose_meter": false
            },
            "system_preamble": "stable preamble"
        }),
    );
    cfg.extensions.clock = Some(Arc::new(ManualClock::new(1_700_000_000_000)));
    cfg.extensions.provider = Some(dyn_provider.clone());
    cfg.extensions.window_guard = Some(Arc::new(TestWindowGuard(DefaultWindowGuard::new(
        dyn_provider,
        Arc::new(ModelCatalog::builtin()),
    ))));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_i2_compact")),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    commit_extension_fact(
        &runtime,
        &thread.thread_id,
        "context.delta",
        "file_drift",
        serde_json::json!({
            "key": "file:src/baseline.rs",
            "action": "update",
            "content_hash": baseline_hash,
            "rendered_text": "baseline line"
        }),
    )
    .await;
    submit_input(&dispatcher, &thread.thread_id, "compact me").await;
    runtime.engine().wait_turn_idle(&thread.thread_id).await;

    let active = runtime
        .engine()
        .store()
        .get_active_epoch(&thread.thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.epoch_index, 2);
    assert!(active.handoff_cas_hash.is_some());
    let snapshot = active
        .rollup
        .extensions
        .get(CONTEXT_DELTA_SNAPSHOT_KEY)
        .expect("compaction must persist context.delta snapshot");
    let entries = snapshot.as_array().expect("snapshot array");
    assert!(
        entries.iter().any(|entry| {
            entry["key"] == "file:src/baseline.rs" && entry["rendered_text"] == "baseline line"
        }),
        "snapshot entries: {snapshot}"
    );
    assert!(
        serde_json::to_vec(snapshot).unwrap().len() <= 8 * 1024,
        "snapshot must stay within the byte budget"
    );
    let seen = provider.seen_requests();
    assert_eq!(seen.len(), 2, "1 summary call + 1 compacted main call");
    assert_eq!(
        seen[0].immutable_prefix_messages,
        Some(seen[0].messages.len() - 1),
        "summary call keeps all prior messages as the immutable prefix"
    );
    assert!(matches!(
        seen[0].messages.last(),
        Some(ProviderMessage::User { content, .. })
            if content.starts_with(COMPACTION_USER_INSTRUCTION)
    ));
    assert!(
        seen[0]
            .system_blocks
            .iter()
            .any(|block| block.contains("stable preamble")),
        "summary call preserves the original system prefix"
    );
    let main_system = seen[1].system_blocks.join("\n");
    assert!(main_system.contains("stable preamble"));
    assert!(main_system.contains("Summary: compacted context"));
    assert!(main_system.contains("## Restored Environment Context"));
    assert!(main_system.contains("[context.delta:file:src/baseline.rs]\nbaseline line"));
    assert!(main_system.contains("[context.delta:time:clock]"));
    runtime.shutdown().await.unwrap();
}
