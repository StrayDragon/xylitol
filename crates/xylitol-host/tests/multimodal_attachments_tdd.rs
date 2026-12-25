//! 多模态附件端到端 TDD：CAS 暂存防线、作用域归属、Provider 懒读编码与模态能力位透出。
//!
//! 全程使用 `TempDir` 与内嵌 mock HTTP 上游，不依赖墙钟睡眠或进程级环境变量。

use async_trait::async_trait;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine as _;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::{Clock, ManualClock};
use xylitol_host::*;
use xylitol_providers::ModelCatalog;
use xylitol_sdk::*;

const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01";
const PDF_BYTES: &[u8] = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n";
const VIDEO_BYTES: &[u8] = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom";

struct FixedProvider {
    reply: Mutex<Option<LlmResponse>>,
}

impl FixedProvider {
    fn new() -> Self {
        Self {
            reply: Mutex::new(Some(LlmResponse {
                model_id: "fixed".into(),
                assistant_text: "ok".into(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            })),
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
            .reply
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| LlmResponse {
                model_id: "fixed".into(),
                assistant_text: "ok".into(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            }))
    }
}

#[derive(Clone)]
struct MockCaptureState {
    captured: Arc<Mutex<Option<Value>>>,
    sse_payload: Arc<String>,
}

async fn mock_sse_handler(
    State(state): State<MockCaptureState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    *state.captured.lock().unwrap() = Some(body);
    (
        StatusCode::OK,
        [("content-type", "text/event-stream")],
        (*state.sse_payload).clone(),
    )
        .into_response()
}

async fn spawn_mock_server(path: &str, sse: String) -> (String, Arc<Mutex<Option<Value>>>) {
    let captured = Arc::new(Mutex::new(None));
    let state = MockCaptureState {
        captured: Arc::clone(&captured),
        sse_payload: Arc::new(sse),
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

fn base_config(data_dir: &Path) -> HostConfig {
    let mut cfg = HostConfig::new(data_dir);
    cfg.extensions.clock = Some(Arc::new(ManualClock::new(1_700_000_000_000)) as Arc<dyn Clock>);
    cfg.retry_base_backoff = Duration::ZERO;
    cfg
}

async fn boot_runtime(cfg: HostConfig) -> Arc<HostRuntime> {
    Arc::new(HostRuntime::boot(cfg).await.expect("boot host"))
}

fn rpc_envelope(request: HostRequest) -> HostRequestEnvelope {
    HostRequestEnvelope {
        request_id: "test".into(),
        request,
    }
}

fn expect_ok(frame: HostFrame) -> Value {
    match frame {
        HostFrame::Response {
            ok: true, result, ..
        } => result.unwrap_or(Value::Null),
        other => panic!("expected ok frame, got: {other:?}"),
    }
}

fn expect_err(frame: HostFrame) -> String {
    match frame {
        HostFrame::Response {
            ok: false, error, ..
        } => error.unwrap_or_default(),
        other => panic!("expected error frame, got: {other:?}"),
    }
}

async fn create_thread(
    dispatcher: &HostDispatcher,
    project: &Path,
    session: &str,
) -> AttachThreadResponse {
    let value = expect_ok(
        dispatcher
            .handle_rpc(rpc_envelope(HostRequest::OpenOrAttachThread {
                project_root: project.to_path_buf(),
                worktree_path: None,
                session_id: Some(SessionId::from(session)),
                thread_id: None,
                title: Some("multimodal".into()),
                initial_goal: Some("multimodal".into()),
            }))
            .await,
    );
    serde_json::from_value(value).expect("decode attach response")
}

async fn put_blob_as(
    dispatcher: &HostDispatcher,
    principal: &Principal,
    bytes: &[u8],
    mime: &str,
) -> CasRef {
    let data_base64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let value = expect_ok(
        dispatcher
            .handle_rpc_as(
                rpc_envelope(HostRequest::PutCasBlob {
                    data_base64,
                    content_type: mime.into(),
                    filename: None,
                }),
                principal,
            )
            .await,
    );
    let response: PutCasBlobResponse = serde_json::from_value(value).expect("decode put response");
    response.cas_ref
}

async fn submit_and_wait(
    runtime: &Arc<HostRuntime>,
    dispatcher: &HostDispatcher,
    principal: &Principal,
    thread_id: &ThreadId,
    content: &str,
    attachments: Vec<CasRef>,
) {
    let frame = dispatcher
        .handle_rpc_as(
            rpc_envelope(HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: content.into(),
                attachments,
                source: "test".into(),
                idempotency_key: None,
            }),
            principal,
        )
        .await;
    expect_ok(frame);
    tokio::time::timeout(
        Duration::from_secs(10),
        runtime.engine().wait_turn_idle(thread_id),
    )
    .await
    .expect("turn did not settle");
}

async fn read_trace_entries(runtime: &HostRuntime, thread_id: &ThreadId) -> Vec<Value> {
    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(thread_id, 0, 10_000)
        .await
        .expect("read facts");
    facts
        .into_iter()
        .filter_map(|stored| {
            let fact: Fact = serde_json::from_value(stored.payload_json).ok()?;
            match fact {
                Fact::ExtensionFact {
                    namespace,
                    ext_type,
                    data,
                    ..
                } if namespace == DEBUG_LLM_TRACE_NAMESPACE
                    && ext_type == DEBUG_LLM_TRACE_EXT_TYPE =>
                {
                    Some(data)
                }
                _ => None,
            }
        })
        .collect()
}

fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for child in map.values() {
                collect_strings(child, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_strings(child, out);
            }
        }
        Value::String(text) => out.push(text.clone()),
        _ => {}
    }
}

fn find_typed<'a>(value: &'a Value, ty: &str, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some(ty) {
                out.push(value);
            }
            for child in map.values() {
                find_typed(child, ty, out);
            }
        }
        Value::Array(items) => {
            for child in items {
                find_typed(child, ty, out);
            }
        }
        _ => {}
    }
}

fn model_view<'a>(response: &'a ListModelsResponse, model_id: &str) -> &'a ModelCatalogView {
    response
        .models
        .iter()
        .find(|view| view.model_id == model_id)
        .unwrap_or_else(|| panic!("model `{model_id}` missing from list"))
}

#[tokio::test]
async fn put_cas_blob_enforces_role_mime_and_size_limits() {
    let dir = TempDir::new().unwrap();
    let runtime = boot_runtime(base_config(&dir.path().join("data"))).await;
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let viewer = Principal::viewer("viewer_1");
    let viewer_frame = dispatcher
        .handle_rpc_as(
            rpc_envelope(HostRequest::PutCasBlob {
                data_base64: base64::engine::general_purpose::STANDARD.encode(b"hello"),
                content_type: "image/png".into(),
                filename: None,
            }),
            &viewer,
        )
        .await;
    let viewer_err = expect_err(viewer_frame);
    assert!(
        viewer_err.starts_with("forbidden:"),
        "viewer should be rejected: {viewer_err}"
    );

    let admin = Principal::local_admin();
    let bad_mime = dispatcher
        .handle_rpc_as(
            rpc_envelope(HostRequest::PutCasBlob {
                data_base64: base64::engine::general_purpose::STANDARD.encode(b"hello"),
                content_type: "application/x-msdownload".into(),
                filename: None,
            }),
            &admin,
        )
        .await;
    let bad_mime_err = expect_err(bad_mime);
    assert!(
        bad_mime_err.starts_with("invalid content_type:"),
        "invalid mime should be rejected: {bad_mime_err}"
    );

    let rough_limit = (PUT_CAS_BLOB_MAX_BYTES / 3 + 2) * 4;
    let oversized = "A".repeat(rough_limit + 1);
    let oversize_frame = dispatcher
        .handle_rpc_as(
            rpc_envelope(HostRequest::PutCasBlob {
                data_base64: oversized,
                content_type: "image/png".into(),
                filename: None,
            }),
            &admin,
        )
        .await;
    let oversize_err = expect_err(oversize_frame);
    assert!(
        oversize_err.contains("exceeds"),
        "oversized payload should be rejected: {oversize_err}"
    );

    let cas_ref = put_blob_as(&dispatcher, &admin, PNG_BYTES, "image/png").await;
    assert_eq!(cas_ref.content_type, "image/png");
    assert_eq!(cas_ref.byte_len, PNG_BYTES.len() as u64);
    assert_eq!(cas_ref.blake3.len(), 64);
    let stored = runtime
        .engine()
        .cas()
        .get_bytes(&cas_ref.blake3)
        .await
        .expect("read cas")
        .expect("cas blob exists");
    assert_eq!(stored, PNG_BYTES);
    assert!(runtime.is_attachment_staged_by(&cas_ref.blake3, "local"));
}

#[tokio::test]
async fn scoped_principal_cannot_submit_unstaged_foreign_cas_hash() {
    let dir = TempDir::new().unwrap();
    let project_a = dir.path().join("proj_a");
    let project_b = dir.path().join("proj_b");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();
    let mut cfg = base_config(&dir.path().join("data"));
    cfg.extensions.provider = Some(Arc::new(FixedProvider::new()));
    let runtime = boot_runtime(cfg).await;
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let admin = Principal::local_admin();
    let thread_a = create_thread(&dispatcher, &project_a, "sess_a")
        .await
        .thread
        .thread_id;
    let thread_b = create_thread(&dispatcher, &project_b, "sess_b")
        .await
        .thread
        .thread_id;

    // ~keep 线程 A 经本地主体提交把对象哈希写入自身事实的 cas_refs，形成线程归属。
    let foreign = runtime
        .engine()
        .cas()
        .put_bytes(PNG_BYTES, "image/png")
        .await
        .expect("seed cas");
    assert!(
        !runtime.is_attachment_staged_by(&foreign.blake3, "guest_1"),
        "seeded blob must not be staged by scoped guest"
    );
    submit_and_wait(
        &runtime,
        &dispatcher,
        &admin,
        &thread_a,
        "thread a attachment",
        vec![foreign.clone()],
    )
    .await;

    let guest = Principal {
        actor_id: "guest_1".into(),
        role: PrincipalRole::Participant,
        scope: PrincipalScope::Thread {
            thread_id: thread_b.clone(),
        },
        invite_id: None,
    };
    let rejected = dispatcher
        .handle_rpc_as(
            rpc_envelope(HostRequest::SubmitInput {
                thread_id: thread_b.clone(),
                content: "foreign attachment".into(),
                attachments: vec![foreign.clone()],
                source: "test".into(),
                idempotency_key: None,
            }),
            &guest,
        )
        .await;
    let rejected_err = expect_err(rejected);
    assert_eq!(
        rejected_err,
        "forbidden: attachment not staged by principal or owned by thread"
    );

    let staged = put_blob_as(&dispatcher, &guest, PNG_BYTES, "image/png").await;
    assert_eq!(staged.blake3, foreign.blake3);
    assert!(runtime.is_attachment_staged_by(&staged.blake3, "guest_1"));
    submit_and_wait(
        &runtime,
        &dispatcher,
        &guest,
        &thread_b,
        "staged attachment",
        vec![staged],
    )
    .await;
}

const OPENAI_SSE: &str = concat!(
    "event: response.output_text.delta\n",
    "data: {\"type\":\"response.output_text.delta\",\"sequence_number\":1,\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"done\"}\n\n",
    "event: response.completed\n",
    "data: {\"type\":\"response.completed\",\"sequence_number\":2,\"response\":{\"id\":\"resp_1\",\"object\":\"response\",\"created_at\":1700000000,\"status\":\"completed\",\"model\":\"gpt-5.4\",\"output\":[{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"done\",\"annotations\":[]}]}],\"usage\":{\"input_tokens\":10,\"input_tokens_details\":{\"cached_tokens\":0},\"output_tokens\":1,\"output_tokens_details\":{\"reasoning_tokens\":0},\"total_tokens\":11}}}\n\n",
);

#[tokio::test]
async fn openai_responses_sends_base64_image_and_pdf_from_cas_and_degrades_video() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let (base, captured) = spawn_mock_server("/v1/responses", OPENAI_SSE.into()).await;
    let yaml = format!(
        r#"
schema_version: 1
default_provider: local_openai
default_model: gpt-5.4

providers:
  local_openai:
    dialect: openai_responses
    base_url: "{base}/v1"
    api_key: "sk-test"

models:
  gpt-5.4:
    provider: local_openai
    profile: neutral
"#
    );
    let mut cfg = base_config(&dir.path().join("data"));
    cfg.configure_providers_yaml(&yaml, None, Arc::new(ModelCatalog::builtin()), |_| {
        Some("sk-test".into())
    })
    .expect("configure providers");
    let runtime = boot_runtime(cfg).await;
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let admin = Principal::local_admin();
    let thread_id = create_thread(&dispatcher, &project, "sess_openai")
        .await
        .thread
        .thread_id;

    let png = put_blob_as(&dispatcher, &admin, PNG_BYTES, "image/png").await;
    let pdf = put_blob_as(&dispatcher, &admin, PDF_BYTES, "application/pdf").await;
    let video = put_blob_as(&dispatcher, &admin, VIDEO_BYTES, "video/mp4").await;
    submit_and_wait(
        &runtime,
        &dispatcher,
        &admin,
        &thread_id,
        "describe the attachments",
        vec![png.clone(), pdf.clone(), video],
    )
    .await;

    let body = captured
        .lock()
        .unwrap()
        .clone()
        .expect("mock captured OpenAI request");
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(PNG_BYTES);
    let pdf_b64 = base64::engine::general_purpose::STANDARD.encode(PDF_BYTES);

    let mut images = Vec::new();
    find_typed(&body, "input_image", &mut images);
    let image_urls: Vec<&str> = images
        .iter()
        .filter_map(|block| block["image_url"].as_str())
        .collect();
    assert!(
        image_urls.contains(&format!("data:image/png;base64,{png_b64}").as_str()),
        "missing base64 PNG input_image: {image_urls:?}"
    );

    let mut files = Vec::new();
    find_typed(&body, "input_file", &mut files);
    let file_datas: Vec<&str> = files
        .iter()
        .filter_map(|block| block["file_data"].as_str())
        .collect();
    assert!(
        file_datas.contains(&format!("data:application/pdf;base64,{pdf_b64}").as_str()),
        "missing base64 PDF input_file: {file_datas:?}"
    );

    let mut strings = Vec::new();
    collect_strings(&body, &mut strings);
    assert!(
        strings
            .iter()
            .any(|text| text.contains("attachment omitted") && text.contains("video/mp4")),
        "video attachment should degrade to an omitted placeholder: {strings:?}"
    );

    let entries = read_trace_entries(&runtime, &thread_id).await;
    assert!(!entries.is_empty(), "expected debug.llm_trace entries");
    let request_hash = entries[0]["request_cas"]["blake3"]
        .as_str()
        .expect("request_cas.blake3");
    let request_bytes = runtime
        .engine()
        .cas()
        .get_bytes(request_hash)
        .await
        .expect("read request cas")
        .expect("request cas blob exists");
    let request_text = String::from_utf8_lossy(&request_bytes).into_owned();
    assert!(request_text.contains(&png.blake3));
    assert!(request_text.contains(&pdf.blake3));
    assert!(
        !request_text.contains(&png_b64),
        "request CAS must store CasRef only, never raw PNG base64"
    );
    assert!(
        !request_text.contains(&pdf_b64),
        "request CAS must store CasRef only, never raw PDF base64"
    );
}

const ANTHROPIC_SSE: &str = concat!(
    "event: message_start\n",
    "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_01\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"model\":\"claude-sonnet-4-6\",\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":10,\"cache_creation_input_tokens\":0,\"cache_read_input_tokens\":0,\"output_tokens\":1}}}\n\n",
    "event: content_block_start\n",
    "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
    "event: content_block_delta\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"done\"}}\n\n",
    "event: content_block_stop\n",
    "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
    "event: message_delta\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":2}}\n\n",
    "event: message_stop\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

#[tokio::test]
async fn anthropic_messages_sends_base64_image_and_pdf_blocks_from_cas() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let (base, captured) = spawn_mock_server("/v1/messages", ANTHROPIC_SSE.into()).await;
    let yaml = format!(
        r#"
schema_version: 1
default_provider: local_anthropic
default_model: claude-sonnet-4-6

providers:
  local_anthropic:
    dialect: anthropic_messages
    base_url: "{base}"
    api_key: "sk-ant-test"

models:
  claude-sonnet-4-6:
    provider: local_anthropic
    profile: neutral
"#
    );
    let mut cfg = base_config(&dir.path().join("data"));
    cfg.configure_providers_yaml(&yaml, None, Arc::new(ModelCatalog::builtin()), |_| {
        Some("sk-ant-test".into())
    })
    .expect("configure providers");
    let runtime = boot_runtime(cfg).await;
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let admin = Principal::local_admin();
    let thread_id = create_thread(&dispatcher, &project, "sess_anthropic")
        .await
        .thread
        .thread_id;

    let png = put_blob_as(&dispatcher, &admin, PNG_BYTES, "image/png").await;
    let pdf = put_blob_as(&dispatcher, &admin, PDF_BYTES, "application/pdf").await;
    let video = put_blob_as(&dispatcher, &admin, VIDEO_BYTES, "video/mp4").await;
    submit_and_wait(
        &runtime,
        &dispatcher,
        &admin,
        &thread_id,
        "describe the attachments",
        vec![png, pdf, video],
    )
    .await;

    let body = captured
        .lock()
        .unwrap()
        .clone()
        .expect("mock captured Anthropic request");
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(PNG_BYTES);
    let pdf_b64 = base64::engine::general_purpose::STANDARD.encode(PDF_BYTES);

    let mut images = Vec::new();
    find_typed(&body, "image", &mut images);
    assert!(
        images.iter().any(|block| {
            block["source"]["type"] == "base64"
                && block["source"]["media_type"] == "image/png"
                && block["source"]["data"] == png_b64.as_str()
        }),
        "missing base64 image block: {images:?}"
    );

    let mut documents = Vec::new();
    find_typed(&body, "document", &mut documents);
    assert!(
        documents.iter().any(|block| {
            block["source"]["type"] == "base64"
                && block["source"]["media_type"] == "application/pdf"
                && block["source"]["data"] == pdf_b64.as_str()
        }),
        "missing base64 document block: {documents:?}"
    );

    let mut strings = Vec::new();
    collect_strings(&body, &mut strings);
    assert!(
        strings
            .iter()
            .any(|text| text.contains("attachment omitted") && text.contains("video/mp4")),
        "video attachment should degrade to an omitted placeholder: {strings:?}"
    );
}

#[tokio::test]
async fn list_models_exposes_catalog_and_yaml_override_modalities() {
    let dir = TempDir::new().unwrap();
    let yaml = r#"
schema_version: 1
default_provider: local_openai
default_model: gpt-5.4

providers:
  local_openai:
    dialect: openai_responses
    base_url: "http://127.0.0.1:1"
    api_key: "sk-test"
  local_anthropic:
    dialect: anthropic_messages
    base_url: "http://127.0.0.1:1"
    api_key: "sk-ant-test"

models:
  gpt-5.4:
    provider: local_openai
  claude-sonnet-4-6:
    provider: local_anthropic
  video-capable:
    like: claude-sonnet-4-6
    modalities:
      image: true
      pdf: true
      audio: false
      video: true
"#;
    let mut cfg = base_config(&dir.path().join("data"));
    cfg.configure_providers_yaml(yaml, None, Arc::new(ModelCatalog::builtin()), |_| {
        Some("sk-test".into())
    })
    .expect("configure providers");
    let runtime = boot_runtime(cfg).await;
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let value = expect_ok(
        dispatcher
            .handle_rpc(rpc_envelope(HostRequest::ListModels { thread_id: None }))
            .await,
    );
    let response: ListModelsResponse = serde_json::from_value(value).expect("decode models");

    for model_id in ["claude-sonnet-4-6", "gpt-5.4"] {
        let modalities = &model_view(&response, model_id).modalities;
        assert!(modalities.image, "{model_id} should support image");
        assert!(modalities.pdf, "{model_id} should support pdf");
        assert!(!modalities.video, "{model_id} should not support video");
    }

    let overridden = &model_view(&response, "video-capable").modalities;
    assert!(overridden.image);
    assert!(overridden.pdf);
    assert!(overridden.video, "YAML modalities override should apply");
}

#[tokio::test]
async fn uncataloged_like_and_yaml_disabled_modalities_control_wire_encoding() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let (base, captured) = spawn_mock_server("/v1/responses", OPENAI_SSE.into()).await;
    let yaml = format!(
        r#"
schema_version: 1
default_provider: local_openai
default_model: gpt-5.4-mini

providers:
  local_openai:
    dialect: openai_responses
    base_url: "{base}/v1"
    api_key: "sk-test"

models:
  gpt-5.4-mini:
    provider: local_openai
    profile: neutral
  sonnet-alias:
    like: claude-sonnet-4-6
    provider: local_openai
  pdf-disabled:
    provider: local_openai
    profile: neutral
    modalities:
      image: true
      pdf: false
      audio: false
      video: false
"#
    );
    let mut cfg = base_config(&dir.path().join("data"));
    cfg.configure_providers_yaml(&yaml, None, Arc::new(ModelCatalog::builtin()), |_| {
        Some("sk-test".into())
    })
    .expect("configure providers");
    let runtime = boot_runtime(cfg).await;
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let admin = Principal::local_admin();

    let models_value = expect_ok(
        dispatcher
            .handle_rpc(rpc_envelope(HostRequest::ListModels { thread_id: None }))
            .await,
    );
    let models: ListModelsResponse = serde_json::from_value(models_value).expect("decode models");
    let alias_modalities = &model_view(&models, "sonnet-alias").modalities;
    assert!(
        alias_modalities.image && alias_modalities.pdf,
        "like target catalog modalities should inherit when YAML omits modalities"
    );

    let thread_id = create_thread(&dispatcher, &project, "sess_custom_mod")
        .await
        .thread
        .thread_id;
    let png = put_blob_as(&dispatcher, &admin, PNG_BYTES, "image/png").await;
    let pdf = put_blob_as(&dispatcher, &admin, PDF_BYTES, "application/pdf").await;

    // ~keep 未收录新模型默认放行标准图片与 PDF，避免被内置目录白名单误杀。
    submit_and_wait(
        &runtime,
        &dispatcher,
        &admin,
        &thread_id,
        "uncataloged model check",
        vec![png.clone(), pdf.clone()],
    )
    .await;
    let body_uncataloged = captured
        .lock()
        .unwrap()
        .take()
        .expect("captured uncataloged request");
    let mut images = Vec::new();
    find_typed(&body_uncataloged, "input_image", &mut images);
    let mut files = Vec::new();
    find_typed(&body_uncataloged, "input_file", &mut files);
    assert_eq!(images.len(), 1, "uncataloged model should send PNG");
    assert_eq!(files.len(), 1, "uncataloged model should send PDF");

    // ~keep YAML 显式关闭 pdf 后，实际发包层须同步降级 PDF 为占位文本并保留 PNG。
    expect_ok(
        dispatcher
            .handle_rpc(rpc_envelope(HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: "pdf-disabled".into(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::InPlace),
                dry_run: false,
            }))
            .await,
    );
    submit_and_wait(
        &runtime,
        &dispatcher,
        &admin,
        &thread_id,
        "yaml disabled pdf check",
        vec![png, pdf],
    )
    .await;
    let body_disabled = captured
        .lock()
        .unwrap()
        .take()
        .expect("captured pdf-disabled request");
    let mut disabled_images = Vec::new();
    find_typed(&body_disabled, "input_image", &mut disabled_images);
    let mut disabled_files = Vec::new();
    find_typed(&body_disabled, "input_file", &mut disabled_files);
    assert!(
        !disabled_images.is_empty(),
        "PNG should still be encoded when image=true"
    );
    assert!(
        disabled_files.is_empty(),
        "PDF should degrade when YAML explicitly sets pdf=false"
    );
    let mut texts = Vec::new();
    collect_strings(&body_disabled, &mut texts);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("attachment omitted") && text.contains("application/pdf")),
        "PDF should degrade to omitted placeholder: {texts:?}"
    );
}

#[tokio::test]
async fn submit_input_normalizes_and_validates_attachment_content_type() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let (base, captured) = spawn_mock_server("/v1/responses", OPENAI_SSE.into()).await;
    let yaml = format!(
        r#"
schema_version: 1
default_provider: local_openai
default_model: gpt-5.4

providers:
  local_openai:
    dialect: openai_responses
    base_url: "{base}/v1"
    api_key: "sk-test"

models:
  gpt-5.4:
    provider: local_openai
    profile: neutral
"#
    );
    let mut cfg = base_config(&dir.path().join("data"));
    cfg.configure_providers_yaml(&yaml, None, Arc::new(ModelCatalog::builtin()), |_| {
        Some("sk-test".into())
    })
    .expect("configure providers");
    let runtime = boot_runtime(cfg).await;
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let admin = Principal::local_admin();
    let thread_id = create_thread(&dispatcher, &project, "sess_mime_norm")
        .await
        .thread
        .thread_id;

    let mut bad_ref = put_blob_as(&dispatcher, &admin, PNG_BYTES, "image/png").await;
    bad_ref.content_type = "application/x-msdownload".into();
    let rejected = dispatcher
        .handle_rpc_as(
            rpc_envelope(HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: "bad mime".into(),
                attachments: vec![bad_ref.clone()],
                source: "test".into(),
                idempotency_key: None,
            }),
            &admin,
        )
        .await;
    let err = expect_err(rejected);
    assert!(
        err.starts_with("invalid content_type:"),
        "disallowed MIME in SubmitInput must be rejected: {err}"
    );

    let mut upper_ref = bad_ref;
    upper_ref.content_type = " IMAGE/PNG ".into();
    submit_and_wait(
        &runtime,
        &dispatcher,
        &admin,
        &thread_id,
        "uppercase mime",
        vec![upper_ref],
    )
    .await;
    let body = captured.lock().unwrap().take().expect("captured request");
    let mut images = Vec::new();
    find_typed(&body, "input_image", &mut images);
    assert_eq!(
        images.len(),
        1,
        "normalized IMAGE/PNG should encode as input_image"
    );
}
