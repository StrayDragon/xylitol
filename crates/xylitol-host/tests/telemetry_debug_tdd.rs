//! 本地 LLM 遥测 TDD：统一只读 `TelemetrySink` 缝面、脱敏 CAS 快照与同步事实落盘。
//!
//! 全程使用 `TempDir` 与 `ManualClock`，不依赖墙钟睡眠或进程级环境变量。

use async_trait::async_trait;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::{Clock, ManualClock};
use xylitol_host::telemetry::TelemetryProviderDecorator;
use xylitol_host::*;
use xylitol_providers::{EpochProjector, ModelCatalog, PROVIDER_EXTENSIONS_NAMESPACE};
use xylitol_sdk::*;
use xylitol_storage::SqliteStorage;

const TELEMETRY_YAML: &str = r#"
schema_version: 1
default_provider: local_openai
default_model: telemetry-model

providers:
  local_openai:
    dialect: openai_responses
    base_url: "http://127.0.0.1:1"
    api_key: "sk-test"

models:
  telemetry-model:
    provider: local_openai
    profile: neutral
    context_window: 32768
"#;

enum ProviderReply {
    Ok(LlmResponse),
    Transient(String),
}

struct ScriptedProvider {
    replies: Mutex<VecDeque<ProviderReply>>,
    seen: Mutex<Vec<LlmRequest>>,
}

impl ScriptedProvider {
    fn new(replies: Vec<ProviderReply>) -> Self {
        Self {
            replies: Mutex::new(replies.into()),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn seen(&self) -> Vec<LlmRequest> {
        self.seen.lock().unwrap().clone()
    }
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
        self.seen.lock().unwrap().push(req);
        let next = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted provider has no remaining reply");
        match next {
            ProviderReply::Ok(response) => Ok(response),
            ProviderReply::Transient(message) => Err(ProviderError::Transient(message)),
        }
    }
}

fn stop_response(model_id: &str, text: &str) -> LlmResponse {
    LlmResponse {
        model_id: model_id.into(),
        assistant_text: text.into(),
        reasoning: None,
        tool_calls: vec![],
        usage: TokenUsage {
            input_tokens: 7,
            output_tokens: 4,
            ..Default::default()
        },
        finish_reason: FinishReason::Stop,
    }
}

fn tool_use_response(model_id: &str, tool_call_id: &str, wire_name: &str) -> LlmResponse {
    LlmResponse {
        model_id: model_id.into(),
        assistant_text: "calling tool".into(),
        reasoning: None,
        tool_calls: vec![ProviderToolCall {
            tool_call_id: ToolCallId::from(tool_call_id),
            wire_name: wire_name.into(),
            arguments_json: "{}".into(),
        }],
        usage: TokenUsage {
            input_tokens: 5,
            output_tokens: 3,
            ..Default::default()
        },
        finish_reason: FinishReason::ToolUse,
    }
}

struct EchoTool(ToolDescriptor);

#[async_trait]
impl Tool for EchoTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.0
    }

    async fn execute(
        &self,
        _ctx: ToolExecContext,
        _args: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::Inline {
                text: "echoed".into(),
            },
            exit_code: Some(0),
        })
    }
}

fn echo_tool() -> Arc<dyn Tool> {
    Arc::new(EchoTool(ToolDescriptor {
        plugin_id: "telemetry_test".into(),
        wire_name: "telemetry_echo".into(),
        version: "1.0.0".into(),
        schema_digest: "telemetry_echo_v1".into(),
        description: "echo arguments".into(),
        json_schema: serde_json::json!({"type": "object"}),
        side_effect: SideEffectClass::ReadOnly,
        idempotent_hint: true,
    }))
}

struct RecordingSink {
    id: &'static str,
    records: Mutex<Vec<LlmCallTraceRecord>>,
}

impl RecordingSink {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            records: Mutex::new(Vec::new()),
        }
    }

    fn records(&self) -> Vec<LlmCallTraceRecord> {
        self.records.lock().unwrap().clone()
    }
}

#[async_trait]
impl TelemetrySink for RecordingSink {
    fn sink_id(&self) -> &str {
        self.id
    }

    async fn on_llm_call(&self, record: &LlmCallTraceRecord) {
        self.records.lock().unwrap().push(record.clone());
    }
}

struct FailingCasStore;

#[async_trait]
impl CasStore for FailingCasStore {
    async fn put_bytes(&self, _bytes: &[u8], _content_type: &str) -> Result<CasRef, StorageError> {
        Err(StorageError::Backend("injected cas failure".into()))
    }

    async fn put_stream(
        &self,
        _stream: ByteChunkStream,
        _content_type: &str,
    ) -> Result<CasRef, StorageError> {
        Err(StorageError::Backend("injected cas failure".into()))
    }

    async fn adopt_local_temp_file(
        &self,
        _temp_path: &Path,
        _expected_blake3: &str,
        _already_zstd: bool,
        _content_type: &str,
    ) -> Result<CasRef, StorageError> {
        Err(StorageError::Backend("injected cas failure".into()))
    }

    async fn get_bytes(&self, _blake3: &str) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(None)
    }

    async fn exists(&self, _blake3: &str) -> Result<bool, StorageError> {
        Ok(false)
    }

    async fn mark_and_sweep_gc(&self, _grace_period: Duration) -> Result<GcReport, StorageError> {
        Ok(GcReport::default())
    }
}

fn bare_llm_request(model_id: &str) -> LlmRequest {
    LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: model_id.into(),
            manifest: EpochManifest {
                harness_config_hash: "harness".into(),
                tool_manifest_hash: "tools".into(),
            },
        },
        system_blocks: vec!["system".into()],
        messages: vec![ProviderMessage::User {
            content: "hello".into(),
            attachments: vec![],
        }],
        tools: vec![],
        max_output_tokens: None,
        temperature: None,
        provider_options: BTreeMap::new(),
        immutable_prefix_messages: None,
    }
}

async fn create_thread(
    dispatcher: &HostDispatcher,
    project_root: &Path,
    session_id: &str,
) -> AttachThreadResponse {
    let frame = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "create".into(),
            request: HostRequest::OpenOrAttachThread {
                project_root: project_root.to_path_buf(),
                worktree_path: None,
                session_id: Some(SessionId::from(session_id)),
                thread_id: None,
                title: Some("telemetry".into()),
                initial_goal: Some("telemetry".into()),
            },
        })
        .await;
    match frame {
        HostFrame::Response {
            ok: true,
            result: Some(value),
            ..
        } => serde_json::from_value(value).expect("decode attach response"),
        other => panic!("create thread failed: {other:?}"),
    }
}

async fn submit_and_wait(
    runtime: &Arc<HostRuntime>,
    dispatcher: &HostDispatcher,
    thread_id: &ThreadId,
    content: &str,
) {
    let frame = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "submit".into(),
            request: HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: content.into(),
                attachments: vec![],
                source: "test".into(),
                idempotency_key: None,
            },
        })
        .await;
    match frame {
        HostFrame::Response { ok: true, .. } => {}
        other => panic!("submit input failed: {other:?}"),
    }
    tokio::time::timeout(
        Duration::from_secs(10),
        runtime.engine().wait_turn_idle(thread_id),
    )
    .await
    .expect("turn did not settle");
}

async fn boot_and_run_single(
    cfg: HostConfig,
    project: &Path,
) -> (Arc<HostRuntime>, HostDispatcher, ThreadId) {
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let attach = create_thread(&dispatcher, project, "telemetry_sess").await;
    let thread_id = attach.thread.thread_id.clone();
    submit_and_wait(&runtime, &dispatcher, &thread_id, "hello telemetry").await;
    (runtime, dispatcher, thread_id)
}

async fn read_facts(runtime: &HostRuntime, thread_id: &ThreadId) -> Vec<StoredFact> {
    runtime
        .engine()
        .store()
        .read_thread_facts(thread_id, 0, 10_000)
        .await
        .expect("read facts")
}

fn decode_fact(fact: &StoredFact) -> Fact {
    serde_json::from_value(fact.payload_json.clone()).expect("decode fact payload")
}

fn trace_entries(facts: &[StoredFact]) -> Vec<serde_json::Value> {
    facts
        .iter()
        .filter_map(|fact| match decode_fact(fact) {
            Fact::ExtensionFact {
                namespace,
                ext_type,
                data,
                ..
            } if namespace == DEBUG_LLM_TRACE_NAMESPACE && ext_type == DEBUG_LLM_TRACE_EXT_TYPE => {
                Some(data)
            }
            _ => None,
        })
        .collect()
}

fn base_config(
    data_dir: &Path,
    clock: &Arc<ManualClock>,
    provider: Arc<dyn ModelProvider>,
) -> HostConfig {
    let mut cfg = HostConfig::new(data_dir);
    let clock_dyn: Arc<dyn Clock> = clock.clone();
    cfg.extensions.clock = Some(clock_dyn);
    cfg.extensions.provider = Some(provider);
    cfg.retry_base_backoff = Duration::ZERO;
    cfg
}

#[tokio::test]
async fn local_debug_sink_records_sanitized_trace_and_readable_via_scoped_cas_read() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let data_dir = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let catalog = Arc::new(ModelCatalog::builtin());

    let projector_storage: Arc<dyn CasStore> = Arc::new(SqliteStorage::open(&data_dir).unwrap());
    let epoch_projector = Arc::new(EpochProjector::new(projector_storage, Arc::clone(&catalog)));

    let provider = Arc::new(ScriptedProvider::new(vec![
        ProviderReply::Ok(tool_use_response(
            "telemetry-model",
            "tc_1",
            "telemetry_echo",
        )),
        ProviderReply::Ok(stop_response("telemetry-model", "finished")),
    ]));
    let mut cfg = HostConfig::new(&data_dir);
    cfg.configure_providers_yaml(TELEMETRY_YAML, None, Arc::clone(&catalog), |_| {
        Some("sk-test".into())
    })
    .expect("configure providers");
    cfg.extensions.provider = Some(provider.clone());
    cfg.extensions.clock = Some(clock.clone());
    cfg.retry_base_backoff = Duration::ZERO;
    let projector_dyn: Arc<dyn ContextProjector> = epoch_projector.clone();
    cfg.extensions.projector = Some(projector_dyn);
    cfg.extensions.tools.push(echo_tool());

    let (runtime, dispatcher, thread_id) = boot_and_run_single(cfg, &project).await;
    let facts = read_facts(&runtime, &thread_id).await;
    let entries = trace_entries(&facts);
    assert_eq!(entries.len(), 2, "one trace entry per model call");
    assert_eq!(entries[0]["step_index"], 0);
    assert_eq!(entries[0]["finish_reason"], "tool_use");
    assert_eq!(entries[1]["step_index"], 1);
    assert_eq!(entries[1]["finish_reason"], "stop");

    for entry in &entries {
        assert_eq!(entry["model_id"], "telemetry-model");
        assert_eq!(entry["provider_id"], "scripted");
        assert_eq!(entry["attempt"], 1);
        assert_eq!(entry["ok"], true);
        assert!(entry["error"].is_null());
        assert!(entry["usage"].is_object());
        assert!(
            entry["prefix_digest"]
                .as_str()
                .is_some_and(|digest| digest.len() == 64)
        );
        let request_cas = &entry["request_cas"];
        let wire_cas = &entry["wire_request_cas"];
        assert!(request_cas["blake3"].is_string());
        assert!(
            wire_cas["blake3"].is_string(),
            "router previewer must record wire request"
        );
        let request_hash = request_cas["blake3"].as_str().unwrap();
        let wire_hash = wire_cas["blake3"].as_str().unwrap();
        assert!(
            runtime
                .engine()
                .cas()
                .get_bytes(request_hash)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            runtime
                .engine()
                .cas()
                .get_bytes(wire_hash)
                .await
                .unwrap()
                .is_some()
        );
    }

    let scoped = Principal {
        actor_id: "scoped-viewer".into(),
        role: PrincipalRole::Viewer,
        scope: PrincipalScope::Thread {
            thread_id: thread_id.clone(),
        },
        invite_id: None,
    };
    let request_hash = entries[0]["request_cas"]["blake3"].as_str().unwrap();
    let frame = dispatcher
        .handle_rpc_as(
            HostRequestEnvelope {
                request_id: "read-request".into(),
                request: HostRequest::ReadCasBlob {
                    blake3: request_hash.into(),
                    thread_id: Some(thread_id.clone()),
                    offset: None,
                    tail_bytes: None,
                    max_bytes: None,
                },
            },
            &scoped,
        )
        .await;
    let response: ReadCasBlobResponse = match frame {
        HostFrame::Response {
            ok: true,
            result: Some(value),
            ..
        } => serde_json::from_value(value).expect("decode read cas response"),
        other => panic!("scoped cas read failed: {other:?}"),
    };
    assert!(!response.truncated);
    assert!(
        !response.content.contains(INTERNAL_CALL_CTX_KEY),
        "persisted request must not leak internal ctx"
    );
    let persisted: LlmRequest =
        serde_json::from_str(&response.content).expect("read back full LlmRequest");
    assert_eq!(persisted.fingerprint.model_id, "telemetry-model");
    assert!(!persisted.messages.is_empty());
    assert!(
        !persisted
            .provider_options
            .contains_key(INTERNAL_CALL_CTX_KEY)
    );

    let wire_hash = entries[0]["wire_request_cas"]["blake3"].as_str().unwrap();
    let wire_frame = dispatcher
        .handle_rpc_as(
            HostRequestEnvelope {
                request_id: "read-wire".into(),
                request: HostRequest::ReadCasBlob {
                    blake3: wire_hash.into(),
                    thread_id: Some(thread_id.clone()),
                    offset: None,
                    tail_bytes: None,
                    max_bytes: None,
                },
            },
            &scoped,
        )
        .await;
    let wire_response: ReadCasBlobResponse = match wire_frame {
        HostFrame::Response {
            ok: true,
            result: Some(value),
            ..
        } => serde_json::from_value(value).expect("decode read cas response"),
        other => panic!("scoped wire cas read failed: {other:?}"),
    };
    let wire_json: serde_json::Value =
        serde_json::from_str(&wire_response.content).expect("wire preview must be json");
    assert_eq!(wire_json["model"], "telemetry-model");

    assert_eq!(
        epoch_projector.drift_warning_count(),
        0,
        "telemetry ctx injection must not trigger prefix drift warnings"
    );
}

#[tokio::test]
async fn telemetry_decorator_strips_internal_ctx_and_redacts_secrets() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let data_dir = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(ScriptedProvider::new(vec![ProviderReply::Ok(
        stop_response("mock-model", "secret-handled"),
    )]));
    let mut cfg = base_config(&data_dir, &clock, provider.clone());

    let providers_ext = cfg
        .default_config
        .extensions
        .entry(PROVIDER_EXTENSIONS_NAMESPACE.to_owned())
        .or_insert_with(|| serde_json::json!({}));
    providers_ext.as_object_mut().unwrap().insert(
        "provider_options".into(),
        serde_json::json!({
            "api_key": "sk-live-secret-value",
            "reasoning_effort": "high",
            "x-api-key": "sk-ant-hyphen-secret",
            "authorization": "Bearer super-secret-header",
            "x-auth-token": "hyphen-auth-token",
            "nested": {
                "secret_token": "nested-secret-token",
                "budget_tokens": 2048
            }
        }),
    );
    cfg.extensions.wire_request_previewer = Some(Arc::new(|req: &LlmRequest| {
        Some(serde_json::json!({
            "max_tokens": 4096,
            "max_output_tokens": 2048,
            "provider_options": &req.provider_options,
            "headers": {
                "Authorization": "Bearer raw-wire-secret-value",
                "x-api-key": "sk-ant-wire-secret"
            }
        }))
    }));

    let (runtime, _dispatcher, thread_id) = boot_and_run_single(cfg, &project).await;

    let seen = provider.seen();
    assert_eq!(seen.len(), 1);
    assert!(
        !seen[0].provider_options.contains_key(INTERNAL_CALL_CTX_KEY),
        "inner provider must never receive the internal ctx key"
    );
    assert_eq!(seen[0].provider_options["api_key"], "sk-live-secret-value");
    assert_eq!(seen[0].provider_options["reasoning_effort"], "high");
    assert_eq!(
        seen[0].provider_options["nested"]["secret_token"],
        "nested-secret-token"
    );

    let facts = read_facts(&runtime, &thread_id).await;
    let entries = trace_entries(&facts);
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry["reasoning_effort"], "high");
    let request_hash = entry["request_cas"]["blake3"].as_str().unwrap();
    let wire_hash = entry["wire_request_cas"]["blake3"].as_str().unwrap();
    let request_bytes = runtime
        .engine()
        .cas()
        .get_bytes(request_hash)
        .await
        .unwrap()
        .expect("request cas exists");
    let wire_bytes = runtime
        .engine()
        .cas()
        .get_bytes(wire_hash)
        .await
        .unwrap()
        .expect("wire request cas exists");

    let request_text = String::from_utf8(request_bytes.clone()).unwrap();
    assert!(!request_text.contains(INTERNAL_CALL_CTX_KEY));
    assert!(!request_text.contains("sk-live-secret-value"));
    assert!(!request_text.contains("sk-ant-hyphen-secret"));
    assert!(!request_text.contains("super-secret-header"));
    assert!(!request_text.contains("hyphen-auth-token"));
    assert!(!request_text.contains("nested-secret-token"));
    let request_json: serde_json::Value = serde_json::from_slice(&request_bytes).unwrap();
    assert_eq!(request_json["provider_options"]["api_key"], "[REDACTED]");
    assert_eq!(request_json["provider_options"]["x-api-key"], "[REDACTED]");
    assert_eq!(
        request_json["provider_options"]["authorization"],
        "[REDACTED]"
    );
    assert_eq!(
        request_json["provider_options"]["x-auth-token"],
        "[REDACTED]"
    );
    assert_eq!(
        request_json["provider_options"]["nested"]["secret_token"],
        "[REDACTED]"
    );
    assert_eq!(
        request_json["provider_options"]["nested"]["budget_tokens"],
        2048
    );

    let wire_text = String::from_utf8(wire_bytes.clone()).unwrap();
    assert!(!wire_text.contains(INTERNAL_CALL_CTX_KEY));
    assert!(!wire_text.contains("sk-live-secret-value"));
    assert!(!wire_text.contains("sk-ant-hyphen-secret"));
    assert!(!wire_text.contains("sk-ant-wire-secret"));
    assert!(!wire_text.contains("raw-wire-secret-value"));
    assert!(!wire_text.contains("hyphen-auth-token"));
    assert!(!wire_text.contains("nested-secret-token"));
    let wire_json: serde_json::Value = serde_json::from_slice(&wire_bytes).unwrap();
    assert_eq!(wire_json["max_tokens"], 4096);
    assert_eq!(wire_json["max_output_tokens"], 2048);
    assert_eq!(wire_json["provider_options"]["api_key"], "[REDACTED]");
    assert_eq!(wire_json["provider_options"]["x-api-key"], "[REDACTED]");
    assert_eq!(wire_json["provider_options"]["x-auth-token"], "[REDACTED]");
    assert_eq!(
        wire_json["provider_options"]["nested"]["secret_token"],
        "[REDACTED]"
    );
    assert_eq!(
        wire_json["provider_options"]["nested"]["budget_tokens"],
        2048
    );
    assert_eq!(wire_json["headers"]["Authorization"], "[REDACTED]");
    assert_eq!(wire_json["headers"]["x-api-key"], "[REDACTED]");
}

#[tokio::test]
async fn telemetry_records_retry_attempts_and_skips_unattributed_calls() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let data_dir = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(ScriptedProvider::new(vec![
        ProviderReply::Transient("temporary overload".into()),
        ProviderReply::Ok(stop_response("mock-model", "recovered")),
    ]));
    let cfg = base_config(&data_dir, &clock, provider.clone());

    let (runtime, _dispatcher, thread_id) = boot_and_run_single(cfg, &project).await;
    let facts = read_facts(&runtime, &thread_id).await;
    let entries = trace_entries(&facts);
    assert_eq!(entries.len(), 2, "retry must produce two trace records");
    assert_eq!(entries[0]["attempt"], 1);
    assert_eq!(entries[0]["ok"], false);
    assert!(entries[0]["error"].as_str().is_some());
    assert!(entries[0]["finish_reason"].is_null());
    assert!(entries[0]["usage"].is_null());
    assert_eq!(entries[1]["attempt"], 2);
    assert_eq!(entries[1]["ok"], true);
    assert!(entries[1]["error"].is_null());
    assert_eq!(entries[1]["finish_reason"], "stop");
    assert!(entries[1]["usage"].is_object());

    let counting = Arc::new(RecordingSink::new("counting"));
    let inner = Arc::new(ScriptedProvider::new(vec![ProviderReply::Ok(
        stop_response("direct-model", "ok"),
    )]));
    let decorated = TelemetryProviderDecorator::new(
        inner.clone(),
        clock.clone(),
        None,
        vec![Arc::clone(&counting) as Arc<dyn TelemetrySink>],
    );
    let (delta_tx, _delta_rx) = mpsc::channel(4);
    let result = decorated
        .complete(
            bare_llm_request("direct-model"),
            delta_tx,
            CancellationToken::new(),
        )
        .await;
    assert!(result.is_ok());
    assert!(
        counting.records().is_empty(),
        "calls without attribution ctx must not reach any sink"
    );
    assert_eq!(inner.seen().len(), 1);
    assert!(
        !inner.seen()[0]
            .provider_options
            .contains_key(INTERNAL_CALL_CTX_KEY)
    );
}

#[tokio::test]
async fn local_debug_telemetry_disabled_writes_no_trace_facts() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(ScriptedProvider::new(vec![ProviderReply::Ok(
        stop_response("mock-model", "done"),
    )]));
    let mut cfg = base_config(&dir.path().join("data_a"), &clock, provider.clone());
    cfg.local_debug_telemetry = false;
    let (runtime, _dispatcher, thread_id) = boot_and_run_single(cfg, &project).await;
    let facts = read_facts(&runtime, &thread_id).await;
    assert!(
        trace_entries(&facts).is_empty(),
        "local_debug_telemetry=false must not write trace facts"
    );
    assert!(
        !provider.seen()[0]
            .provider_options
            .contains_key(INTERNAL_CALL_CTX_KEY),
        "provider decorator must still strip internal ctx when sinks are empty"
    );

    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(ScriptedProvider::new(vec![ProviderReply::Ok(
        stop_response("mock-model", "done"),
    )]));
    let mut cfg = base_config(&dir.path().join("data_b"), &clock, provider);
    cfg.default_config.extensions.insert(
        "telemetry".into(),
        serde_json::json!({"local_debug": false}),
    );
    let (runtime, _dispatcher, thread_id) = boot_and_run_single(cfg, &project).await;
    let facts = read_facts(&runtime, &thread_id).await;
    assert!(
        trace_entries(&facts).is_empty(),
        "extensions.telemetry.local_debug=false must not write trace facts"
    );
}

#[tokio::test]
async fn include_wire_request_toggle_controls_wire_request_cas() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(ScriptedProvider::new(vec![ProviderReply::Ok(
        stop_response("mock-model", "done"),
    )]));
    let mut cfg = base_config(&dir.path().join("data_a"), &clock, provider);
    cfg.extensions.wire_request_previewer = Some(Arc::new(|req: &LlmRequest| {
        Some(serde_json::json!({ "model": &req.fingerprint.model_id }))
    }));
    cfg.include_wire_request = false;
    let (runtime, _dispatcher, thread_id) = boot_and_run_single(cfg, &project).await;
    let facts = read_facts(&runtime, &thread_id).await;
    let entries = trace_entries(&facts);
    assert_eq!(entries.len(), 1);
    assert!(entries[0]["request_cas"]["blake3"].is_string());
    assert!(entries[0]["wire_request_cas"].is_null());

    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(ScriptedProvider::new(vec![ProviderReply::Ok(
        stop_response("mock-model", "done"),
    )]));
    let mut cfg = base_config(&dir.path().join("data_b"), &clock, provider);
    cfg.extensions.wire_request_previewer = Some(Arc::new(|req: &LlmRequest| {
        Some(serde_json::json!({ "model": &req.fingerprint.model_id }))
    }));
    cfg.default_config.extensions.insert(
        "telemetry".into(),
        serde_json::json!({"include_wire_request": false}),
    );
    let (runtime, _dispatcher, thread_id) = boot_and_run_single(cfg, &project).await;
    let facts = read_facts(&runtime, &thread_id).await;
    let entries = trace_entries(&facts);
    assert_eq!(entries.len(), 1);
    assert!(entries[0]["request_cas"]["blake3"].is_string());
    assert!(entries[0]["wire_request_cas"].is_null());
}

#[tokio::test]
async fn custom_telemetry_sink_receives_records_and_fault_does_not_abort_turn() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let data_dir = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(ScriptedProvider::new(vec![ProviderReply::Ok(
        stop_response("mock-model", "done"),
    )]));

    let recording = Arc::new(RecordingSink::new("recording"));
    let shared_storage: Arc<dyn CasStore> = Arc::new(SqliteStorage::open(&data_dir).unwrap());
    let unbound_local = Arc::new(LocalDebugTelemetrySink::new(
        Arc::clone(&shared_storage),
        clock.clone(),
        true,
    ));
    let failing_local = Arc::new(LocalDebugTelemetrySink::new(
        Arc::new(FailingCasStore),
        clock.clone(),
        true,
    ));
    let mut cfg = base_config(&data_dir, &clock, provider.clone());
    let recording_sink: Arc<dyn TelemetrySink> = recording.clone();
    let unbound_sink: Arc<dyn TelemetrySink> = unbound_local;
    let failing_sink: Arc<dyn TelemetrySink> = failing_local;
    cfg.extensions.telemetry_sinks.push(recording_sink);
    cfg.extensions.telemetry_sinks.push(unbound_sink);
    cfg.extensions.telemetry_sinks.push(failing_sink);

    let (runtime, _dispatcher, thread_id) = boot_and_run_single(cfg, &project).await;

    let records = recording.records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.ctx.thread_id, thread_id);
    assert_eq!(record.attempt, 1);
    assert_eq!(record.provider_id, "scripted");
    assert_eq!(record.request.fingerprint.model_id, "unconfigured");
    let response = record.response.as_ref().expect("response summary");
    assert_eq!(response.finish_reason, FinishReason::Stop);
    assert!(record.error.is_none());
    assert!(record.wire_request.is_none());

    let facts = read_facts(&runtime, &thread_id).await;
    let completed = facts
        .iter()
        .any(|fact| matches!(decode_fact(fact), Fact::TurnCompleted { .. }));
    assert!(completed, "turn must still settle after sink faults");
    assert_eq!(
        trace_entries(&facts).len(),
        1,
        "only the bound local debug sink may commit a trace fact"
    );
    let thread = runtime
        .engine()
        .store()
        .get_thread(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(thread.status, ThreadStatus::Idle);
    assert!(
        !provider.seen()[0]
            .provider_options
            .contains_key(INTERNAL_CALL_CTX_KEY)
    );
}
