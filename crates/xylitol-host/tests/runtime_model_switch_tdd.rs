//! 集成测试：薄 RPC、双轨模型切换、按线程 `run_code` `.d.ts`、`$skill` 渐进披露与重启恢复。

use async_trait::async_trait;
use serde::de::DeserializeOwned;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::ManualClock;
use xylitol_host::sensors::{
    ContextDeltaEnvelope, ContextSensor, SKILL_INDEX_EXT_TYPE, SKILL_INDEX_KEY,
    SKILL_INDEX_MAX_BYTES, SKILL_TRIGGER_EXT_TYPE, SensorContext, SkillIndexSensor,
};
use xylitol_host::*;
use xylitol_providers::{COMPACTION_POLICY_ID, COMPACTION_POLICY_VERSION, ModelCatalog};
use xylitol_sdk::*;

struct FixedProvider {
    responses: Mutex<VecDeque<LlmResponse>>,
}

impl FixedProvider {
    fn new(responses: Vec<LlmResponse>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
        }
    }
}

#[async_trait]
impl ModelProvider for FixedProvider {
    fn provider_id(&self) -> &str {
        "fixed"
    }

    async fn complete(
        &self,
        _req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        Ok(self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(LlmResponse {
                model_id: "fixed-m".into(),
                assistant_text: "ok".into(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            }))
    }
}

fn providers_yaml(include_model_x: bool) -> String {
    let extra_model = if include_model_x {
        "  model-x:\n    provider: mock\n    profile: neutral\n    context_window: 32768\n"
    } else {
        ""
    };
    format!(
        r#"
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
  limited:
    context_mode: neutral
    tools:
      exclude: [plugin_list]

models:
  model-a:
    provider: mock
    profile: neutral
    context_window: 32768
  model-b:
    provider: mock
    profile: limited
    context_window: 32768
  model-c:
    provider: mock
    profile: neutral
    context_window: 32768
{extra_model}"#
    )
}

async fn boot_runtime(data_dir: PathBuf, yaml: &str) -> Arc<HostRuntime> {
    boot_runtime_with_provider(data_dir, yaml, Arc::new(FixedProvider::new(Vec::new()))).await
}

async fn boot_runtime_with_provider(
    data_dir: PathBuf,
    yaml: &str,
    provider: Arc<dyn ModelProvider>,
) -> Arc<HostRuntime> {
    let mut cfg = HostConfig::new(data_dir);
    cfg.configure_providers_yaml(yaml, None, Arc::new(ModelCatalog::builtin()), |_| {
        Some("sk-test".into())
    })
    .expect("configure providers");
    cfg.extensions.provider = Some(provider);
    cfg.extensions.clock = Some(Arc::new(ManualClock::new(1_700_000_000_000)));
    Arc::new(HostRuntime::boot(cfg).await.expect("boot host"))
}

#[tokio::test]
async fn manual_compact_uses_model_summary_and_retries_after_provider_failure() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let provider = Arc::new(ToggleCompactionProvider {
        fail: AtomicBool::new(true),
    });
    let runtime = boot_runtime_with_provider(
        dir.path().join("data"),
        &providers_yaml(false),
        Arc::clone(&provider) as Arc<dyn ModelProvider>,
    )
    .await;
    let created =
        create_thread_with_model(&runtime, &project, None, None, Some("compact goal")).await;
    let thread_id = created.thread.thread_id.clone();
    let epoch_id = created
        .active_epoch
        .as_ref()
        .expect("new thread has active epoch")
        .epoch_id
        .clone();
    append_fact(
        &runtime,
        &thread_id,
        Fact::UserInputAccepted {
            content: PayloadOrCas::try_inline("please summarize this turn").unwrap(),
            attachments: vec![],
            source: "test".into(),
        },
    )
    .await;
    append_fact(
        &runtime,
        &thread_id,
        Fact::LlmCallCommitted {
            step_index: 1,
            epoch_id,
            model_id: "model-a".into(),
            assistant_text: PayloadOrCas::try_inline("completed first step").unwrap(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
    )
    .await;
    let before = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .expect("active epoch before failing compact");

    let failed = rpc(
        &runtime,
        HostRequest::CompactEpoch {
            thread_id: thread_id.clone(),
            instructions: Some("keep the important bits".into()),
        },
    )
    .await;
    let error = error_message(failed, "failing manual compact");
    assert!(
        error.contains("compaction_missing_access"),
        "missing access error should be typed: {error}"
    );
    assert!(error.contains("current epoch kept"));
    let unchanged = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .expect("active epoch after failing compact");
    assert_eq!(unchanged.epoch_id, before.epoch_id);
    assert_eq!(unchanged.start_seq, before.start_seq);

    provider.fail.store(false, Ordering::Relaxed);
    let compacted: CompactEpochResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::CompactEpoch {
                thread_id: thread_id.clone(),
                instructions: Some("keep the important bits".into()),
            },
        )
        .await,
        "retry manual compact",
    );
    assert_eq!(compacted.closed_epoch_id, before.epoch_id);
    assert_ne!(compacted.new_epoch_id, before.epoch_id);
    assert!(compacted.tokens_approximate);
    assert!(compacted.ratio > 0.0);
    assert_eq!(compacted.retained_user_turns, 1);
    assert_eq!(compacted.summary_preview, "summary after retry");
    assert_eq!(compacted.usage.input_tokens, 611);
    assert_eq!(compacted.usage.output_tokens, 42);
    assert_eq!(compacted.plugin_id, COMPACTION_POLICY_ID);
    assert_eq!(compacted.plugin_version, COMPACTION_POLICY_VERSION);
    let audit_ref = compacted
        .audit_cas_ref
        .clone()
        .expect("compaction audit cas ref");
    let handoff_ref = compacted
        .handoff_cas_ref
        .clone()
        .expect("compaction handoff cas ref");

    let after = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .expect("active epoch after retry compact");
    assert_eq!(after.epoch_id, compacted.new_epoch_id);
    assert_eq!(
        after.handoff_cas_hash.as_deref(),
        Some(handoff_ref.as_str())
    );
    let metadata = after
        .rollup
        .extensions
        .get("xylitol.compaction")
        .expect("compaction metadata in rollup extensions");
    assert_eq!(metadata["tokens_approximate"], true);
    assert_eq!(metadata["usage_exact"], true);
    assert_eq!(metadata["usage"]["input_tokens"], 611);
    assert_eq!(metadata["retained_user_turns"], 1);
    assert_eq!(metadata["audit_cas_ref"], audit_ref.as_str());
    assert_eq!(metadata["policy_id"], COMPACTION_POLICY_ID);
    assert_eq!(metadata["prefix_preserved"], true);
    assert_eq!(metadata["prefix_hash"].as_str().map(str::len), Some(64));

    let handoff = runtime
        .engine()
        .cas()
        .get_bytes(&handoff_ref)
        .await
        .unwrap()
        .expect("handoff stored in cas");
    let handoff = String::from_utf8_lossy(&handoff);
    assert!(handoff.contains("<compacted-summary>"));
    assert!(handoff.contains("summary after retry"));
    assert!(handoff.contains("## Immutable workspace anchors"));
    assert!(handoff.contains("<recent-messages>"));
    assert!(handoff.contains("please summarize this turn"));
    assert!(handoff.contains("completed first step"));

    let audit_bytes = runtime
        .engine()
        .cas()
        .get_bytes(&audit_ref)
        .await
        .unwrap()
        .expect("audit stored in cas");
    let audit: serde_json::Value = serde_json::from_slice(&audit_bytes).unwrap();
    assert_eq!(audit["response"]["usage"]["input_tokens"], 611);
    assert_eq!(audit["response"]["assistant_text"], "summary after retry");
    assert!(
        audit["request"]["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty()),
        "compaction fork must keep the tool catalog registered"
    );
    let request_messages = audit["request"]["messages"]
        .as_array()
        .expect("audit request messages");
    assert_eq!(
        audit["request"]["immutable_prefix_messages"].as_u64(),
        Some((request_messages.len() - 1) as u64),
        "all but the appended compaction tail are the immutable prefix"
    );
    assert_eq!(audit["plugin_id"], COMPACTION_POLICY_ID);
    assert_eq!(audit["plugin_version"], COMPACTION_POLICY_VERSION);
    assert_eq!(audit["trigger"], "manual");
    assert_eq!(audit["tool_policy"]["mode"], "deny_all");
    assert_eq!(audit["prefix_preserved"], true);
    assert_eq!(audit["tool_calls_requested"], 0);
    assert_eq!(audit["tool_calls_denied"], 0);
    assert_eq!(audit["tool_calls_executed"], 0);
    assert!(
        audit["guarantees"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry.as_str().unwrap_or("").contains("可安全重试"))
    );
    assert_eq!(audit["retained_user_turns"], 1);
    runtime.shutdown().await.expect("shutdown");
}

struct ToggleCompactionProvider {
    fail: AtomicBool,
}

#[tokio::test]
async fn render_mermaid_rpc_returns_unicode_lines_and_svg() {
    let dir = TempDir::new().unwrap();
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;
    let rendered: serde_json::Value = decode_ok(
        rpc(
            &runtime,
            HostRequest::RenderMermaid {
                source: "flowchart LR\n  A[请求入口] --> B[模型路由]".into(),
                width: 80,
                channel: None,
            },
        )
        .await,
        "render mermaid",
    );
    let lines = rendered["lines"].as_array().expect("Unicode lines");
    assert!(!lines.is_empty());
    let joined = lines
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(joined.contains("请求入口"));
    assert!(
        rendered["svg"]
            .as_str()
            .is_some_and(|svg| svg.contains("<svg")),
        "Web/GUI receives scalable SVG"
    );
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn paged_utf8_cas_read_preserves_multibyte_characters() {
    let dir = TempDir::new().unwrap();
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;
    let original = "压缩审计中文字符".repeat(8_000);
    let blob = runtime
        .engine()
        .cas()
        .put_bytes(original.as_bytes(), "text/plain")
        .await
        .expect("put utf8 blob");
    let mut offset = 0u64;
    let mut assembled = String::new();
    loop {
        let page: ReadCasBlobResponse = decode_ok(
            rpc(
                &runtime,
                HostRequest::ReadCasBlob {
                    blake3: blob.blake3.clone(),
                    thread_id: None,
                    offset: Some(offset),
                    tail_bytes: None,
                    max_bytes: None,
                },
            )
            .await,
            "read utf8 page",
        );
        assert!(
            page.is_utf8,
            "page boundary must stay on a UTF-8 character boundary"
        );
        assembled.push_str(&page.content);
        offset = page.offset + page.content.len() as u64;
        if !page.truncated {
            break;
        }
    }
    assert_eq!(assembled, original);
    runtime.shutdown().await.expect("shutdown");
}

#[async_trait]
impl ModelProvider for ToggleCompactionProvider {
    fn provider_id(&self) -> &str {
        "toggle_compaction"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        if self.fail.load(Ordering::Relaxed) {
            return Err(ProviderError::Fatal(
                "missing API key for provider `mock`".into(),
            ));
        }
        Ok(LlmResponse {
            model_id: req.fingerprint.model_id,
            assistant_text: "summary after retry".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage {
                input_tokens: 611,
                output_tokens: 42,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                cost_micros: 17,
            },
            finish_reason: FinishReason::Stop,
        })
    }
}

fn admin() -> Principal {
    Principal::local_admin()
}

fn principal(role: PrincipalRole, scope: PrincipalScope) -> Principal {
    Principal {
        actor_id: "tester".into(),
        role,
        scope,
        invite_id: None,
    }
}

async fn rpc_as(
    runtime: &Arc<HostRuntime>,
    principal: &Principal,
    request: HostRequest,
) -> HostFrame {
    HostDispatcher::new(Arc::clone(runtime))
        .handle_rpc_as(
            HostRequestEnvelope {
                request_id: "test_req".into(),
                request,
            },
            principal,
        )
        .await
}

async fn rpc(runtime: &Arc<HostRuntime>, request: HostRequest) -> HostFrame {
    let principal = admin();
    rpc_as(runtime, &principal, request).await
}

fn decode_ok<T: DeserializeOwned>(frame: HostFrame, context: &str) -> T {
    match frame {
        HostFrame::Response {
            ok: true,
            result: Some(value),
            ..
        } => serde_json::from_value(value)
            .unwrap_or_else(|err| panic!("{context}: decode failed: {err}")),
        other => panic!("{context}: expected ok response, got {other:?}"),
    }
}

fn error_message(frame: HostFrame, context: &str) -> String {
    match frame {
        HostFrame::Response {
            ok: false, error, ..
        } => error.unwrap_or_else(|| format!("{context}: missing error text")),
        other => panic!("{context}: expected error response, got {other:?}"),
    }
}

async fn create_thread_with_model(
    runtime: &Arc<HostRuntime>,
    project_root: &Path,
    model_id: Option<&str>,
    profile_name: Option<&str>,
    initial_goal: Option<&str>,
) -> AttachThreadResponse {
    decode_ok(
        rpc(
            runtime,
            HostRequest::CreateThread {
                project_root: project_root.to_path_buf(),
                worktree_path: None,
                session_id: None,
                parent_thread_id: None,
                fork_at_seq: None,
                title: Some("runtime switch".into()),
                initial_goal: initial_goal.map(ToOwned::to_owned),
                model_id: model_id.map(ToOwned::to_owned),
                profile_name: profile_name.map(ToOwned::to_owned),
            },
        )
        .await,
        "create thread",
    )
}

async fn append_fact(runtime: &Arc<HostRuntime>, thread_id: &ThreadId, payload: Fact) {
    let engine = runtime.engine();
    let thread = engine
        .store()
        .get_thread(thread_id)
        .await
        .expect("get thread")
        .expect("thread exists");
    let next_seq = thread.head_thread_seq + 1;
    engine
        .commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: thread.head_thread_seq,
            fact_id: FactId::from(format!("f_test_{next_seq}")),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from(format!("corr_test_{next_seq}")),
            idempotency_key: None,
            created_at_ms: 1_700_000_000_000 + next_seq as i64,
            payload,
        })
        .await
        .expect("append fact");
}

fn skill_file(dir: &Path, name: &str, description: &str, body: &str) -> PathBuf {
    let skill_dir = dir.join(name);
    fs::create_dir_all(&skill_dir).expect("create skill dir");
    let path = skill_dir.join("SKILL.md");
    fs::write(
        &path,
        format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n"),
    )
    .expect("write skill");
    path
}

fn thread_projection(root: &Path, thread_id: &str) -> ThreadProjection {
    ThreadProjection {
        thread_id: ThreadId::from(thread_id),
        session_id: None,
        project_root: root.to_path_buf(),
        worktree_path: None,
        parent_thread_id: None,
        fork_at_seq: None,
        status: ThreadStatus::Idle,
        head_thread_seq: 1,
        active_epoch_id: None,
        active_correlation_id: None,
        last_checkpoint_id: None,
        total_input_tokens: 0,
        total_output_tokens: 0,
        total_cached_tokens: 0,
        total_cost_micros: 0,
        consecutive_failures: 0,
        title: None,
        created_at_ms: 1_000,
        updated_at_ms: 1_000,
    }
}

fn context_fact(seq: u64, envelope: &ContextDeltaEnvelope) -> FactEnvelope {
    let ext_type = envelope
        .meta
        .as_ref()
        .and_then(|meta| meta.get("ext_type"))
        .and_then(|value| value.as_str())
        .unwrap_or("skill_index")
        .to_owned();
    FactEnvelope {
        global_seq: seq,
        thread_id: ThreadId::from("th_skill"),
        thread_seq: seq,
        fact_id: FactId::from(format!("f_skill_{seq}")),
        fact_type: "extension.fact".into(),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from("corr_skill"),
        idempotency_key: None,
        created_at_ms: 1_000 + seq as i64,
        payload: Fact::ExtensionFact {
            namespace: "context.delta".into(),
            ext_type,
            critical: false,
            cas_refs: vec![],
            data: serde_json::to_value(envelope).expect("serialize envelope"),
        },
    }
}

#[tokio::test]
async fn thin_rpcs_cover_threads_models_files_skills_and_cas() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("src/lib.rs"), "pub fn demo() {}\n").unwrap();
    fs::write(project.join("notes.txt"), "hello\n").unwrap();
    skill_file(
        &project.join(".xylitol/skills"),
        "alpha",
        "Alpha helper",
        "SECRET ALPHA BODY",
    );
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;

    let created = create_thread_with_model(&runtime, &project, Some("model-a"), None, None).await;
    let thread_id = created.thread.thread_id.clone();
    assert_eq!(
        runtime.engine().effective_config(&thread_id).model_id,
        "model-a"
    );

    let listed_threads: ListThreadsResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::ListThreads {
                project_root: Some(project.clone()),
                session_id: None,
                include_archived: false,
                limit: Some(10),
            },
        )
        .await,
        "list threads",
    );
    let summary = listed_threads
        .threads
        .iter()
        .find(|thread| thread.thread_id == thread_id)
        .expect("created thread is listed");
    assert_eq!(summary.active_model_id.as_deref(), Some("model-a"));

    let models: ListModelsResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::ListModels {
                thread_id: Some(thread_id.clone()),
            },
        )
        .await,
        "list models",
    );
    assert_eq!(models.default_model_id, "model-a");
    assert!(models.profiles.contains(&"neutral".to_owned()));
    assert!(models.profiles.contains(&"limited".to_owned()));
    let model_a = models
        .models
        .iter()
        .find(|model| model.model_id == "model-a")
        .expect("model-a listed");
    let model_b = models
        .models
        .iter()
        .find(|model| model.model_id == "model-b")
        .expect("model-b listed");
    assert_eq!(model_a.matches_active_tool_manifest, Some(true));
    assert_eq!(model_b.profile_name, "limited");
    assert_eq!(model_b.matches_active_tool_manifest, Some(false));

    let files: ProjectFilesResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::ListProjectFiles {
                thread_id: Some(thread_id.clone()),
                project_root: None,
                query: Some("lib.rs".into()),
                limit: Some(50),
            },
        )
        .await,
        "list project files",
    );
    assert_eq!(files.project_root, fs::canonicalize(&project).unwrap());
    assert_eq!(files.files, vec!["src/lib.rs".to_owned()]);
    assert!(!files.truncated);

    let skills: ListSkillsResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::ListSkills {
                thread_id: Some(thread_id.clone()),
                project_root: None,
            },
        )
        .await,
        "list skills",
    );
    let alpha = skills
        .skills
        .iter()
        .find(|skill| skill.name == "alpha")
        .expect("alpha skill listed");
    assert_eq!(alpha.description, "Alpha helper");
    assert!(!alpha.path.contains("SECRET"));

    let cas_ref = runtime
        .engine()
        .cas()
        .put_bytes(b"cas-payload", "text/plain")
        .await
        .expect("put cas");
    let blob: ReadCasBlobResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::ReadCasBlob {
                blake3: cas_ref.blake3.clone(),
                thread_id: None,
                offset: None,
                tail_bytes: None,
                max_bytes: None,
            },
        )
        .await,
        "read cas",
    );
    assert_eq!(blob.content, "cas-payload");
    assert!(blob.is_utf8);
    assert_eq!(blob.byte_len, 11);
    assert!(!blob.truncated);

    let large_payload = vec![b'x'; 70_000];
    let large_ref = runtime
        .engine()
        .cas()
        .put_bytes(&large_payload, "text/plain")
        .await
        .expect("put large cas");
    let tail_blob: ReadCasBlobResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::ReadCasBlob {
                blake3: large_ref.blake3.clone(),
                thread_id: None,
                offset: None,
                tail_bytes: Some(100_000),
                max_bytes: None,
            },
        )
        .await,
        "read cas tail",
    );
    assert!(tail_blob.truncated);
    assert!(tail_blob.offset > 0);
    assert_eq!(tail_blob.content.len(), 65_536);

    let active_before = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .expect("active epoch before compact");
    let compacted: CompactEpochResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::CompactEpoch {
                thread_id: thread_id.clone(),
                instructions: Some("keep the important bits".into()),
            },
        )
        .await,
        "compact epoch",
    );
    assert_eq!(compacted.closed_epoch_id, active_before.epoch_id);
    assert_ne!(compacted.new_epoch_id, active_before.epoch_id);
    let active_after = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .expect("active epoch after compact");
    assert_eq!(active_after.epoch_id, compacted.new_epoch_id);
    assert_eq!(active_after.model_id, "model-a");

    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn switch_model_dry_run_rbac_and_scoped_cas_ownership() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;
    let created = create_thread_with_model(&runtime, &project, Some("model-a"), None, None).await;
    let thread_id = created.thread.thread_id.clone();

    let dry_run: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "model-b".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: true,
            },
        )
        .await,
        "dry-run switch",
    );
    assert!(dry_run.dry_run);
    assert_eq!(dry_run.resolved_mode, "handoff");
    assert_eq!(dry_run.recommended_mode, "handoff");
    assert!(!dry_run.applied_immediately);
    assert_eq!(dry_run.effective_at, "none");
    assert_eq!(
        runtime.engine().effective_config(&thread_id).model_id,
        "model-a"
    );
    let active = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.model_id, "model-a");

    let editor = principal(PrincipalRole::Editor, PrincipalScope::All);
    let viewer = principal(PrincipalRole::Viewer, PrincipalScope::All);
    let participant = principal(PrincipalRole::Participant, PrincipalScope::All);

    let error = error_message(
        rpc_as(
            &runtime,
            &editor,
            HostRequest::CreateThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: None,
                parent_thread_id: None,
                fork_at_seq: None,
                title: None,
                initial_goal: None,
                model_id: None,
                profile_name: None,
            },
        )
        .await,
        "editor create thread",
    );
    assert!(error.contains("admin principal required"));

    let error = error_message(
        rpc_as(
            &runtime,
            &editor,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "model-b".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Fork),
                dry_run: false,
            },
        )
        .await,
        "editor fork switch",
    );
    assert!(error.contains("admin principal required for fork"));

    let error = error_message(
        rpc_as(
            &runtime,
            &viewer,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "model-c".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "viewer switch",
    );
    assert!(error.contains("editor or admin principal required"));

    let error = error_message(
        rpc_as(
            &runtime,
            &participant,
            HostRequest::CompactEpoch {
                thread_id: thread_id.clone(),
                instructions: None,
            },
        )
        .await,
        "participant compact",
    );
    assert!(error.contains("editor or admin principal required"));

    let editor_switch: SwitchModelResponse = decode_ok(
        rpc_as(
            &runtime,
            &editor,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "model-c".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "editor switch",
    );
    assert_eq!(editor_switch.resolved_mode, "in_place");
    let compacted: CompactEpochResponse = decode_ok(
        rpc_as(
            &runtime,
            &editor,
            HostRequest::CompactEpoch {
                thread_id: thread_id.clone(),
                instructions: Some("editor compact".into()),
            },
        )
        .await,
        "editor compact",
    );
    assert_eq!(
        runtime.engine().effective_config(&thread_id).model_id,
        "model-c"
    );
    assert_eq!(compacted.tokens_after, compacted.tokens_after.max(1));

    let owned_ref = runtime
        .engine()
        .cas()
        .put_bytes(b"owned by thread", "text/plain")
        .await
        .unwrap();
    let foreign_ref = runtime
        .engine()
        .cas()
        .put_bytes(b"foreign blob", "text/plain")
        .await
        .unwrap();
    append_fact(
        &runtime,
        &thread_id,
        Fact::ExtensionFact {
            namespace: "test.blob".into(),
            ext_type: "owned".into(),
            critical: false,
            cas_refs: vec![owned_ref.clone()],
            data: serde_json::json!({}),
        },
    )
    .await;
    let scoped = principal(
        PrincipalRole::Viewer,
        PrincipalScope::Thread {
            thread_id: thread_id.clone(),
        },
    );
    let owned: ReadCasBlobResponse = decode_ok(
        rpc_as(
            &runtime,
            &scoped,
            HostRequest::ReadCasBlob {
                blake3: owned_ref.blake3.clone(),
                thread_id: Some(thread_id.clone()),
                offset: None,
                tail_bytes: None,
                max_bytes: Some(8),
            },
        )
        .await,
        "scoped read owned cas",
    );
    assert_eq!(owned.content, "owned by");
    assert!(owned.truncated);

    let error = error_message(
        rpc_as(
            &runtime,
            &scoped,
            HostRequest::ReadCasBlob {
                blake3: foreign_ref.blake3.clone(),
                thread_id: Some(thread_id.clone()),
                offset: None,
                tail_bytes: None,
                max_bytes: None,
            },
        )
        .await,
        "scoped read foreign cas",
    );
    assert!(error.contains("cas blob not owned by thread"));

    let error = error_message(
        rpc_as(
            &runtime,
            &scoped,
            HostRequest::ReadCasBlob {
                blake3: owned_ref.blake3.clone(),
                thread_id: None,
                offset: None,
                tail_bytes: None,
                max_bytes: None,
            },
        )
        .await,
        "scoped read without thread",
    );
    assert!(error.contains("thread_id required"));

    let error = error_message(
        rpc(
            &runtime,
            HostRequest::ReadCasBlob {
                blake3: owned_ref.blake3.clone(),
                thread_id: None,
                offset: Some(0),
                tail_bytes: Some(1),
                max_bytes: None,
            },
        )
        .await,
        "offset plus tail",
    );
    assert!(error.contains("mutually exclusive"));

    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn running_switch_is_queued_and_applied_on_next_turn() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;
    let created = create_thread_with_model(&runtime, &project, Some("model-a"), None, None).await;
    let thread_id = created.thread.thread_id.clone();

    append_fact(
        &runtime,
        &thread_id,
        Fact::TurnStarted {
            initial_checkpoint_id: None,
        },
    )
    .await;
    let running = runtime
        .engine()
        .store()
        .get_thread(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(running.status, ThreadStatus::Running);

    let queued: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "model-c".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "running switch",
    );
    assert!(!queued.applied_immediately);
    assert_eq!(queued.effective_at, "next_turn");
    assert_eq!(queued.resolved_mode, "in_place");
    assert_eq!(
        runtime.engine().effective_config(&thread_id).model_id,
        "model-a"
    );
    let still_active = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still_active.model_id, "model-a");

    append_fact(
        &runtime,
        &thread_id,
        Fact::TurnCancelled {
            reason: "test releases running state".into(),
            final_checkpoint_id: None,
            partial_side_effects: None,
        },
    )
    .await;
    let submitted: serde_json::Value = decode_ok(
        rpc(
            &runtime,
            HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: "next turn".into(),
                attachments: vec![],
                source: "test".into(),
                idempotency_key: None,
            },
        )
        .await,
        "submit input",
    );
    assert!(
        submitted["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.contains("TurnStarted"))
    );
    tokio::time::timeout(
        Duration::from_secs(5),
        runtime.engine().wait_turn_idle(&thread_id),
    )
    .await
    .expect("turn finished");

    assert_eq!(
        runtime.engine().effective_config(&thread_id).model_id,
        "model-c"
    );
    let switched = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(switched.model_id, "model-c");

    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn auto_switch_picks_in_place_or_handoff_and_rejects_missing_tools() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;
    let created = create_thread_with_model(
        &runtime,
        &project,
        Some("model-a"),
        None,
        Some("switch goal"),
    )
    .await;
    let thread_id = created.thread.thread_id.clone();
    let initial_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();

    let dry_same_tools: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "model-c".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: true,
            },
        )
        .await,
        "dry-run same tools",
    );
    assert!(!dry_same_tools.tool_manifest_changed);
    assert_eq!(dry_same_tools.recommended_mode, "in_place");

    let in_place: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "model-c".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "in-place switch",
    );
    assert_eq!(in_place.resolved_mode, "in_place");
    assert!(!in_place.tool_manifest_changed);
    assert!(in_place.applied_immediately);
    let after_in_place = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_in_place.model_id, "model-c");
    assert_eq!(after_in_place.start_seq, initial_epoch.start_seq);

    let handoff: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "model-b".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "handoff switch",
    );
    assert_eq!(handoff.resolved_mode, "handoff");
    assert!(handoff.tool_manifest_changed);
    assert!(handoff.applied_immediately);
    let after_handoff = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_handoff.model_id, "model-b");
    assert!(after_handoff.start_seq > after_in_place.start_seq);
    assert!(after_handoff.handoff_cas_hash.is_some());
    assert_eq!(after_handoff.rollup.goal, "switch goal");

    let second = create_thread_with_model(
        &runtime,
        &project,
        Some("model-a"),
        None,
        Some("blocked goal"),
    )
    .await;
    let second_id = second.thread.thread_id.clone();
    append_fact(
        &runtime,
        &second_id,
        Fact::ToolCallPlanned {
            step_index: 0,
            tool_call_id: ToolCallId::from("tc_plugin_list"),
            wire_name: "plugin_list".into(),
            plugin_id: "xylitol.builtin.plugin_list".into(),
            tool_version: "1.0.0".into(),
            side_effect: SideEffectClass::ReadOnly,
            idempotent_hint: true,
            arguments: PayloadOrCas::Inline { text: "{}".into() },
        },
    )
    .await;
    let error = error_message(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: second_id.clone(),
                model_id: "model-b".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::InPlace),
                dry_run: false,
            },
        )
        .await,
        "forced in-place switch",
    );
    assert!(error.contains("cannot switch in place"));
    assert!(error.contains("plugin_list"));
    let blocked_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&second_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(blocked_epoch.model_id, "model-a");

    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn fork_switch_preserves_parent_and_seeds_child_handoff() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;
    let created = create_thread_with_model(
        &runtime,
        &project,
        Some("model-a"),
        None,
        Some("parent goal"),
    )
    .await;
    let parent_id = created.thread.thread_id.clone();
    append_fact(
        &runtime,
        &parent_id,
        Fact::UserInputAccepted {
            content: PayloadOrCas::Inline {
                text: "do parent work".into(),
            },
            attachments: vec![],
            source: "test".into(),
        },
    )
    .await;
    let parent_before = runtime
        .engine()
        .store()
        .get_thread(&parent_id)
        .await
        .unwrap()
        .unwrap();
    let parent_epoch_before = runtime
        .engine()
        .store()
        .get_active_epoch(&parent_id)
        .await
        .unwrap()
        .unwrap();
    let parent_manifest_before = runtime.engine().build_tool_manifest_for(&parent_id);

    let fork: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: parent_id.clone(),
                model_id: "model-b".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Fork),
                dry_run: false,
            },
        )
        .await,
        "fork switch",
    );
    assert_eq!(fork.resolved_mode, "fork");
    let child_id = fork.forked_thread_id.expect("forked thread id");
    assert_ne!(child_id, parent_id);

    let parent_after = runtime
        .engine()
        .store()
        .get_thread(&parent_id)
        .await
        .unwrap()
        .unwrap();
    let parent_epoch_after = runtime
        .engine()
        .store()
        .get_active_epoch(&parent_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent_after.head_thread_seq, parent_before.head_thread_seq);
    assert_eq!(parent_epoch_after.epoch_id, parent_epoch_before.epoch_id);
    assert_eq!(parent_epoch_after.model_id, "model-a");
    assert_eq!(
        runtime.engine().effective_config(&parent_id).model_id,
        "model-a"
    );
    assert_eq!(
        runtime.engine().build_tool_manifest_for(&parent_id),
        parent_manifest_before
    );

    let child = runtime
        .engine()
        .store()
        .get_thread(&child_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child.parent_thread_id.as_ref(), Some(&parent_id));
    assert_eq!(child.fork_at_seq, Some(parent_before.head_thread_seq));
    let child_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&child_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child_epoch.model_id, "model-b");
    assert_eq!(child_epoch.rollup.goal, "parent goal");
    let handoff_hash = child_epoch
        .handoff_cas_hash
        .as_deref()
        .expect("child has fork handoff");
    let handoff_bytes = runtime
        .engine()
        .cas()
        .get_bytes(handoff_hash)
        .await
        .unwrap()
        .expect("fork handoff blob");
    let handoff_text = String::from_utf8_lossy(&handoff_bytes);
    assert!(handoff_text.contains("# Fork Handoff"));
    assert!(handoff_text.contains("do parent work"));
    assert_eq!(
        runtime.engine().effective_config(&child_id).model_id,
        "model-b"
    );
    assert_ne!(
        runtime.engine().build_tool_manifest_for(&child_id),
        parent_manifest_before
    );

    append_fact(
        &runtime,
        &parent_id,
        Fact::UserInputAccepted {
            content: PayloadOrCas::Inline {
                text: "do later work".into(),
            },
            attachments: vec![],
            source: "test".into(),
        },
    )
    .await;
    let parent_latest = runtime
        .engine()
        .store()
        .get_thread(&parent_id)
        .await
        .unwrap()
        .unwrap();
    let fork_point = parent_before.head_thread_seq;
    assert!(fork_point < parent_latest.head_thread_seq);
    let truncated_child: AttachThreadResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::CreateThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: None,
                parent_thread_id: Some(parent_id.clone()),
                fork_at_seq: Some(fork_point),
                title: None,
                initial_goal: None,
                model_id: Some("model-b".into()),
                profile_name: None,
            },
        )
        .await,
        "create truncated fork",
    );
    assert_eq!(truncated_child.thread.fork_at_seq, Some(fork_point));
    let truncated_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&truncated_child.thread.thread_id)
        .await
        .unwrap()
        .unwrap();
    let truncated_hash = truncated_epoch
        .handoff_cas_hash
        .as_deref()
        .expect("truncated fork handoff");
    let truncated_bytes = runtime
        .engine()
        .cas()
        .get_bytes(truncated_hash)
        .await
        .unwrap()
        .expect("truncated fork handoff blob");
    let truncated_text = String::from_utf8_lossy(&truncated_bytes);
    assert!(truncated_text.contains("# Fork Handoff"));
    assert!(truncated_text.contains("do parent work"));
    assert!(!truncated_text.contains("do later work"));

    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn run_code_dts_is_isolated_per_thread() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;
    let neutral = create_thread_with_model(&runtime, &project, Some("model-a"), None, None).await;
    let limited = create_thread_with_model(&runtime, &project, Some("model-b"), None, None).await;
    let neutral_id = neutral.thread.thread_id.clone();
    let limited_id = limited.thread.thread_id.clone();

    let run_code_descriptor = |thread_id: &ThreadId| -> ToolDescriptor {
        runtime
            .engine()
            .build_tool_manifest_for(thread_id)
            .tools
            .into_iter()
            .find(|tool| tool.wire_name == "run_code")
            .expect("run_code descriptor present")
    };

    let neutral_run_code = run_code_descriptor(&neutral_id);
    let limited_run_code = run_code_descriptor(&limited_id);
    assert_ne!(
        neutral_run_code.description, limited_run_code.description,
        "per-thread run_code .d.ts must differ when profiles expose different tools"
    );
    assert!(neutral_run_code.description.contains("plugin_list"));
    assert!(!limited_run_code.description.contains("plugin_list"));
    let limited_before = limited_run_code.clone();

    let switched: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: neutral_id.clone(),
                model_id: "model-b".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Handoff),
                dry_run: false,
            },
        )
        .await,
        "switch one thread to limited profile",
    );
    assert_eq!(switched.resolved_mode, "handoff");
    let neutral_after = run_code_descriptor(&neutral_id);
    let limited_after = run_code_descriptor(&limited_id);
    assert!(!neutral_after.description.contains("plugin_list"));
    assert_eq!(limited_after, limited_before);
    assert_eq!(limited_after.version, "1.0.0");

    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn skill_index_is_progressive_bounded_and_deduped() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    let home = dir.path().join("home");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&home).unwrap();
    skill_file(
        &home.join(".xylitol/skills"),
        "alpha",
        "Global alpha",
        "GLOBAL SECRET ALPHA BODY",
    );
    skill_file(
        &project.join(".agents/skills"),
        "beta",
        "Beta helper",
        "SECRET BETA BODY",
    );
    skill_file(
        &project.join(".xylitol/skills"),
        "alpha",
        "Project alpha",
        "SECRET PROJECT ALPHA BODY",
    );
    let runtime = boot_runtime(dir.path().join("data"), &providers_yaml(false)).await;
    let config = runtime.engine().default_config();
    let thread = thread_projection(&project, "th_skill");
    let sensor = SkillIndexSensor::with_home_dir(Some(home.clone()));
    let ctx = SensorContext {
        thread: &thread,
        active_epoch: None,
        effective_project_root: &project,
        epoch_facts: &[],
        user_input: "please use $alpha now",
        cas: runtime.engine().cas(),
        clock: runtime.clock(),
        config: &config,
    };
    let envelopes = sensor.sample(&ctx).await.expect("sample skill sensor");
    let index = envelopes
        .iter()
        .find(|envelope| envelope.key == SKILL_INDEX_KEY)
        .expect("skill index envelope");
    assert_eq!(
        index.meta.as_ref().and_then(|meta| meta.get("ext_type")),
        Some(&serde_json::json!(SKILL_INDEX_EXT_TYPE))
    );
    assert!(index.rendered_text.contains("$alpha: Project alpha"));
    assert!(index.rendered_text.contains("$beta: Beta helper"));
    assert!(!index.rendered_text.contains("SECRET"));
    let trigger = envelopes
        .iter()
        .find(|envelope| envelope.key == "skill:alpha")
        .expect("alpha trigger envelope");
    assert_eq!(
        trigger.meta.as_ref().and_then(|meta| meta.get("ext_type")),
        Some(&serde_json::json!(SKILL_TRIGGER_EXT_TYPE))
    );
    assert!(trigger.rendered_text.contains("SKILL.md"));
    assert!(trigger.rendered_text.contains("read"));
    assert!(!trigger.rendered_text.contains("SECRET"));
    assert!(
        envelopes
            .iter()
            .all(|envelope| envelope.key != "skill:beta")
    );

    let facts: Vec<FactEnvelope> = envelopes
        .iter()
        .enumerate()
        .map(|(i, envelope)| context_fact(i as u64 + 1, envelope))
        .collect();
    let ctx_again = SensorContext {
        thread: &thread,
        active_epoch: None,
        effective_project_root: &project,
        epoch_facts: &facts,
        user_input: "please use $alpha now",
        cas: runtime.engine().cas(),
        clock: runtime.clock(),
        config: &config,
    };
    assert!(
        sensor
            .sample(&ctx_again)
            .await
            .expect("resample skill sensor")
            .is_empty(),
        "unchanged index and trigger must be deduplicated by content hash"
    );

    let many: Vec<SkillSummary> = (0..300)
        .map(|i| SkillSummary {
            name: format!("skill-{i:03}"),
            description: "x".repeat(200),
            path: format!("/skills/skill-{i:03}/SKILL.md"),
        })
        .collect();
    let rendered = SkillIndexSensor::render_index(&many);
    assert!(rendered.len() <= SKILL_INDEX_MAX_BYTES);

    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn restart_restores_thread_model_and_falls_back_when_missing() {
    let dir = TempDir::new().unwrap();

    let data_restore = dir.path().join("data_restore");
    let project_restore = dir.path().join("project_restore");
    fs::create_dir_all(&project_restore).unwrap();
    let first = boot_runtime(data_restore.clone(), &providers_yaml(false)).await;
    let created =
        create_thread_with_model(&first, &project_restore, Some("model-b"), None, None).await;
    let restored_thread_id = created.thread.thread_id.clone();
    first.shutdown().await.expect("shutdown first runtime");
    drop(first);

    let second = boot_runtime(data_restore.clone(), &providers_yaml(false)).await;
    let compacted: CompactEpochResponse = decode_ok(
        rpc(
            &second,
            HostRequest::CompactEpoch {
                thread_id: restored_thread_id.clone(),
                instructions: Some("restart compaction".into()),
            },
        )
        .await,
        "compact directly after restart",
    );
    let compacted_epoch = second
        .engine()
        .store()
        .get_active_epoch(&restored_thread_id)
        .await
        .unwrap()
        .expect("active epoch after restart compaction");
    assert_eq!(compacted_epoch.epoch_id, compacted.new_epoch_id);
    assert_eq!(compacted_epoch.model_id, "model-b");

    let attached: AttachThreadResponse = decode_ok(
        rpc(
            &second,
            HostRequest::OpenOrAttachThread {
                project_root: project_restore.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "reattach after restart",
    );
    assert_eq!(attached.thread.thread_id, restored_thread_id);
    assert_eq!(
        second
            .engine()
            .effective_config(&restored_thread_id)
            .model_id,
        "model-b"
    );
    second.shutdown().await.expect("shutdown second runtime");
    drop(second);

    let data_missing = dir.path().join("data_missing");
    let project_missing = dir.path().join("project_missing");
    fs::create_dir_all(&project_missing).unwrap();
    let third = boot_runtime(data_missing.clone(), &providers_yaml(true)).await;
    let created_missing =
        create_thread_with_model(&third, &project_missing, Some("model-x"), None, None).await;
    let missing_thread_id = created_missing.thread.thread_id.clone();
    third.shutdown().await.expect("shutdown third runtime");
    drop(third);

    let fourth = boot_runtime(data_missing.clone(), &providers_yaml(false)).await;
    let attached_missing: AttachThreadResponse = decode_ok(
        rpc(
            &fourth,
            HostRequest::OpenOrAttachThread {
                project_root: project_missing.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "reattach missing model",
    );
    assert_eq!(attached_missing.thread.thread_id, missing_thread_id);
    assert_eq!(
        fourth
            .engine()
            .effective_config(&missing_thread_id)
            .model_id,
        "model-a"
    );
    fourth.shutdown().await.expect("shutdown fourth runtime");
}

#[tokio::test]
async fn attach_thread_by_explicit_thread_id_selects_target_restores_config_and_rejects_missing() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data_exact_attach");
    let project = dir.path().join("project_exact_attach");
    let other_project = dir.path().join("other_project_exact_attach");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&other_project).unwrap();

    let first = boot_runtime(data.clone(), &providers_yaml(false)).await;
    let first_t1 = create_thread_with_model(&first, &project, Some("model-a"), None, None).await;
    let first_t2 = create_thread_with_model(&first, &project, Some("model-b"), None, None).await;
    let t1_id = first_t1.thread.thread_id.clone();
    let t2_id = first_t2.thread.thread_id.clone();
    assert_ne!(t1_id, t2_id);
    first.shutdown().await.expect("shutdown first runtime");
    drop(first);

    let second = boot_runtime(data.clone(), &providers_yaml(false)).await;
    let attached_t2: AttachThreadResponse = decode_ok(
        rpc(
            &second,
            HostRequest::OpenOrAttachThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: Some(t2_id.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "exact attach t2",
    );
    assert_eq!(attached_t2.thread.thread_id, t2_id);
    assert_eq!(
        attached_t2
            .active_epoch
            .as_ref()
            .map(|e| e.model_id.as_str()),
        Some("model-b")
    );
    assert_eq!(second.engine().effective_config(&t2_id).model_id, "model-b");

    let attached_t1: AttachThreadResponse = decode_ok(
        rpc(
            &second,
            HostRequest::OpenOrAttachThread {
                project_root: PathBuf::from("."),
                worktree_path: None,
                session_id: None,
                thread_id: Some(t1_id.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "exact attach t1 via dot root",
    );
    assert_eq!(attached_t1.thread.thread_id, t1_id);
    assert_eq!(second.engine().effective_config(&t1_id).model_id, "model-a");

    let missing_err = error_message(
        rpc(
            &second,
            HostRequest::OpenOrAttachThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: Some(ThreadId::from("thr_missing_exact")),
                title: Some("must-not-create".into()),
                initial_goal: None,
            },
        )
        .await,
        "missing explicit thread_id",
    );
    assert!(
        missing_err.contains("not found"),
        "expected not found error, got: {missing_err}"
    );
    let listed: ListThreadsResponse = decode_ok(
        rpc(
            &second,
            HostRequest::ListThreads {
                project_root: Some(project.clone()),
                session_id: None,
                include_archived: true,
                limit: Some(10),
            },
        )
        .await,
        "list threads after missing attach",
    );
    assert_eq!(
        listed.threads.len(),
        2,
        "missing explicit thread_id must never fall back to creating a thread"
    );

    let wrong_root_err = error_message(
        rpc(
            &second,
            HostRequest::OpenOrAttachThread {
                project_root: other_project.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: Some(t1_id.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "wrong project_root with explicit thread_id",
    );
    assert!(
        wrong_root_err.contains("forbidden"),
        "expected mismatch error, got: {wrong_root_err}"
    );

    second.shutdown().await.expect("shutdown second runtime");
}

#[tokio::test]
async fn model_picker_metadata_reasoning_effort_switch_validation_and_restart_restore() {
    let yaml = r#"
schema_version: 1
default_provider: openai_mock
default_model: gpt-5.4

providers:
  openai_mock:
    dialect: openai_responses
    base_url: "http://127.0.0.1:1"
    api_key: "sk-test"
  anthropic_mock:
    dialect: anthropic_messages
    base_url: "http://127.0.0.1:1"
    api_key: "sk-test"

models:
  gpt-5.4:
    provider: openai_mock
    profile: universal
  claude-sonnet-4-6:
    provider: anthropic_mock
    profile: universal
  gpt-4.1:
    provider: openai_mock
    profile: universal
  magpie-custom:
    like: gpt-5.4
    display_name: "Magpie Custom"
    max_output_tokens: 16384
    reasoning_levels: ["low", "high", "max"]
"#;

    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data_picker");
    let project = dir.path().join("project_picker");
    fs::create_dir_all(&project).unwrap();

    let first = boot_runtime(data.clone(), yaml).await;
    let created = create_thread_with_model(&first, &project, Some("gpt-5.4"), None, None).await;
    let thread_id = created.thread.thread_id.clone();
    assert_eq!(created.active_reasoning_effort, None);

    let list: ListModelsResponse = decode_ok(
        rpc(
            &first,
            HostRequest::ListModels {
                thread_id: Some(thread_id.clone()),
            },
        )
        .await,
        "list models with metadata",
    );
    assert_eq!(list.active_reasoning_effort, None);

    let gpt54 = list
        .models
        .iter()
        .find(|m| m.model_id == "gpt-5.4")
        .expect("gpt-5.4");
    assert_eq!(gpt54.display_name.as_deref(), Some("GPT-5.4"));
    assert_eq!(gpt54.max_output_tokens, Some(32768));
    assert_eq!(
        gpt54.reasoning_levels,
        vec!["none", "minimal", "low", "medium", "high", "xhigh"]
    );

    let gpt41 = list
        .models
        .iter()
        .find(|m| m.model_id == "gpt-4.1")
        .expect("gpt-4.1");
    assert_eq!(gpt41.display_name.as_deref(), Some("GPT-4.1"));
    assert_eq!(gpt41.max_output_tokens, Some(32768));
    assert!(gpt41.reasoning_levels.is_empty());

    let custom = list
        .models
        .iter()
        .find(|m| m.model_id == "magpie-custom")
        .expect("magpie-custom");
    assert_eq!(custom.display_name.as_deref(), Some("Magpie Custom"));
    assert_eq!(custom.max_output_tokens, Some(16384));
    assert_eq!(custom.reasoning_levels, vec!["low", "high", "max"]);

    let dry: SwitchModelResponse = decode_ok(
        rpc(
            &first,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "gpt-5.4".into(),
                profile_name: None,
                reasoning_effort: Some("xhigh".into()),
                mode: Some(SwitchMode::Auto),
                dry_run: true,
            },
        )
        .await,
        "dry_run reasoning effort",
    );
    assert!(!dry.tool_manifest_changed);
    assert_eq!(dry.recommended_mode, "in_place");
    assert_eq!(dry.active_reasoning_effort.as_deref(), Some("xhigh"));

    let switched: SwitchModelResponse = decode_ok(
        rpc(
            &first,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "gpt-5.4".into(),
                profile_name: None,
                reasoning_effort: Some("xhigh".into()),
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "switch reasoning effort to xhigh",
    );
    assert_eq!(switched.resolved_mode, "in_place");
    assert_eq!(switched.active_reasoning_effort.as_deref(), Some("xhigh"));

    let unsupported_err = error_message(
        rpc(
            &first,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "gpt-5.4".into(),
                profile_name: None,
                reasoning_effort: Some("turbo".into()),
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "invalid effort level",
    );
    assert!(unsupported_err.contains("unsupported reasoning_effort"));

    let empty_levels_err = error_message(
        rpc(
            &first,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "gpt-4.1".into(),
                profile_name: None,
                reasoning_effort: Some("high".into()),
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "model without reasoning levels",
    );
    assert!(empty_levels_err.contains("does not support reasoning_effort"));

    first.shutdown().await.expect("shutdown first");
    drop(first);

    let second = boot_runtime(data.clone(), yaml).await;
    let reattached: AttachThreadResponse = decode_ok(
        rpc(
            &second,
            HostRequest::OpenOrAttachThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: Some(thread_id.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "reattach restores reasoning effort",
    );
    assert_eq!(reattached.active_reasoning_effort.as_deref(), Some("xhigh"));

    let list_after_restart: ListModelsResponse = decode_ok(
        rpc(
            &second,
            HostRequest::ListModels {
                thread_id: Some(thread_id.clone()),
            },
        )
        .await,
        "list models after restart",
    );
    assert_eq!(
        list_after_restart.active_reasoning_effort.as_deref(),
        Some("xhigh")
    );

    let switched_claude: SwitchModelResponse = decode_ok(
        rpc(
            &second,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "claude-sonnet-4-6".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "switch to claude default effort",
    );
    assert_eq!(switched_claude.active_reasoning_effort, None);

    let switched_max: SwitchModelResponse = decode_ok(
        rpc(
            &second,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "claude-sonnet-4-6".into(),
                profile_name: None,
                reasoning_effort: Some("max".into()),
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "switch claude to max",
    );
    assert_eq!(switched_max.active_reasoning_effort.as_deref(), Some("max"));

    let reset_default: SwitchModelResponse = decode_ok(
        rpc(
            &second,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "claude-sonnet-4-6".into(),
                profile_name: None,
                reasoning_effort: Some(String::new()),
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "reset effort to default",
    );
    assert_eq!(reset_default.active_reasoning_effort, None);

    second.shutdown().await.expect("shutdown second");
}
