//! 压缩分叉契约测试：前缀保持、尾部指令、Harness 工具门、默认拒绝/有界重试、
//! 只读 allowlist、声明式策略回调、失败保持纪元与审计缓存用量。

use async_trait::async_trait;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_providers::*;
use xylitol_sdk::*;

#[derive(Clone)]
enum Reply {
    Text(String),
    Tools(Vec<ProviderToolCall>),
    Fatal(String),
    Transient(String),
    Cancelled,
    Empty,
    HugeSummary,
}

struct ScriptedProvider {
    requests: Arc<Mutex<Vec<LlmRequest>>>,
    replies: Mutex<VecDeque<Reply>>,
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
    fn provider_id(&self) -> &str {
        "scripted"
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
            .expect("scripted provider received an unexpected model call");
        let usage = TokenUsage {
            input_tokens: 1_000,
            output_tokens: 100,
            cache_read_tokens: 800,
            cache_write_tokens: 50,
            cost_micros: 7,
        };
        match reply {
            Reply::Text(text) => Ok(LlmResponse {
                model_id: req.fingerprint.model_id,
                assistant_text: text,
                reasoning: Some("short hidden reasoning".into()),
                tool_calls: vec![],
                usage,
                finish_reason: FinishReason::Stop,
            }),
            Reply::Tools(tool_calls) => Ok(LlmResponse {
                model_id: req.fingerprint.model_id,
                assistant_text: "I need a tool before summarizing.".into(),
                reasoning: None,
                tool_calls,
                usage,
                finish_reason: FinishReason::ToolUse,
            }),
            Reply::Empty => Ok(LlmResponse {
                model_id: req.fingerprint.model_id,
                assistant_text: "   ".into(),
                reasoning: None,
                tool_calls: vec![],
                usage,
                finish_reason: FinishReason::Stop,
            }),
            Reply::HugeSummary => Ok(LlmResponse {
                model_id: req.fingerprint.model_id,
                assistant_text: "x".repeat(12_000),
                reasoning: None,
                tool_calls: vec![],
                usage,
                finish_reason: FinishReason::Stop,
            }),
            Reply::Fatal(message) => Err(ProviderError::Fatal(message)),
            Reply::Transient(message) => Err(ProviderError::Transient(message)),
            Reply::Cancelled => Err(ProviderError::Cancelled),
        }
    }
}

fn tool_call(id: &str, wire_name: &str, arguments: &str) -> ProviderToolCall {
    ProviderToolCall {
        tool_call_id: ToolCallId::from(id),
        wire_name: wire_name.into(),
        arguments_json: arguments.into(),
    }
}

fn descriptor(wire_name: &str, side_effect: SideEffectClass) -> ToolDescriptor {
    ToolDescriptor {
        plugin_id: "test.tools".into(),
        wire_name: wire_name.into(),
        version: "1".into(),
        schema_digest: format!("digest-{wire_name}"),
        description: format!("{wire_name} tool description"),
        json_schema: serde_json::json!({"type": "object", "properties": {}}),
        side_effect,
        idempotent_hint: true,
    }
}

fn prefix_request(model_id: &str, tail_ends_with_user: bool) -> LlmRequest {
    let detail =
        "immutable path crates/xylitol-providers/src/compaction.rs and validation commands. "
            .repeat(80);
    let mut messages = vec![
        ProviderMessage::User {
            content: detail,
            attachments: vec![],
        },
        ProviderMessage::Assistant {
            content: "I have reviewed the implementation and will preserve the exact decisions."
                .into(),
            tool_calls: vec![],
        },
    ];
    messages.push(ProviderMessage::User {
        content: "Please retain exact paths, verification commands and the recent decisions."
            .repeat(if tail_ends_with_user { 12 } else { 1 }),
        attachments: vec![],
    });
    if !tail_ends_with_user {
        messages.push(ProviderMessage::Assistant {
            content: "I am summarizing the next steps and open questions.".into(),
            tool_calls: vec![],
        });
    }
    LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: model_id.into(),
            manifest: EpochManifest {
                harness_config_hash: "a".repeat(64),
                tool_manifest_hash: "b".repeat(64),
            },
        },
        system_blocks: vec![
            "You are a coding agent working in the XYlitol repository.".into(),
            "Immutable workspace anchors: branch rewrite; path crates/xylitol-providers/src/compaction.rs".into(),
        ],
        messages,
        tools: vec![
            descriptor("read", SideEffectClass::ReadOnly),
            descriptor("edit", SideEffectClass::ProjectWrite),
            descriptor("bash", SideEffectClass::ExternalSideEffect),
        ],
        max_output_tokens: Some(4_096),
        temperature: None,
        provider_options: BTreeMap::from([
            ("reasoning_effort".into(), serde_json::json!("high")),
            (
                "openai".into(),
                serde_json::json!({"reasoning": {"effort": "high"}}),
            ),
        ]),
        immutable_prefix_messages: None,
    }
}

fn sample_input(prefix: LlmRequest) -> CompactionInput {
    CompactionInput {
        trigger: CompactionTrigger::AutoWindow,
        prefix_request: prefix,
        source_thread_id: "th_compact".into(),
        source_epoch_id: "ep_test".into(),
        source_seq_start: 1,
        source_seq_end: 42,
        instructions: Some("focus on pending validation work".into()),
        anchors_markdown:
            "- branch: rewrite\n- modified file: crates/xylitol-providers/src/compaction.rs\n"
                .into(),
        next_rehydration_markdown: String::new(),
        recent_turns: vec![
            RetainedUserTurn {
                ordinal: 0,
                user_seq: 5,
                closing_seq: Some(6),
                user: "turn 1 user question".into(),
                closing: "turn 1 assistant closing".into(),
            },
            RetainedUserTurn {
                ordinal: 1,
                user_seq: 9,
                closing_seq: Some(10),
                user: "turn 2 user question".into(),
                closing: "turn 2 assistant closing".into(),
            },
            RetainedUserTurn {
                ordinal: 2,
                user_seq: 13,
                closing_seq: Some(14),
                user: "turn 3 user question".into(),
                closing: "turn 3 assistant closing".into(),
            },
        ],
        context_window_tokens: 200_000,
    }
}

fn runtime(provider: Arc<dyn ModelProvider>) -> (CompactionRuntime, Arc<Mutex<Vec<LlmRequest>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let runtime = CompactionRuntime::new(provider).with_timeout(Duration::from_secs(1));
    (runtime, requests)
}

fn scripted(replies: Vec<Reply>) -> (Arc<dyn ModelProvider>, Arc<Mutex<Vec<LlmRequest>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider: Arc<dyn ModelProvider> = Arc::new(ScriptedProvider {
        requests: Arc::clone(&requests),
        replies: Mutex::new(replies.into()),
    });
    (provider, requests)
}

async fn compact_with_default_config(
    replies: Vec<Reply>,
    config: CompactionPolicyConfig,
    prefix: LlmRequest,
) -> Result<(CompactionOutput, Vec<LlmRequest>), CompactionError> {
    let (provider, requests) = scripted(replies);
    let (runtime, _) = runtime(provider);
    let plan = runtime
        .plan(
            CompactionTrigger::AutoWindow,
            &prefix.fingerprint.model_id,
            200_000,
            &config,
        )
        .await
        .expect("plan succeeds");
    let mut input = sample_input(prefix);
    input.trigger = plan.trigger;
    let output = runtime
        .compact(input, &plan, CancellationToken::new())
        .await?;
    let requests = requests.lock().unwrap().clone();
    Ok((output, requests))
}

#[tokio::test]
async fn summary_request_preserves_prefix_and_appends_only_compaction_tail() {
    let summary = "\
## Current progress
- Kept the newest user turns and closing messages.
## Immutable facts
- Keep exact paths and passing verification commands.
## Next steps
- Run the validation gate.";
    let prefix = prefix_request("model-test", false);
    let prefix_len = prefix.messages.len();
    let (output, requests) = compact_with_default_config(
        vec![Reply::Text(summary.into())],
        CompactionPolicyConfig::default(),
        prefix.clone(),
    )
    .await
    .expect("compaction succeeds");

    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.fingerprint, prefix.fingerprint);
    assert_eq!(request.system_blocks, prefix.system_blocks);
    assert_eq!(request.tools, prefix.tools);
    assert_eq!(request.provider_options, prefix.provider_options);
    assert_eq!(
        serde_json::to_value(&request.messages[..prefix_len]).unwrap(),
        serde_json::to_value(&prefix.messages[..]).unwrap()
    );
    assert_eq!(request.messages.len(), prefix_len + 1);
    assert_eq!(request.immutable_prefix_messages, Some(prefix_len));
    assert_eq!(
        request.max_output_tokens,
        Some(DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS)
    );
    assert_eq!(request.temperature, prefix.temperature);
    let ProviderMessage::User { content, .. } = &request.messages[prefix_len] else {
        panic!("tail compaction instruction must be a user message");
    };
    assert!(content.starts_with(COMPACTION_USER_INSTRUCTION));
    assert!(content.contains(COMPACTION_TOOL_UNAVAILABLE_NOTE));
    assert!(content.contains("focus on pending validation work"));
    assert!(content.contains("thread: th_compact"));
    assert!(content.contains("epoch: ep_test"));
    assert!(!content.contains("turn 1 user question"));
    assert!(!content.contains("Immutable workspace anchors: branch rewrite"));

    assert!(output.handoff_text.contains("<compacted-summary>"));
    assert!(output.handoff_text.contains(summary));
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
    assert!(output.handoff_text.contains("turn 1 user question"));
    assert!(output.handoff_text.contains("turn 3 assistant closing"));
    assert!(output.handoff_text.contains("thread_seq `1..=42`"));
    assert_eq!(output.retained_user_turns, 3);
    assert!(output.tokens_before_estimate >= MIN_SHRINK_PROOF_BEFORE_TOKENS);
    assert!(output.tokens_after_estimate < output.tokens_before_estimate);
    assert!(
        output.tokens_after_estimate > estimate_text_tokens(&output.handoff_text),
        "post-compaction estimate includes the retained tool catalog and request baseline"
    );
    assert!(output.ratio < 1.0);
    assert_eq!(output.usage.input_tokens, 1_000);
    assert_eq!(output.usage.output_tokens, 100);
    assert_eq!(output.usage.cache_read_tokens, 800);

    let audit = &output.audit;
    assert_eq!(audit.plugin_id, COMPACTION_POLICY_ID);
    assert_eq!(audit.plugin_version, COMPACTION_POLICY_VERSION);
    assert_eq!(audit.trigger, CompactionTrigger::AutoWindow);
    assert_eq!(audit.tool_policy, CompactionToolPolicy::DenyAll);
    assert!(audit.prefix_preserved);
    assert_eq!(audit.prefix_hash.len(), 64);
    assert_eq!(audit.config_hash.len(), 64);
    assert_eq!(audit.source_model_id, "model-test");
    assert_eq!(audit.model_id, "model-test");
    assert_eq!(audit.request.immutable_prefix_messages, Some(prefix_len));
    assert_eq!(audit.rounds.len(), 1);
    assert_eq!(audit.tool_calls_requested, 0);
    assert_eq!(audit.tool_calls_denied, 0);
    assert_eq!(audit.tool_calls_executed, 0);
    assert_eq!(audit.total_usage.cache_read_tokens, 800);
    assert_eq!(audit.response.tool_calls, 0);
    assert_eq!(
        audit.response.reasoning.as_deref(),
        Some("short hidden reasoning")
    );
    assert!(audit.shrink_proof);
    assert!(audit.shrink_proof_applicable);
    assert!(
        audit
            .guarantees
            .iter()
            .any(|entry| entry.contains("当前 [[ContextEpoch]] 保持不变"))
    );
    assert!(
        audit
            .guarantees
            .iter()
            .any(|entry| entry.contains("前缀保持不保证厂商一定命中缓存"))
    );

    let metadata = compaction_metadata(&output, Some("audit_cas"), "model-test");
    assert_eq!(metadata["plugin_id"], COMPACTION_POLICY_ID);
    assert_eq!(metadata["policy_id"], COMPACTION_POLICY_ID);
    assert_eq!(metadata["prefix_hash"], audit.prefix_hash);
    assert_eq!(metadata["config_hash"], audit.config_hash);
    assert_eq!(metadata["prefix_preserved"], true);
    assert_eq!(metadata["trigger"], "auto_window");
    assert_eq!(metadata["tokens_approximate"], true);
    assert_eq!(metadata["usage_exact"], true);
    assert_eq!(metadata["usage"]["input_tokens"], 1_000);
    assert_eq!(metadata["cache_read_tokens"], 800);
    assert_eq!(metadata["audit_cas_ref"], "audit_cas");
    assert_eq!(metadata["retained_user_turns"], 3);
    assert_eq!(metadata["tool_calls_denied"], 0);
}

#[tokio::test]
async fn default_gate_denies_all_tools_and_retries_with_structured_temporary_results() {
    let prefix = prefix_request("model-test", false);
    let prefix_len = prefix.messages.len();
    let calls = Arc::new(Mutex::new(Vec::<String>::new()));
    let runtime_calls = Arc::clone(&calls);
    let (provider, captured) = scripted(vec![
        Reply::Tools(vec![
            tool_call("tc_read", "read", "{\"path\":\"src/lib.rs\"}"),
            tool_call("tc_bash", "bash", "{\"cmd\":\"rm -rf tmp\"}"),
        ]),
        Reply::Text("## Summary\n- Kept the existing prefix and continued after refusal.".into()),
    ]);
    let mut compaction_runtime =
        CompactionRuntime::new(provider).with_timeout(Duration::from_secs(1));
    compaction_runtime = compaction_runtime.with_tool_runtime(Arc::new(RecordingToolRuntime {
        calls: Arc::clone(&runtime_calls),
        reply: "tool output should never execute under deny_all".into(),
    }));
    let plan = compaction_runtime
        .plan(
            CompactionTrigger::AutoWindow,
            "model-test",
            200_000,
            &CompactionPolicyConfig::default(),
        )
        .await
        .unwrap();
    let output = compaction_runtime
        .compact(
            sample_input(prefix.clone()),
            &plan,
            CancellationToken::new(),
        )
        .await
        .expect("denied tools are repaired and summary succeeds");

    assert!(
        runtime_calls.lock().unwrap().is_empty(),
        "deny_all must not invoke the tool runtime"
    );
    let requests = captured.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        serde_json::to_value(&requests[0].messages[..prefix_len]).unwrap(),
        serde_json::to_value(&prefix.messages[..]).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&requests[1].messages[..prefix_len]).unwrap(),
        serde_json::to_value(&prefix.messages[..]).unwrap()
    );
    assert_eq!(requests[0].immutable_prefix_messages, Some(prefix_len));
    assert_eq!(requests[1].immutable_prefix_messages, Some(prefix_len));
    assert_eq!(requests[1].messages.len(), prefix_len + 1 + 1 + 2);
    let ProviderMessage::Assistant { tool_calls, .. } = &requests[1].messages[prefix_len + 1]
    else {
        panic!("assistant tool call must be appended only to the temporary fork");
    };
    assert_eq!(tool_calls.len(), 2);
    for (index, expected_code) in ["tc_read", "tc_bash"].into_iter().enumerate() {
        let ProviderMessage::ToolResult {
            tool_call_id,
            is_error,
            content,
            ..
        } = &requests[1].messages[prefix_len + 2 + index]
        else {
            panic!("tool result must follow its assistant call");
        };
        assert_eq!(tool_call_id.as_str(), expected_code);
        assert!(*is_error);
        assert!(content.contains("compaction_mode_tool_unavailable"));
    }
    assert!(output.handoff_text.contains("Kept the existing prefix"));
    assert_eq!(output.audit.tool_calls_requested, 2);
    assert_eq!(output.audit.tool_calls_denied, 2);
    assert_eq!(output.audit.tool_calls_executed, 0);
    assert_eq!(output.audit.tool_rounds, 1);
    assert_eq!(output.audit.rounds.len(), 2);
    assert_eq!(output.audit.rounds[0].tool_decisions.len(), 2);
    assert_eq!(
        output.audit.rounds[0].tool_decisions[0].decision,
        "denied_by_policy"
    );
    assert_eq!(
        output.audit.rounds[0].tool_decisions[1].side_effect,
        Some(SideEffectClass::ExternalSideEffect)
    );
    assert_eq!(
        output.audit.response.assistant_text,
        "## Summary\n- Kept the existing prefix and continued after refusal."
    );
    assert_eq!(output.usage.input_tokens, 2_000);
    assert_eq!(output.usage.output_tokens, 200);
    assert_eq!(output.usage.cache_read_tokens, 1_600);
    assert_eq!(output.audit.total_usage.cache_write_tokens, 100);
}

struct RecordingToolRuntime {
    calls: Arc<Mutex<Vec<String>>>,
    reply: String,
}

#[async_trait]
impl CompactionToolRuntime for RecordingToolRuntime {
    async fn execute(
        &self,
        _thread_id: &str,
        _tool_call_id: &str,
        wire_name: &str,
        arguments_json: &str,
        _cancel: CancellationToken,
    ) -> Result<CompactionToolOutput, CompactionError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("{wire_name}:{arguments_json}"));
        Ok(CompactionToolOutput {
            is_error: false,
            content: self.reply.clone(),
            exit_code: Some(0),
            executed: true,
        })
    }
}

#[tokio::test]
async fn tool_loop_is_bounded_and_failure_keeps_epoch_semantics() {
    let (provider, requests) = scripted(vec![
        Reply::Tools(vec![tool_call("tc_1", "read", "{}")]),
        Reply::Tools(vec![tool_call("tc_2", "read", "{}")]),
        Reply::Tools(vec![tool_call("tc_3", "read", "{}")]),
    ]);
    let (compaction_runtime, _) = runtime(provider);
    let config = CompactionPolicyConfig {
        max_tool_rounds: 1,
        max_tool_calls: 4,
        ..CompactionPolicyConfig::default()
    };
    let plan = compaction_runtime
        .plan(
            CompactionTrigger::AutoWindow,
            "model-test",
            200_000,
            &config,
        )
        .await
        .unwrap();
    let error = compaction_runtime
        .compact(
            sample_input(prefix_request("model-test", false)),
            &plan,
            CancellationToken::new(),
        )
        .await
        .expect_err("second tool-call round exceeds the configured loop cap");
    assert!(matches!(error, CompactionError::ToolLoopExceeded { .. }));
    assert_eq!(error.code(), "compaction_tool_loop_exceeded");
    assert!(error.retryable());
    assert_eq!(requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn quiet_tool_policy_omits_tail_tool_note_but_harness_still_denies() {
    let (provider, requests) = scripted(vec![
        Reply::Tools(vec![tool_call("tc_read", "read", "{}")]),
        Reply::Text("## Summary after quiet refusal".into()),
    ]);
    let (compaction_runtime, _) = runtime(provider);
    let config = CompactionPolicyConfig {
        include_tool_unavailable_note: false,
        ..CompactionPolicyConfig::default()
    };
    let plan = compaction_runtime
        .plan(CompactionTrigger::Manual, "model-test", 200_000, &config)
        .await
        .unwrap();
    let mut input = sample_input(prefix_request("model-test", false));
    input.trigger = CompactionTrigger::Manual;
    let output = compaction_runtime
        .compact(input, &plan, CancellationToken::new())
        .await
        .unwrap();
    let prefix_len = {
        let prefix = prefix_request("model-test", false);
        prefix.messages.len()
    };
    let requests = requests.lock().unwrap();
    let ProviderMessage::User { content, .. } = &requests[0].messages[prefix_len] else {
        panic!("tail is user message");
    };
    assert!(!content.contains("Compaction mode tool policy"));
    assert!(!content.contains("Do not call tools"));
    assert!(!content.contains(COMPACTION_TOOL_UNAVAILABLE_NOTE));
    assert_eq!(output.audit.tool_calls_denied, 1);
    assert_eq!(
        output.audit.rounds[0].tool_decisions[0].decision,
        "denied_by_policy"
    );
}

#[tokio::test]
async fn read_only_allowlist_executes_only_listed_read_only_tools_ephemerally() {
    let (provider, requests) = scripted(vec![
        Reply::Tools(vec![
            tool_call("tc_read", "read", "{\"path\":\"src/lib.rs\"}"),
            tool_call("tc_edit", "edit", "{\"path\":\"src/lib.rs\"}"),
            tool_call("tc_bash", "bash", "{\"cmd\":\"ls\"}"),
        ]),
        Reply::Text("## Summary after an ephemeral read".into()),
    ]);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let tool_runtime = Arc::new(RecordingToolRuntime {
        calls: Arc::clone(&calls),
        reply: "ephemeral read body".into(),
    });
    let compaction_runtime = CompactionRuntime::new(provider)
        .with_timeout(Duration::from_secs(1))
        .with_tool_runtime(tool_runtime);
    let config = CompactionPolicyConfig {
        tool_policy: CompactionToolPolicy::ReadOnlyAllowlist {
            wire_names: vec!["read".into()],
        },
        ..CompactionPolicyConfig::default()
    };
    let plan = compaction_runtime
        .plan(
            CompactionTrigger::AutoWindow,
            "model-test",
            200_000,
            &config,
        )
        .await
        .unwrap();
    let output = compaction_runtime
        .compact(
            sample_input(prefix_request("model-test", false)),
            &plan,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &["read:{\"path\":\"src/lib.rs\"}".to_owned()]
    );
    let requests = requests.lock().unwrap();
    let prefix_len = prefix_request("model-test", false).messages.len();
    let ProviderMessage::ToolResult {
        wire_name,
        is_error,
        content,
        ..
    } = &requests[1].messages[prefix_len + 2]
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
    } = &requests[1].messages[prefix_len + 3]
    else {
        panic!("second result is edit");
    };
    assert_eq!(wire_name, "edit");
    assert!(*is_error);
    assert!(content.contains("compaction_mode_tool_unavailable"));
    assert_eq!(output.audit.tool_calls_requested, 3);
    assert_eq!(output.audit.tool_calls_executed, 1);
    assert_eq!(output.audit.tool_calls_denied, 2);
    let decisions = &output.audit.rounds[0].tool_decisions;
    assert_eq!(decisions[0].decision, "executed");
    assert_eq!(decisions[1].decision, "denied_by_policy");
    assert_eq!(decisions[2].decision, "denied_by_policy");
}

#[tokio::test]
async fn read_only_allowlist_without_runtime_denies_instead_of_executing() {
    let (provider, _) = scripted(vec![
        Reply::Tools(vec![tool_call("tc_read", "read", "{}")]),
        Reply::Text("## Summary".into()),
    ]);
    let (compaction_runtime, _) = runtime(provider);
    let config = CompactionPolicyConfig {
        tool_policy: CompactionToolPolicy::ReadOnly,
        ..CompactionPolicyConfig::default()
    };
    let plan = compaction_runtime
        .plan(
            CompactionTrigger::AutoWindow,
            "model-test",
            200_000,
            &config,
        )
        .await
        .unwrap();
    let output = compaction_runtime
        .compact(
            sample_input(prefix_request("model-test", false)),
            &plan,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(output.audit.tool_calls_executed, 0);
    assert_eq!(output.audit.tool_calls_denied, 1);
    assert_eq!(
        output.audit.rounds[0].tool_decisions[0].decision,
        "denied_by_runtime"
    );
    assert_eq!(
        output.audit.rounds[0].tool_decisions[0].code.as_deref(),
        Some("compaction_tool_runtime_unavailable")
    );
}

#[derive(Default)]
struct ReviewPolicy {
    retried: AtomicBool,
    committed: AtomicUsize,
}

#[async_trait]
impl CompactionPolicy for ReviewPolicy {
    fn plugin_id(&self) -> &str {
        "test.compaction.review"
    }

    fn plugin_version(&self) -> &str {
        "7"
    }

    async fn plan(
        &self,
        context: &CompactionPlanningContext,
    ) -> Result<CompactionPlan, CompactionError> {
        let mut plan = PrefixForkPolicy.plan(context).await?;
        plan.policy_id = self.plugin_id().to_owned();
        plan.policy_version = self.plugin_version().to_owned();
        plan.instruction = "Custom compaction instruction from a declarative plugin.".into();
        Ok(plan)
    }

    async fn advise_tool_call(
        &self,
        _plan: &CompactionPlan,
        call: &ProviderToolCall,
        _descriptor: Option<&ToolDescriptor>,
    ) -> Result<CompactionToolAdvice, CompactionError> {
        if call.wire_name == "read" {
            Ok(CompactionToolAdvice::Deny)
        } else {
            Ok(CompactionToolAdvice::Harness)
        }
    }

    async fn review_result(
        &self,
        _plan: &CompactionPlan,
        summary: &str,
        _handoff: &str,
    ) -> Result<CompactionReview, CompactionError> {
        if summary.contains("first draft") && !self.retried.swap(true, Ordering::SeqCst) {
            return Ok(CompactionReview::Retry(
                "include the exact validation command".into(),
            ));
        }
        Ok(CompactionReview::Accept)
    }

    async fn on_accept(&self, _plan: &CompactionPlan, audit: &CompactionAudit) {
        assert_eq!(audit.plugin_id, "test.compaction.review");
        assert!(audit.review_retries <= 1);
        self.committed.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn declarative_policy_plugin_can_plan_advise_review_and_observe_commit() {
    let (provider, requests) = scripted(vec![
        Reply::Tools(vec![tool_call("tc_read", "read", "{}")]),
        Reply::Text("first draft summary".into()),
        Reply::Text("corrected summary with validation command".into()),
    ]);
    let policy = Arc::new(ReviewPolicy::default());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let compaction_runtime = CompactionRuntime::with_policy(provider, policy.clone())
        .with_timeout(Duration::from_secs(1))
        .with_tool_runtime(Arc::new(RecordingToolRuntime {
            calls: Arc::clone(&calls),
            reply: "read body".into(),
        }));
    let config = CompactionPolicyConfig {
        tool_policy: CompactionToolPolicy::ReadOnly,
        ..CompactionPolicyConfig::default()
    };
    let plan = compaction_runtime
        .plan(CompactionTrigger::Manual, "model-test", 200_000, &config)
        .await
        .unwrap();
    assert_eq!(plan.policy_id, "test.compaction.review");
    assert_eq!(plan.policy_version, "7");
    let mut input = sample_input(prefix_request("model-test", false));
    input.trigger = CompactionTrigger::Manual;
    let output = compaction_runtime
        .compact(input, &plan, CancellationToken::new())
        .await
        .unwrap();

    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(output.audit.tool_calls_executed, 0);
    assert_eq!(output.audit.tool_calls_denied, 1);
    assert_eq!(
        output.audit.rounds[0].tool_decisions[0].decision,
        "denied_by_policy_plugin"
    );
    assert_eq!(output.audit.review_retries, 1);
    assert_eq!(output.audit.rounds.len(), 3);
    assert_eq!(
        output.audit.rounds[1].review.as_ref().unwrap().decision,
        "retry"
    );
    assert_eq!(
        output.audit.rounds[2].review.as_ref().unwrap().decision,
        "accept"
    );
    assert_eq!(
        output.summary_text,
        "corrected summary with validation command"
    );
    assert_eq!(output.audit.plugin_id, "test.compaction.review");
    assert_eq!(output.audit.plugin_version, "7");
    assert_eq!(policy.committed.load(Ordering::SeqCst), 1);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let prefix_len = prefix_request("model-test", false).messages.len();
    assert!(matches!(
        &requests[0].messages[prefix_len],
        ProviderMessage::User { content, .. } if content.starts_with("Custom compaction instruction")
    ));
    assert!(matches!(
        &requests[2].messages[prefix_len + 4],
        ProviderMessage::User { content, .. } if content.contains("revision")
    ));
}

#[tokio::test]
async fn summary_model_override_is_reported_as_not_prefix_preserving() {
    let (provider, requests) =
        scripted(vec![Reply::Text("## Summary with a separate model".into())]);
    let (compaction_runtime, _) = runtime(provider);
    let config = CompactionPolicyConfig {
        summary_model: Some("summary-model".into()),
        ..CompactionPolicyConfig::default()
    };
    let plan = compaction_runtime
        .plan(CompactionTrigger::Manual, "model-test", 200_000, &config)
        .await
        .unwrap();
    let mut input = sample_input(prefix_request("model-test", false));
    input.trigger = CompactionTrigger::Manual;
    let output = compaction_runtime
        .compact(input, &plan, CancellationToken::new())
        .await
        .unwrap();
    let request = &requests.lock().unwrap()[0];
    assert_eq!(request.fingerprint.model_id, "summary-model");
    assert_eq!(
        request.system_blocks[0],
        "You are a coding agent working in the XYlitol repository."
    );
    assert!(request.tools.iter().any(|tool| tool.wire_name == "read"));
    assert!(request.immutable_prefix_messages.is_some());
    assert!(!output.audit.prefix_preserved);
    assert_eq!(output.audit.source_model_id, "model-test");
    assert_eq!(output.audit.model_id, "summary-model");
}

#[tokio::test]
async fn failures_are_typed_retryable_and_do_not_produce_a_handoff() {
    let prefix = prefix_request("model-test", false);

    let cases = vec![
        (
            vec![Reply::Fatal("missing API key for provider `mock`".into())],
            "compaction_missing_access",
        ),
        (
            vec![Reply::Transient("429 rate limited".into())],
            "compaction_provider_error",
        ),
        (vec![Reply::Empty], "compaction_empty_summary"),
        (vec![Reply::Cancelled], "compaction_cancelled"),
        (
            vec![Reply::Text("short summary".into())],
            "compaction_summary_too_large",
        ),
        (vec![Reply::HugeSummary], "compaction_not_shrinking"),
    ];
    for (replies, expected_code) in cases {
        let context_window = if expected_code == "compaction_summary_too_large" {
            1_024
        } else {
            200_000
        };
        let config = CompactionPolicyConfig::default();
        let (provider, _) = scripted(replies);
        let compaction_runtime =
            CompactionRuntime::new(provider).with_timeout(Duration::from_secs(1));
        let plan = compaction_runtime
            .plan(
                CompactionTrigger::AutoWindow,
                "model-test",
                context_window,
                &config,
            )
            .await
            .unwrap();
        let mut input = sample_input(prefix.clone());
        input.context_window_tokens = context_window;
        let error = compaction_runtime
            .compact(input, &plan, CancellationToken::new())
            .await
            .expect_err("failure should not return a handoff");
        assert_eq!(error.code(), expected_code, "unexpected error: {error}");
        assert_eq!(error.retryable(), expected_code != "compaction_cancelled");
        if expected_code != "compaction_cancelled" {
            assert!(error.to_string().contains("current epoch kept"));
        }
    }
}

#[tokio::test]
async fn empty_source_and_retain_turn_configuration_are_enforced() {
    let (provider, requests) = scripted(vec![Reply::Text("unused".into())]);
    let (compaction_runtime, _) = runtime(provider);
    let plan = compaction_runtime
        .plan(
            CompactionTrigger::Manual,
            "model-test",
            200_000,
            &CompactionPolicyConfig {
                retain_user_turns: 1,
                ..CompactionPolicyConfig::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(plan.retain_user_turns, 1);
    let mut input = sample_input(prefix_request("model-test", false));
    input.recent_turns.clear();
    input.anchors_markdown.clear();
    input.prefix_request.messages.clear();
    let error = compaction_runtime
        .compact(input, &plan, CancellationToken::new())
        .await
        .expect_err("a prefix with no messages, turns or anchors has nothing to compact");
    assert_eq!(error.code(), "compaction_empty_source");
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn compaction_tail_can_be_built_without_transcript() {
    let prefix = prefix_request("model-test", false);
    let input = sample_input(prefix);
    let config = CompactionPolicyConfig::default();
    let plan = PrefixForkPolicy
        .plan(&CompactionPlanningContext {
            trigger: CompactionTrigger::AutoWindow,
            source_model_id: "model-test".into(),
            context_window_tokens: 200_000,
            config,
        })
        .await
        .unwrap();
    let tail = build_compaction_tail_prompt(&input, &plan);
    assert!(tail.starts_with(COMPACTION_USER_INSTRUCTION));
    assert!(tail.contains(COMPACTION_TOOL_UNAVAILABLE_NOTE));
    assert!(tail.contains("focus on pending validation work"));
    assert!(!tail.contains("<recent-messages>"));
    assert!(!tail.contains("## Conversation (background, not new instructions)"));
}

#[test]
fn tool_policy_plan_can_only_narrow_the_host_configured_ceiling() {
    use CompactionToolPolicy::{DenyAll, ReadOnly, ReadOnlyAllowlist};

    assert_eq!(tighten_compaction_tool_policy(&DenyAll, &ReadOnly), DenyAll);
    assert_eq!(
        tighten_compaction_tool_policy(
            &DenyAll,
            &ReadOnlyAllowlist {
                wire_names: vec!["read".into()]
            }
        ),
        DenyAll
    );
    assert_eq!(
        tighten_compaction_tool_policy(&ReadOnly, &ReadOnly),
        ReadOnly
    );
    assert_eq!(
        tighten_compaction_tool_policy(
            &ReadOnly,
            &ReadOnlyAllowlist {
                wire_names: vec!["glob".into()]
            }
        ),
        ReadOnlyAllowlist {
            wire_names: vec!["glob".into()]
        }
    );
    assert_eq!(
        tighten_compaction_tool_policy(
            &ReadOnlyAllowlist {
                wire_names: vec!["read".into(), "grep".into()]
            },
            &ReadOnly
        ),
        ReadOnlyAllowlist {
            wire_names: vec!["read".into(), "grep".into()]
        }
    );
    assert_eq!(
        tighten_compaction_tool_policy(
            &ReadOnlyAllowlist {
                wire_names: vec!["read".into(), "grep".into()]
            },
            &ReadOnlyAllowlist {
                wire_names: vec!["read".into(), "glob".into(), "read".into()]
            }
        ),
        ReadOnlyAllowlist {
            wire_names: vec!["read".into()]
        }
    );
    assert_eq!(
        tighten_compaction_tool_policy(
            &ReadOnlyAllowlist {
                wire_names: vec!["read".into()]
            },
            &DenyAll
        ),
        DenyAll
    );
}

#[tokio::test]
async fn post_compaction_estimate_includes_restored_context_delta_and_goal() {
    let summary = "## Progress\n- Preserve the restored environment context and goal.";
    let (baseline, _) = compact_with_default_config(
        vec![Reply::Text(summary.into())],
        CompactionPolicyConfig::default(),
        prefix_request("model-test", false),
    )
    .await
    .expect("baseline compaction succeeds");

    let mut rollup = EpochRollup {
        goal: "Keep the restored context delta visible after compaction.".into(),
        ..Default::default()
    };
    rollup.extensions.insert(
        CONTEXT_DELTA_SNAPSHOT_KEY.into(),
        serde_json::json!([
            {"key": "workspace", "rendered_text": "branch rewrite; modified crates/xylitol-providers/src/compaction_runtime.rs"},
            {"key": "validation", "rendered_text": "cargo test -p xylitol-providers --test compaction_policy_tdd"}
        ]),
    );
    let rehydration = render_compacted_rehydration_context(&rollup);
    assert!(rehydration.starts_with("## Restored Environment Context\n"));
    assert!(rehydration.contains("[context.delta:workspace]"));
    assert!(
        rehydration.contains("Goal: Keep the restored context delta visible after compaction.")
    );

    let (provider, _) = scripted(vec![Reply::Text(summary.into())]);
    let (runtime, _) = runtime(provider);
    let prefix = prefix_request("model-test", false);
    let plan = runtime
        .plan(
            CompactionTrigger::AutoWindow,
            &prefix.fingerprint.model_id,
            200_000,
            &CompactionPolicyConfig::default(),
        )
        .await
        .expect("plan succeeds");
    let mut input = sample_input(prefix);
    input.next_rehydration_markdown = rehydration.clone();
    let with_rehydration = runtime
        .compact(input, &plan, CancellationToken::new())
        .await
        .expect("compaction with restored context succeeds");
    assert_eq!(with_rehydration.handoff_text, baseline.handoff_text);
    assert!(
        with_rehydration.tokens_after_estimate > baseline.tokens_after_estimate,
        "post-compaction estimate must count restored context delta and goal for a {}-char rehydration block",
        rehydration.chars().count()
    );
}
