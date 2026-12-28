//! 宿主级压缩分叉集成：真实投影前缀保持、默认工具门无事实/无副作用、
//! 只读 allowlist 仅走无账本临时执行，以及审计 CAS 的前缀/工具记录。

use async_trait::async_trait;
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::{CreateThreadRequest, ManualClock};
use xylitol_host::{
    HostConfig, HostDispatcher, HostFrame, HostRequest, HostRequestEnvelope, HostRuntime,
    JsCompactionPolicy,
};
use xylitol_providers::{
    COMPACTION_METADATA_KEY, CompactionToolPolicy, ModelCatalog, SharedCompactionPolicy,
    configured_context_window,
};
use xylitol_sdk::*;

#[derive(Clone)]
enum Reply {
    Tools(Vec<ProviderToolCall>),
    Text(String),
}

struct ScriptedHostProvider {
    requests: Arc<Mutex<Vec<LlmRequest>>>,
    replies: Mutex<VecDeque<Reply>>,
}

impl ScriptedHostProvider {
    fn new(replies: Vec<Reply>) -> (Arc<Self>, Arc<Mutex<Vec<LlmRequest>>>) {
        let requests = Arc::new(Mutex::new(Vec::new()));
        (
            Arc::new(Self {
                requests: Arc::clone(&requests),
                replies: Mutex::new(replies.into()),
            }),
            requests,
        )
    }
}

#[async_trait]
impl ModelProvider for ScriptedHostProvider {
    fn provider_id(&self) -> &str {
        "host_scripted"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        self.requests.lock().unwrap().push(req.clone());
        let reply = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected provider call in manual compaction");
        match reply {
            Reply::Text(text) => Ok(LlmResponse {
                model_id: req.fingerprint.model_id,
                assistant_text: text,
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage {
                    input_tokens: 1_000,
                    output_tokens: 100,
                    cache_read_tokens: 700,
                    cache_write_tokens: 20,
                    cost_micros: 3,
                },
                finish_reason: FinishReason::Stop,
            }),
            Reply::Tools(tool_calls) => Ok(LlmResponse {
                model_id: req.fingerprint.model_id,
                assistant_text: "I need a tool before summarizing.".into(),
                reasoning: None,
                tool_calls,
                usage: TokenUsage {
                    input_tokens: 1_000,
                    output_tokens: 100,
                    cache_read_tokens: 700,
                    cache_write_tokens: 20,
                    cost_micros: 3,
                },
                finish_reason: FinishReason::ToolUse,
            }),
        }
    }
}

struct CountingTool {
    descriptor: ToolDescriptor,
    calls: Arc<AtomicUsize>,
    content: String,
    marker: Option<PathBuf>,
}

#[async_trait]
impl Tool for CountingTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn supports_ephemeral_read_only(&self) -> bool {
        self.descriptor.wire_name == "read"
            && self.descriptor.side_effect == SideEffectClass::ReadOnly
    }

    async fn execute(
        &self,
        _ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(marker) = &self.marker {
            let _ = fs::write(marker, b"side effect happened");
        }
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::try_inline(self.content.clone())
                .map_err(|error| ToolError::Execution(error.to_string()))?,
            exit_code: Some(0),
        })
    }
}

fn tool_descriptor(
    wire_name: &str,
    side_effect: SideEffectClass,
    description: &str,
) -> ToolDescriptor {
    let schema = serde_json::json!({"type": "object", "properties": {}});
    ToolDescriptor {
        plugin_id: "test.compaction.tools".into(),
        wire_name: wire_name.into(),
        version: "1".into(),
        schema_digest: format!("digest-{wire_name}"),
        description: description.into(),
        json_schema: schema,
        side_effect,
        idempotent_hint: true,
    }
}

fn tool_call(id: &str, wire_name: &str) -> ProviderToolCall {
    tool_call_with_args(id, wire_name, "{\"path\":\"src/lib.rs\"}")
}

fn tool_call_with_args(id: &str, wire_name: &str, arguments_json: &str) -> ProviderToolCall {
    ProviderToolCall {
        tool_call_id: ToolCallId::from(id),
        wire_name: wire_name.into(),
        arguments_json: arguments_json.into(),
    }
}

fn compact_request() -> HostRequest {
    HostRequest::CompactEpoch {
        thread_id: ThreadId::from("th_compaction_fork"),
        instructions: Some("keep exact paths and validation commands".into()),
    }
}

async fn append_fact(engine: &Arc<xylitol_core::CoreEngine>, thread_id: &ThreadId, payload: Fact) {
    let thread = engine
        .store()
        .get_thread(thread_id)
        .await
        .expect("get thread")
        .expect("thread exists");
    let seq = thread.head_thread_seq + 1;
    engine
        .commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: thread.head_thread_seq,
            fact_id: FactId::from(format!("f_compaction_{seq}")),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from(format!("corr_compaction_{seq}")),
            idempotency_key: None,
            created_at_ms: 1_700_000_000_000 + seq as i64,
            payload,
        })
        .await
        .expect("append fact");
}

async fn setup(
    config_extra: Option<serde_json::Value>,
    compaction_policy: Option<SharedCompactionPolicy>,
) -> (
    Arc<HostRuntime>,
    Arc<Mutex<Vec<LlmRequest>>>,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    PathBuf,
    TempDir,
) {
    setup_with_replies(
        config_extra,
        compaction_policy,
        vec![
            Reply::Tools(vec![
                tool_call("tc_read", "read"),
                tool_call("tc_edit", "edit"),
            ]),
            Reply::Text(
                "## Progress\n- Kept exact path crates/xylitol-providers/src/compaction_runtime.rs and validation command cargo test -p xylitol-providers.\n## Next steps\n- Run the gate."
                    .into(),
            ),
        ],
    )
    .await
}

async fn setup_with_replies(
    config_extra: Option<serde_json::Value>,
    compaction_policy: Option<SharedCompactionPolicy>,
    replies: Vec<Reply>,
) -> (
    Arc<HostRuntime>,
    Arc<Mutex<Vec<LlmRequest>>>,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    PathBuf,
    TempDir,
) {
    let dir = TempDir::new().expect("temp dir");
    let project = dir.path().join("project");
    fs::create_dir_all(&project).expect("project dir");
    let read_calls = Arc::new(AtomicUsize::new(0));
    let edit_calls = Arc::new(AtomicUsize::new(0));
    let edit_marker = project.join("must-not-be-written.txt");
    let read_tool: Arc<dyn Tool> = Arc::new(CountingTool {
        descriptor: tool_descriptor("read", SideEffectClass::ReadOnly, "read project files"),
        calls: Arc::clone(&read_calls),
        content: "ephemeral read body".into(),
        marker: None,
    });
    let edit_tool: Arc<dyn Tool> = Arc::new(CountingTool {
        descriptor: tool_descriptor(
            "edit",
            SideEffectClass::ProjectWrite,
            "modify project files",
        ),
        calls: Arc::clone(&edit_calls),
        content: "should never execute".into(),
        marker: Some(edit_marker.clone()),
    });
    let (provider, requests) = ScriptedHostProvider::new(replies);

    let mut yaml = r#"
schema_version: 1
default_provider: mock
default_model: model-a
providers:
  mock:
    dialect: openai_responses
    base_url: "http://127.0.0.1:1"
    api_key: "sk-test"
profiles:
  neutral:
    context_mode: neutral
models:
  model-a:
    provider: mock
    profile: neutral
    context_window: 200000
"#
    .to_owned();
    if let Some(extra) = config_extra {
        yaml.push_str(&format!("\nextensions:\n  xylitol.compaction: {extra}\n"));
    }
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.configure_providers_yaml(&yaml, None, Arc::new(ModelCatalog::builtin()), |_| {
        Some("sk-test".into())
    })
    .expect("configure providers");
    cfg.extensions.provider = Some(provider);
    cfg.extensions.tools = vec![read_tool, edit_tool];
    cfg.extensions.clock = Some(Arc::new(ManualClock::new(1_700_000_000_000)));
    cfg.extensions.compaction_policy = compaction_policy;
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let engine = runtime.engine();
    let thread = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_compaction_fork")),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: Some("compaction fork host test".into()),
            initial_goal: Some("Keep prefix and gate tools".into()),
        })
        .await
        .expect("create thread");
    append_fact(
        engine,
        &thread.thread_id,
        Fact::UserInputAccepted {
            content: PayloadOrCas::try_inline(
                "Please preserve exact path crates/xylitol-providers/src/compaction_runtime.rs and the verification command cargo test -p xylitol-providers.",
            )
            .expect("inline user input"),
            attachments: vec![],
            source: "test".into(),
        },
    )
    .await;
    let active_epoch = engine
        .store()
        .get_active_epoch(&thread.thread_id)
        .await
        .expect("active epoch")
        .expect("active epoch exists");
    append_fact(
        engine,
        &thread.thread_id,
        Fact::LlmCallCommitted {
            step_index: 1,
            epoch_id: active_epoch.epoch_id.clone(),
            model_id: "model-a".into(),
            assistant_text: PayloadOrCas::try_inline(
                "Reviewed compaction runtime and retained the exact decisions.",
            )
            .expect("inline assistant text"),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
    )
    .await;
    (runtime, requests, read_calls, edit_calls, edit_marker, dir)
}

async fn compact(runtime: &Arc<HostRuntime>) -> serde_json::Value {
    let frame = HostDispatcher::new(Arc::clone(runtime))
        .handle_rpc(HostRequestEnvelope {
            request_id: "compact".into(),
            request: compact_request(),
        })
        .await;
    match frame {
        HostFrame::Response {
            ok: true,
            result: Some(result),
            ..
        } => result,
        other => panic!("compaction failed: {other:?}"),
    }
}

#[tokio::test]
async fn manual_compaction_keeps_real_prefix_and_denies_all_tools_without_facts_or_side_effects() {
    let (runtime, requests, read_calls, edit_calls, marker, _dir) = setup(None, None).await;
    let engine = runtime.engine();
    let thread_id = ThreadId::from("th_compaction_fork");
    let projected_prefix = engine
        .project_active_request(&thread_id)
        .await
        .expect("project prefix before compaction");
    let prefix_len = projected_prefix.messages.len();

    let result = compact(&runtime).await;
    assert_eq!(result["plugin_id"], "xylitol.compaction.prefix_fork");
    assert_eq!(result["plugin_version"], "2");
    assert_eq!(result["retained_user_turns"], 1);

    let captured = requests.lock().unwrap().clone();
    assert_eq!(captured.len(), 2, "tool refusal round + summary call");
    let first = &captured[0];
    assert_eq!(first.immutable_prefix_messages, Some(prefix_len));
    assert_eq!(first.fingerprint, projected_prefix.fingerprint);
    assert_eq!(first.system_blocks, projected_prefix.system_blocks);
    assert_eq!(first.tools, projected_prefix.tools);
    assert_eq!(
        serde_json::to_value(&first.messages[..prefix_len]).unwrap(),
        serde_json::to_value(&projected_prefix.messages).unwrap()
    );
    assert!(first.tools.iter().any(|tool| tool.wire_name == "read"));
    assert!(first.tools.iter().any(|tool| tool.wire_name == "edit"));
    assert_eq!(first.messages.len(), prefix_len + 1);
    let ProviderMessage::User { content: tail, .. } = &first.messages[prefix_len] else {
        panic!("compaction tail must be a user message");
    };
    assert!(tail.contains("CONTEXT CHECKPOINT COMPACTION"));
    assert!(tail.contains("Compaction mode tool policy"));

    let second = &captured[1];
    assert_eq!(second.immutable_prefix_messages, Some(prefix_len));
    assert_eq!(
        serde_json::to_value(&second.messages[..prefix_len]).unwrap(),
        serde_json::to_value(&projected_prefix.messages).unwrap()
    );
    let ProviderMessage::ToolResult {
        is_error,
        content,
        wire_name,
        ..
    } = &second.messages[prefix_len + 2]
    else {
        panic!("first tool result must follow the assistant tool call");
    };
    assert_eq!(wire_name, "read");
    assert!(*is_error);
    assert!(content.contains("compaction_mode_tool_unavailable"));
    let ProviderMessage::ToolResult {
        is_error,
        content,
        wire_name,
        ..
    } = &second.messages[prefix_len + 3]
    else {
        panic!("second tool result must follow the assistant tool call");
    };
    assert_eq!(wire_name, "edit");
    assert!(*is_error);
    assert!(content.contains("compaction_mode_tool_unavailable"));

    assert_eq!(read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(edit_calls.load(Ordering::SeqCst), 0);
    assert!(!marker.exists(), "deny_all compaction must not write files");

    let stored = engine
        .store()
        .read_thread_facts(&thread_id, 0, 1_000)
        .await
        .expect("read stored facts");
    assert!(
        !stored
            .iter()
            .any(|fact| fact.fact_type == "tool.call_planned"),
        "compaction fork must not write ToolCallPlanned facts"
    );
    assert!(
        !stored
            .iter()
            .any(|fact| fact.fact_type == "tool.call_completed"),
        "compaction fork must not write ToolCallCompleted facts"
    );
    assert!(
        stored
            .iter()
            .any(|fact| fact.fact_type == "context_epoch.compacted")
    );
    assert!(
        stored
            .iter()
            .any(|fact| fact.fact_type == "context_epoch.opened")
    );

    let active = engine
        .store()
        .get_active_epoch(&thread_id)
        .await
        .expect("active epoch")
        .expect("active epoch exists");
    let metadata = active
        .rollup
        .extensions
        .get(COMPACTION_METADATA_KEY)
        .expect("compaction metadata");
    assert_eq!(metadata["plugin_id"], "xylitol.compaction.prefix_fork");
    assert_eq!(metadata["prefix_preserved"], true);
    assert_eq!(metadata["tool_calls_requested"], 2);
    assert_eq!(metadata["tool_calls_denied"], 2);
    assert_eq!(metadata["tool_calls_executed"], 0);
    assert_eq!(metadata["usage"]["input_tokens"], 2_000);
    assert_eq!(metadata["cache_read_tokens"], 1_400);
    assert_eq!(metadata["prefix_hash"].as_str().map(str::len), Some(64));
    let audit_ref = metadata["audit_cas_ref"].as_str().expect("audit CAS ref");
    let audit_bytes = engine
        .cas()
        .get_bytes(audit_ref)
        .await
        .expect("read audit")
        .expect("audit exists");
    let audit: serde_json::Value = serde_json::from_slice(&audit_bytes).expect("audit json");
    assert_eq!(audit["plugin_id"], "xylitol.compaction.prefix_fork");
    assert_eq!(audit["trigger"], "manual");
    assert_eq!(audit["tool_policy"]["mode"], "deny_all");
    assert_eq!(audit["prefix_preserved"], true);
    assert_eq!(
        audit["request"]["immutable_prefix_messages"],
        prefix_len as u64
    );
    assert_eq!(
        audit["request"]["tools"],
        serde_json::to_value(&projected_prefix.tools).unwrap()
    );
    assert_eq!(audit["tool_calls_requested"], 2);
    assert_eq!(audit["tool_calls_denied"], 2);
    assert_eq!(audit["tool_calls_executed"], 0);
    assert_eq!(audit["rounds"].as_array().unwrap().len(), 2);
    assert_eq!(
        audit["rounds"][0]["tool_decisions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        audit["rounds"][0]["tool_decisions"][0]["decision"],
        "denied_by_policy"
    );
    assert!(
        audit["guarantees"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| { entry.as_str().unwrap_or("").contains("摘要请求保留当前") })
    );
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn manual_compaction_read_only_allowlist_executes_ephemerally_and_never_writes_facts_or_files()
 {
    let (runtime, requests, read_calls, edit_calls, marker, _dir) = setup(
        Some(serde_json::json!({
            "tool_policy": {"mode": "read_only_allowlist", "wire_names": ["read"]},
            "include_tool_unavailable_note": true
        })),
        None,
    )
    .await;
    let engine = runtime.engine();
    let thread_id = ThreadId::from("th_compaction_fork");
    let projected_prefix = engine
        .project_active_request(&thread_id)
        .await
        .expect("project prefix before compaction");
    let prefix_len = projected_prefix.messages.len();

    let result = compact(&runtime).await;
    assert_eq!(result["plugin_id"], "xylitol.compaction.prefix_fork");

    assert_eq!(
        read_calls.load(Ordering::SeqCst),
        1,
        "read-only tool executes once"
    );
    assert_eq!(
        edit_calls.load(Ordering::SeqCst),
        0,
        "write tool must never execute"
    );
    assert!(!marker.exists(), "write tool must not create a marker file");

    let captured = requests.lock().unwrap().clone();
    assert_eq!(captured.len(), 2);
    let first = &captured[0];
    assert_eq!(first.immutable_prefix_messages, Some(prefix_len));
    assert_eq!(first.system_blocks, projected_prefix.system_blocks);
    assert_eq!(first.tools, projected_prefix.tools);
    assert_eq!(
        serde_json::to_value(&first.messages[..prefix_len]).unwrap(),
        serde_json::to_value(&projected_prefix.messages).unwrap()
    );
    let second = &captured[1];
    assert_eq!(
        serde_json::to_value(&second.messages[..prefix_len]).unwrap(),
        serde_json::to_value(&projected_prefix.messages).unwrap()
    );
    let ProviderMessage::ToolResult {
        wire_name,
        is_error,
        content,
        ..
    } = &second.messages[prefix_len + 2]
    else {
        panic!("first result is read");
    };
    assert_eq!(wire_name, "read");
    assert!(!*is_error);
    assert_eq!(content, "ephemeral read body");
    let ProviderMessage::ToolResult {
        wire_name,
        is_error,
        content,
        ..
    } = &second.messages[prefix_len + 3]
    else {
        panic!("second result is edit");
    };
    assert_eq!(wire_name, "edit");
    assert!(*is_error);
    assert!(content.contains("compaction_mode_tool_unavailable"));

    let stored = engine
        .store()
        .read_thread_facts(&thread_id, 0, 1_000)
        .await
        .expect("read stored facts");
    assert!(
        !stored
            .iter()
            .any(|fact| fact.fact_type == "tool.call_planned")
    );
    assert!(
        !stored
            .iter()
            .any(|fact| fact.fact_type == "tool.call_completed")
    );
    let allowed_epoch = engine
        .store()
        .get_active_epoch(&thread_id)
        .await
        .expect("active epoch")
        .expect("active epoch exists");
    let metadata = allowed_epoch
        .rollup
        .extensions
        .get(COMPACTION_METADATA_KEY)
        .expect("metadata");
    assert_eq!(metadata["tool_calls_requested"], 2);
    assert_eq!(metadata["tool_calls_denied"], 1);
    assert_eq!(metadata["tool_calls_executed"], 1);
    assert_eq!(metadata["tool_policy"]["mode"], "read_only_allowlist");
    assert_eq!(metadata["prefix_preserved"], true);

    let audit_ref = metadata["audit_cas_ref"].as_str().expect("audit ref");
    let audit_bytes = engine.cas().get_bytes(audit_ref).await.unwrap().unwrap();
    let audit: serde_json::Value = serde_json::from_slice(&audit_bytes).unwrap();
    assert_eq!(
        audit["rounds"][0]["tool_decisions"][0]["decision"],
        "executed"
    );
    assert_eq!(
        audit["rounds"][0]["tool_decisions"][1]["decision"],
        "denied_by_policy"
    );
    assert_eq!(audit["tool_policy"]["mode"], "read_only_allowlist");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn read_only_allowlist_rejects_run_code_without_nested_write_or_audit_facts() {
    let run_code_arguments = serde_json::json!({
        "code": "return await tools.write({ path: \"nested-write.txt\", content: \"must not be written\" });"
    })
    .to_string();
    let (runtime, requests, read_calls, edit_calls, marker, dir) = setup_with_replies(
        Some(serde_json::json!({
            "tool_policy": {"mode": "read_only_allowlist", "wire_names": ["run_code"]}
        })),
        None,
        vec![
            Reply::Tools(vec![tool_call_with_args(
                "tc_run_code",
                "run_code",
                &run_code_arguments,
            )]),
            Reply::Text("## Summary after rejecting nested code execution".into()),
        ],
    )
    .await;

    let result = compact(&runtime).await;
    assert_eq!(result["plugin_id"], "xylitol.compaction.prefix_fork");
    assert_eq!(read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(edit_calls.load(Ordering::SeqCst), 0);
    assert!(!marker.exists());
    assert!(
        !dir.path().join("project").join("nested-write.txt").exists(),
        "run_code must not reach nested write during compaction"
    );

    let captured = requests.lock().unwrap().clone();
    assert_eq!(captured.len(), 2);
    let prefix_len = captured[0]
        .immutable_prefix_messages
        .expect("compaction request preserves prefix boundary");
    let ProviderMessage::ToolResult {
        wire_name,
        is_error,
        content,
        ..
    } = &captured[1].messages[prefix_len + 2]
    else {
        panic!("run_code tool result must be appended only to the temporary fork");
    };
    assert_eq!(wire_name, "run_code");
    assert!(*is_error);
    assert!(
        content.contains("not eligible for ephemeral compaction execution"),
        "unexpected refusal: {content}"
    );

    let thread_id = ThreadId::from("th_compaction_fork");
    let stored = runtime
        .engine()
        .store()
        .read_thread_facts(&thread_id, 0, 1_000)
        .await
        .expect("read stored facts");
    assert!(
        !stored
            .iter()
            .any(|fact| fact.fact_type == "tool.call_planned")
    );
    assert!(
        !stored
            .iter()
            .any(|fact| fact.fact_type == "tool.call_completed")
    );
    assert!(
        !stored.iter().any(|fact| {
            fact.fact_type == "extension.fact"
                && fact
                    .payload_json
                    .get("ext_type")
                    .and_then(serde_json::Value::as_str)
                    == Some("execution_audit")
        }),
        "nested codemode execution audit must not be written"
    );
    let active = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .expect("active epoch")
        .expect("active epoch exists");
    let metadata = active
        .rollup
        .extensions
        .get(COMPACTION_METADATA_KEY)
        .expect("compaction metadata");
    assert_eq!(metadata["tool_calls_requested"], 1);
    assert_eq!(metadata["tool_calls_denied"], 1);
    assert_eq!(metadata["tool_calls_executed"], 0);
    runtime.shutdown().await.expect("shutdown");
}

#[test]
fn compaction_policy_config_parses_from_extension_snapshot() {
    let mut config = HarnessConfigSnapshot {
        schema_version: 1,
        profile_name: "neutral".into(),
        model_id: "model-a".into(),
        context_mode: ContextEvolutionMode::Neutral,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: Default::default(),
    };
    config.extensions.insert(
        "xylitol.compaction".into(),
        serde_json::json!({
            "retain_user_turns": 5,
            "include_tool_unavailable_note": false,
            "tool_policy": {"mode": "read_only", "wire_names": []},
            "max_tool_rounds": 3,
            "max_tool_calls": 9,
            "max_output_tokens": 2048,
            "summary_model": "summary-model"
        }),
    );
    let parsed = xylitol_providers::CompactionPolicyConfig::from_snapshot(&config);
    assert_eq!(parsed.retain_user_turns, 5);
    assert!(!parsed.include_tool_unavailable_note);
    assert_eq!(parsed.tool_policy, CompactionToolPolicy::ReadOnly);
    assert_eq!(parsed.max_tool_rounds, 3);
    assert_eq!(parsed.max_tool_calls, 9);
    assert_eq!(parsed.max_output_tokens, 2048);
    assert_eq!(parsed.summary_model.as_deref(), Some("summary-model"));
    assert!(configured_context_window(&config).is_none());
}

#[tokio::test]
async fn js_policy_plugin_can_replace_the_default_strategy_for_manual_compaction() {
    let source = r#"
function plan(context) {
  return {
    trigger: context.trigger,
    instruction: "JS injected compaction instruction for manual mode.",
    retain_user_turns: 1,
    tool_policy: { mode: "deny_all" },
    max_tool_rounds: 1,
    max_tool_calls: 4,
    max_review_retries: 0,
    max_output_tokens: 2048,
    summary_model: null,
  };
}
function on_result(input) {
  return input.summary.includes("Kept exact path") ? "accept" : { decision: "reject", reason: "missing path" };
}
"#;
    let policy: SharedCompactionPolicy = Arc::new(JsCompactionPolicy::new(
        "demo.js.compaction_prefix_fork",
        "2026.12",
        source,
    ));
    let (runtime, requests, read_calls, edit_calls, marker, _dir) = setup(None, Some(policy)).await;
    let result = compact(&runtime).await;
    assert_eq!(result["plugin_id"], "demo.js.compaction_prefix_fork");
    assert_eq!(result["plugin_version"], "2026.12");
    let captured = requests.lock().unwrap().clone();
    assert!(!captured.is_empty());
    let first = &captured[0];
    let prefix_len = first
        .immutable_prefix_messages
        .expect("JS-policy compaction still preserves the prefix");
    let ProviderMessage::User { content, .. } = &first.messages[prefix_len] else {
        panic!("JS policy instruction must be appended as the tail user message");
    };
    assert!(content.starts_with("JS injected compaction instruction for manual mode."));
    assert!(content.contains("thread: th_compaction_fork"));
    assert_eq!(read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(edit_calls.load(Ordering::SeqCst), 0);
    assert!(!marker.exists());
}
