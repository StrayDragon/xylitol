//! Surface 双轨验收测试：轨道 1 乐观锁与确定性投影（F2）、静默补丁注入与 CAS 溢出（F3）、
//! 帧票证与双重沙箱头（S5）。全程注入 `ManualClock` 与 `TempDir`，不依赖墙钟睡眠。

use async_trait::async_trait;
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::ManualClock;
use xylitol_host::*;
use xylitol_sdk::*;

struct RecordingProvider {
    seen: Mutex<Vec<LlmRequest>>,
}

impl RecordingProvider {
    fn new() -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
        }
    }

    fn requests(&self) -> Vec<LlmRequest> {
        self.seen.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelProvider for RecordingProvider {
    fn provider_id(&self) -> &str {
        "recording"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        self.seen.lock().unwrap().push(req.clone());
        Ok(LlmResponse {
            model_id: req.fingerprint.model_id.clone(),
            assistant_text: "完成".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        })
    }
}

async fn boot_host(
    dir: &TempDir,
) -> (
    Arc<HostRuntime>,
    Arc<ManualClock>,
    HostDispatcher,
    Arc<RecordingProvider>,
) {
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let provider = Arc::new(RecordingProvider::new());
    let dyn_provider: Arc<dyn ModelProvider> = provider.clone();
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.clock = Some(clock.clone());
    cfg.extensions.provider = Some(dyn_provider);
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot"));
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    (runtime, clock, dispatcher, provider)
}

fn envelope(request_id: &str, request: HostRequest) -> HostRequestEnvelope {
    HostRequestEnvelope {
        request_id: request_id.into(),
        request,
    }
}

async fn rpc_as(
    dispatcher: &HostDispatcher,
    principal: &Principal,
    request: HostRequest,
) -> HostFrame {
    dispatcher
        .handle_rpc_as(envelope("rpc", request), principal)
        .await
}

fn expect_ok(frame: HostFrame, context: &str) -> serde_json::Value {
    match frame {
        HostFrame::Response {
            ok: true, result, ..
        } => result.unwrap_or(serde_json::Value::Null),
        other => panic!("expected ok for {context}, got {other:?}"),
    }
}

fn expect_err(frame: HostFrame, context: &str) -> String {
    match frame {
        HostFrame::Response {
            ok: false,
            error: Some(err),
            ..
        } => err,
        other => panic!("expected error for {context}, got {other:?}"),
    }
}

async fn create_thread(dispatcher: &HostDispatcher, root: &Path) -> ThreadProjection {
    let value = expect_ok(
        rpc_as(
            dispatcher,
            &Principal::local_admin(),
            HostRequest::OpenOrAttachThread {
                project_root: root.to_path_buf(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_surface")),
                thread_id: None,
                title: Some("surface-thread".into()),
                initial_goal: None,
            },
        )
        .await,
        "create thread",
    );
    let attached: AttachThreadResponse = serde_json::from_value(value).expect("attach response");
    attached.thread
}

fn tool_context(runtime: &HostRuntime, thread: &ThreadProjection) -> ToolExecContext {
    let (delta_tx, _rx) = mpsc::channel(8);
    ToolExecContext {
        thread_id: thread.thread_id.clone(),
        correlation_id: CorrelationId::from("corr_surface_tool"),
        tool_call_id: ToolCallId::from("tc_surface_tool"),
        exec_idempotency_key: IdempotencyKey::from("surface:attempt:1"),
        effective_project_root: thread.effective_local_dir().to_path_buf(),
        exec_driver: runtime.engine().exec_driver().clone(),
        cas: runtime.engine().cas().clone(),
        delta_tx,
        cancel: CancellationToken::new(),
    }
}

async fn upsert_surface(
    runtime: &HostRuntime,
    thread: &ThreadProjection,
    arguments: serde_json::Value,
) -> SurfacePayload {
    let tool = SurfaceTool::new(Arc::clone(runtime.engine()));
    let output = tool
        .execute(tool_context(runtime, thread), arguments)
        .await
        .expect("surface tool upsert");
    match output {
        ToolExecOutput::Completed {
            is_error, output, ..
        } => {
            assert!(!is_error, "surface tool must succeed");
            serde_json::from_str(output.text_or_preview()).expect("surface payload json")
        }
        other => panic!("unexpected tool output: {other:?}"),
    }
}

async fn submit_input(dispatcher: &HostDispatcher, thread_id: &ThreadId, content: &str) {
    expect_ok(
        rpc_as(
            dispatcher,
            &Principal::local_admin(),
            HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: content.into(),
                attachments: vec![],
                source: "test".into(),
                idempotency_key: None,
            },
        )
        .await,
        "submit input",
    );
}

// ---- F2：轨道 1 确定性投影与乐观锁 ---- ~keep

#[tokio::test]
async fn f2_track1_projection_optimistic_lock_and_silent_patch() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let (runtime, _clock, dispatcher, provider) = boot_host(&dir).await;
    let thread = create_thread(&dispatcher, &proj).await;
    let thread_id = thread.thread_id.clone();

    let manifest = runtime.engine().build_tool_manifest();
    assert!(
        manifest
            .tools
            .iter()
            .any(|tool| tool.wire_name == "surface"),
        "boot must register the built-in surface tool"
    );

    let blocks = serde_json::json!([
        { "type": "markdown", "text": "发布前确认" },
        { "type": "kv", "items": [["负责人", "alice"]] },
        {
            "type": "checklist",
            "id": "todo",
            "items": [
                { "id": "a", "text": "写测试", "checked": false },
                { "id": "b", "text": "跑门禁", "checked": false }
            ]
        },
        {
            "type": "select",
            "id": "prio",
            "label": "优先级",
            "options": [
                { "value": "high", "label": "高" },
                { "value": "low", "label": "低" }
            ],
            "selected": "high"
        },
        {
            "type": "input",
            "id": "note",
            "label": "备注",
            "value": "",
            "placeholder": "补充说明"
        },
        {
            "type": "table",
            "headers": ["阶段", "状态"],
            "rows": [["实现", "进行中"]]
        }
    ]);
    let actions = serde_json::json!([
        { "id": "submit", "label": "提交", "prompt": "按清单继续" }
    ]);
    let created = upsert_surface(
        &runtime,
        &thread,
        serde_json::json!({
            "action": "upsert",
            "surface_id": "surf_f2",
            "kind": "schema",
            "title": "发布清单",
            "fallback_text": "发布清单降级",
            "blocks": blocks,
            "actions": actions,
            "data": { "source": "f2" }
        }),
    )
    .await;
    assert_eq!(created.revision, 1);
    assert!(created.state_text.contains("- [ ] 写测试"));
    assert!(created.state_text.contains("优先级: high"));
    assert!(created.state_text.contains("备注: "));
    assert!(created.state_text.contains("阶段 | 状态"));
    assert_eq!(created.updated_by.as_deref(), Some("agent"));

    let long_text = render_blocks_state_text(
        Some("长标题"),
        &[SurfaceBlock::Markdown {
            text: "汉".repeat(2_000),
        }],
    );
    assert!(long_text.len() <= SURFACE_STATE_TEXT_MAX_BYTES);
    assert!(long_text.is_char_boundary(long_text.len()));

    let alice = Principal {
        actor_id: "alice".into(),
        role: PrincipalRole::Participant,
        scope: PrincipalScope::All,
        invite_id: None,
    };
    let toggled = expect_ok(
        rpc_as(
            &dispatcher,
            &alice,
            HostRequest::SurfacePatch {
                thread_id: thread_id.clone(),
                surface_id: "surf_f2".into(),
                expected_revision: 1,
                patch: SurfacePatchInput::ToggleChecklist {
                    block_id: "todo".into(),
                    item_id: "a".into(),
                    checked: true,
                },
            },
        )
        .await,
        "participant toggle checklist",
    );
    let toggled: SurfacePayload = serde_json::from_value(toggled).unwrap();
    assert_eq!(toggled.revision, 2);
    assert!(toggled.state_text.contains("- [x] 写测试"));
    assert_eq!(toggled.updated_by.as_deref(), Some("principal:alice"));

    let selected = expect_ok(
        rpc_as(
            &dispatcher,
            &alice,
            HostRequest::SurfacePatch {
                thread_id: thread_id.clone(),
                surface_id: "surf_f2".into(),
                expected_revision: 2,
                patch: SurfacePatchInput::SetSelect {
                    block_id: "prio".into(),
                    value: "low".into(),
                },
            },
        )
        .await,
        "set select",
    );
    let selected: SurfacePayload = serde_json::from_value(selected).unwrap();
    assert_eq!(selected.revision, 3);
    assert!(selected.state_text.contains("优先级: low"));

    let input = expect_ok(
        rpc_as(
            &dispatcher,
            &alice,
            HostRequest::SurfacePatch {
                thread_id: thread_id.clone(),
                surface_id: "surf_f2".into(),
                expected_revision: 3,
                patch: SurfacePatchInput::SetInput {
                    block_id: "note".into(),
                    value: "已完成".into(),
                },
            },
        )
        .await,
        "set input",
    );
    let input: SurfacePayload = serde_json::from_value(input).unwrap();
    assert_eq!(input.revision, 4);
    assert!(input.state_text.contains("备注: 已完成"));

    let conflict = expect_err(
        rpc_as(
            &dispatcher,
            &alice,
            HostRequest::SurfacePatch {
                thread_id: thread_id.clone(),
                surface_id: "surf_f2".into(),
                expected_revision: 1,
                patch: SurfacePatchInput::ToggleChecklist {
                    block_id: "todo".into(),
                    item_id: "b".into(),
                    checked: true,
                },
            },
        )
        .await,
        "stale expected revision",
    );
    assert!(
        conflict.starts_with("conflict:"),
        "optimistic lock conflict: {conflict}"
    );

    let viewer = Principal::viewer("viewer_1");
    let forbidden = expect_err(
        rpc_as(
            &dispatcher,
            &viewer,
            HostRequest::SurfacePatch {
                thread_id: thread_id.clone(),
                surface_id: "surf_f2".into(),
                expected_revision: 4,
                patch: SurfacePatchInput::SetInput {
                    block_id: "note".into(),
                    value: "nope".into(),
                },
            },
        )
        .await,
        "viewer patch",
    );
    assert!(forbidden.starts_with("forbidden:"));

    let latest = load_latest_surface(runtime.engine().store(), &thread_id, "surf_f2")
        .await
        .unwrap()
        .expect("latest surface");
    assert_eq!(latest.revision, 4);
    assert!(latest.state_text.contains("- [x] 写测试"));
    assert!(latest.state_text.contains("备注: 已完成"));

    let re_upserted = upsert_surface(
        &runtime,
        &thread,
        serde_json::json!({
            "action": "upsert",
            "surface_id": "surf_f2",
            "title": "发布清单 v2",
            "blocks": [{ "type": "markdown", "text": "重写后" }]
        }),
    )
    .await;
    assert_eq!(
        re_upserted.revision, 5,
        "re-upsert without revision must advance monotonically"
    );
    let latest = load_latest_surface(runtime.engine().store(), &thread_id, "surf_f2")
        .await
        .unwrap()
        .expect("re-upserted surface");
    assert_eq!(latest.revision, 5);
    assert!(latest.state_text.contains("发布清单 v2"));

    assert!(
        provider.requests().is_empty(),
        "silent surface patch must not start an LLM turn"
    );
    let stored = runtime
        .engine()
        .store()
        .read_thread_facts(&thread_id, 0, 512)
        .await
        .unwrap();
    assert!(
        stored.iter().any(|fact| {
            fact.payload_json["kind"] == "extension_fact"
                && fact.payload_json["namespace"] == "ui.surface"
                && fact.payload_json["ext_type"] == "patch"
        }),
        "patch must be committed as ui.surface patch fact"
    );
    assert!(
        stored
            .iter()
            .all(|fact| fact.payload_json["kind"] != "turn_started"),
        "silent patch must not add turn_started"
    );
    assert_eq!(
        runtime
            .engine()
            .store()
            .get_thread(&thread_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        ThreadStatus::Idle
    );

    runtime.shutdown().await.unwrap();
}

// ---- F3：静默更新尾部注入保持 Epoch 前缀 & >48KiB HTML CAS 溢出 ---- ~keep

#[tokio::test]
async fn f3_silent_patch_tail_injection_and_html_cas_spill() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let (runtime, _clock, dispatcher, provider) = boot_host(&dir).await;
    let thread = create_thread(&dispatcher, &proj).await;
    let thread_id = thread.thread_id.clone();

    upsert_surface(
        &runtime,
        &thread,
        serde_json::json!({
            "action": "upsert",
            "surface_id": "surf_f3",
            "title": "任务",
            "blocks": [
                {
                    "type": "checklist",
                    "id": "todo",
                    "items": [{ "id": "a", "text": "首项", "checked": false }]
                }
            ]
        }),
    )
    .await;

    submit_input(&dispatcher, &thread_id, "turn 1").await;
    runtime.engine().wait_turn_idle(&thread_id).await;
    assert_eq!(provider.requests().len(), 1);

    let patched = expect_ok(
        rpc_as(
            &dispatcher,
            &Principal::local_admin(),
            HostRequest::SurfacePatch {
                thread_id: thread_id.clone(),
                surface_id: "surf_f3".into(),
                expected_revision: 1,
                patch: SurfacePatchInput::ToggleChecklist {
                    block_id: "todo".into(),
                    item_id: "a".into(),
                    checked: true,
                },
            },
        )
        .await,
        "silent patch before next turn",
    );
    let patched: SurfacePayload = serde_json::from_value(patched).unwrap();
    assert_eq!(patched.revision, 2);
    assert!(patched.state_text.contains("- [x] 首项"));
    assert_eq!(
        provider.requests().len(),
        1,
        "silent patch must not invoke the model"
    );

    submit_input(&dispatcher, &thread_id, "turn 2").await;
    runtime.engine().wait_turn_idle(&thread_id).await;
    let seen = provider.requests();
    assert_eq!(seen.len(), 2, "second turn must issue one model call");
    let first = &seen[0];
    let second = &seen[1];
    assert_eq!(
        serde_json::to_vec(&first.system_blocks).unwrap(),
        serde_json::to_vec(&second.system_blocks).unwrap(),
        "system_blocks must stay byte-identical within one epoch"
    );
    let first_messages = serde_json::to_vec(&first.messages).unwrap();
    let second_prefix = serde_json::to_vec(&second.messages[..first.messages.len()]).unwrap();
    assert_eq!(
        first_messages, second_prefix,
        "earlier messages must remain a byte-identical prefix within one epoch"
    );
    let has_surface_tail = second.messages.iter().any(|message| {
        matches!(
            message,
            ProviderMessage::ReadOnlyHistoricalFact { label, body }
                if label == "context.delta:surface_state" && body.contains("- [x] 首项")
        )
    });
    assert!(
        has_surface_tail,
        "next turn must receive updated surface_state tail injection"
    );
    let latest = load_latest_surface(runtime.engine().store(), &thread_id, "surf_f3")
        .await
        .unwrap()
        .expect("surface");
    assert!(latest.state_text.contains("- [x] 首项"));

    let html = format!(
        "<!doctype html><html><body><p>{}</p></body></html>",
        "x".repeat(49 * 1024)
    );
    assert!(html.len() > SURFACE_INLINE_HTML_LIMIT);
    let spilled = upsert_surface(
        &runtime,
        &thread,
        serde_json::json!({
            "action": "upsert",
            "surface_id": "surf_cas",
            "kind": "html",
            "state_text": "大 HTML 面板",
            "fallback_text": "大 HTML 面板降级",
            "html": html,
            "actions": [{ "id": "go", "label": "继续", "prompt": "继续" }]
        }),
    )
    .await;
    let Some(PayloadOrCas::Cas(cas_ref)) = spilled.html.clone() else {
        panic!("html over 48 KiB must spill to CAS, got {:?}", spilled.html);
    };
    assert_eq!(cas_ref.byte_len, html.len() as u64);
    assert_eq!(cas_ref.content_type, "text/html");
    let stored_blob = runtime
        .engine()
        .cas()
        .get_bytes(&cas_ref.blake3)
        .await
        .unwrap()
        .expect("cas blob");
    assert_eq!(stored_blob, html.as_bytes());
    let loaded = load_latest_surface(runtime.engine().store(), &thread_id, "surf_cas")
        .await
        .unwrap()
        .expect("spilled surface");
    assert!(matches!(loaded.html, Some(PayloadOrCas::Cas(_))));
    let rows = runtime
        .engine()
        .store()
        .read_thread_facts(&thread_id, 0, 2_000)
        .await
        .unwrap();
    let cas_fact = rows
        .iter()
        .find(|row| {
            row.payload_json["namespace"] == "ui.surface"
                && row.payload_json["ext_type"] == "upsert"
                && row.payload_json["data"]["surface_id"] == "surf_cas"
        })
        .expect("upsert fact with cas");
    assert!(
        cas_fact.cas_refs.iter().any(|hash| hash == &cas_ref.blake3),
        "ExtensionFact cas_refs must reference spilled html"
    );
    assert!(
        cas_fact.payload_json["cas_refs"]
            .as_array()
            .is_some_and(|refs| !refs.is_empty()),
        "serialized ExtensionFact cas_refs must be non-empty"
    );
    assert_eq!(
        cas_fact.payload_json["data"]["html"]["storage"], "cas",
        "surface payload must store CAS pointer"
    );

    let raw_html = format!(
        "<!doctype html><html><body>{}{}</body></html>",
        "\"".repeat(32_000),
        "\n".repeat(10_000)
    );
    assert!(raw_html.len() > 40 * 1024);
    assert!(raw_html.len() <= SURFACE_INLINE_HTML_LIMIT);
    let tool = SurfaceTool::new(Arc::clone(runtime.engine()));
    let output = tool
        .execute(
            tool_context(&runtime, &thread),
            serde_json::json!({
                "action": "upsert",
                "surface_id": "surf_large_output",
                "state_text": "大输出工具",
                "fallback_text": "大输出降级",
                "html": raw_html
            }),
        )
        .await
        .expect("large inline html tool output must spill instead of failing");
    match output {
        ToolExecOutput::Completed {
            is_error, output, ..
        } => {
            assert!(!is_error);
            match output {
                PayloadOrCas::Cas(cas_ref) => {
                    let bytes = runtime
                        .engine()
                        .cas()
                        .get_bytes(&cas_ref.blake3)
                        .await
                        .unwrap()
                        .expect("tool output cas blob");
                    assert!(bytes.len() > CAS_INLINE_THRESHOLD_BYTES);
                    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                    assert_eq!(value["surface_id"], "surf_large_output");
                    assert_eq!(value["html"]["storage"], "inline");
                }
                other => panic!("expected CAS tool output, got {other:?}"),
            }
        }
        other => panic!("unexpected tool output: {other:?}"),
    }
    let loaded = load_latest_surface(runtime.engine().store(), &thread_id, "surf_large_output")
        .await
        .unwrap()
        .expect("large output surface");
    assert!(matches!(loaded.html, Some(PayloadOrCas::Inline { .. })));

    runtime.shutdown().await.unwrap();
}

// ---- HTTP helpers ---- ~keep

async fn raw_http(addr: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).await.unwrap();
    resp
}

async fn raw_http_head(addr: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        let n = stream.read(&mut tmp).await.unwrap();
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn split_response(resp: &str) -> (String, String) {
    match resp.split_once("\r\n\r\n") {
        Some((head, body)) => (head.to_owned(), body.to_owned()),
        None => (resp.to_owned(), String::new()),
    }
}

fn header_value(head: &str, name: &str) -> Option<String> {
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim().eq_ignore_ascii_case(name) {
            Some(value.trim().to_owned())
        } else {
            None
        }
    })
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &str,
    body: &str,
) -> String {
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n{extra_headers}Content-Length: {}\r\n\r\n{body}",
        addr.port(),
        body.len()
    );
    raw_http(addr, &request).await
}

async fn issue_ticket(addr: SocketAddr, bearer: &str, thread_id: &str, surface_id: &str) -> String {
    let resp = http_request(
        addr,
        "POST",
        &format!("/api/surfaces/{thread_id}/{surface_id}/frame-ticket"),
        &format!("Authorization: Bearer {bearer}\r\n"),
        "",
    )
    .await;
    let (head, body) = split_response(&resp);
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "frame ticket failed: {resp}"
    );
    let value: serde_json::Value = serde_json::from_str(&body).expect("frame ticket json");
    value["frame_url"]
        .as_str()
        .expect("frame_url string")
        .to_owned()
}

// ---- S5：frame-ticket 与双重沙箱头 ---- ~keep

#[tokio::test]
async fn s5_frame_ticket_single_use_ttl_scope_and_double_sandbox_csp() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    let web_dir = dir.path().join("web");
    fs::create_dir_all(&proj).unwrap();
    fs::create_dir_all(&web_dir).unwrap();
    fs::write(
        web_dir.join("index.html"),
        "<!doctype html><html><body><div id=\"app\"></div></body></html>",
    )
    .unwrap();
    let (runtime, clock, dispatcher, _provider) = boot_host(&dir).await;
    let thread = create_thread(&dispatcher, &proj).await;
    let thread_id = thread.thread_id.clone();

    let html = "<!doctype html><html><body><p>rich surface</p></body></html>";
    upsert_surface(
        &runtime,
        &thread,
        serde_json::json!({
            "action": "upsert",
            "surface_id": "surf_s5",
            "kind": "html",
            "state_text": "富视图状态",
            "fallback_text": "富视图降级",
            "html": html
        }),
    )
    .await;

    let admin_token = "admin-token-s5";
    let server =
        LoopbackHttpServer::bind_with_web_dir(0, admin_token, dispatcher.clone(), Some(web_dir))
            .await
            .expect("bind server");
    let addr = server.addr();

    let missing = http_request(
        addr,
        "POST",
        &format!("/api/surfaces/{thread_id}/surf_s5/frame-ticket"),
        "",
        "",
    )
    .await;
    assert!(missing.starts_with("HTTP/1.1 401"), "{missing}");

    let frame_url = issue_ticket(addr, admin_token, thread_id.as_str(), "surf_s5").await;
    assert!(frame_url.contains("/frame?ticket="));
    let frame_resp = http_request(addr, "GET", &frame_url, "", "").await;
    let (head, body) = split_response(&frame_resp);
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "frame failed: {frame_resp}"
    );
    let csp = header_value(&head, "content-security-policy").expect("frame csp");
    assert_eq!(
        csp,
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'"
    );
    assert!(csp.contains("sandbox allow-scripts"));
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("connect-src 'none'"));
    assert!(!csp.contains("allow-same-origin"));
    assert_eq!(
        header_value(&head, "x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        header_value(&head, "referrer-policy").as_deref(),
        Some("no-referrer")
    );
    assert_eq!(
        header_value(&head, "cache-control").as_deref(),
        Some("no-store")
    );
    assert_eq!(body, html);

    let reused = http_request(addr, "GET", &frame_url, "", "").await;
    assert!(
        reused.starts_with("HTTP/1.1 401"),
        "ticket must be single-use: {reused}"
    );

    let expired_url = issue_ticket(addr, admin_token, thread_id.as_str(), "surf_s5").await;
    clock.advance_ms(30_001);
    let expired = http_request(addr, "GET", &expired_url, "", "").await;
    assert!(
        expired.starts_with("HTTP/1.1 401"),
        "ticket must expire after 30s: {expired}"
    );

    let ticket = issue_ticket(addr, admin_token, thread_id.as_str(), "surf_s5")
        .await
        .split_once("ticket=")
        .map(|(_, ticket)| ticket.to_owned())
        .expect("ticket query");
    let health_body = serde_json::to_string(&envelope("h", HostRequest::Health)).unwrap();
    let rpc_resp = http_request(
        addr,
        "POST",
        "/rpc",
        &format!("Authorization: Bearer {ticket}\r\nContent-Type: application/json\r\n"),
        &health_body,
    )
    .await;
    assert!(
        rpc_resp.starts_with("HTTP/1.1 401"),
        "frame ticket must be rejected by /rpc: {rpc_resp}"
    );
    for auth in [
        format!(
            "GET /ws?token={ticket} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
            addr.port()
        ),
        format!(
            "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {ticket}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
            addr.port()
        ),
    ] {
        let ws_resp = raw_http_head(addr, &auth).await;
        assert!(
            ws_resp.starts_with("HTTP/1.1 401"),
            "frame ticket must be rejected by /ws: {ws_resp}"
        );
    }

    // Viewer 可请求票证；越界 Thread scope 拒绝 403。 ~keep
    let viewer_invite = expect_ok(
        rpc_as(
            &dispatcher,
            &Principal::local_admin(),
            HostRequest::CreateInvite {
                label: "viewer".into(),
                role: PrincipalRole::Viewer,
                scope: PrincipalScope::All,
                ttl_secs: Some(600),
            },
        )
        .await,
        "create viewer invite",
    );
    let viewer_invite: CreatedInviteResponse = serde_json::from_value(viewer_invite).unwrap();
    let viewer_resp = http_request(
        addr,
        "POST",
        &format!("/api/surfaces/{thread_id}/surf_s5/frame-ticket"),
        &format!("Authorization: Bearer {}\r\n", viewer_invite.token),
        "",
    )
    .await;
    assert!(viewer_resp.starts_with("HTTP/1.1 200"), "{viewer_resp}");

    let scoped_invite = expect_ok(
        rpc_as(
            &dispatcher,
            &Principal::local_admin(),
            HostRequest::CreateInvite {
                label: "other-thread".into(),
                role: PrincipalRole::Participant,
                scope: PrincipalScope::Thread {
                    thread_id: ThreadId::from("th_other"),
                },
                ttl_secs: Some(600),
            },
        )
        .await,
        "create scoped invite",
    );
    let scoped_invite: CreatedInviteResponse = serde_json::from_value(scoped_invite).unwrap();
    let scoped_resp = http_request(
        addr,
        "POST",
        &format!("/api/surfaces/{thread_id}/surf_s5/frame-ticket"),
        &format!("Authorization: Bearer {}\r\n", scoped_invite.token),
        "",
    )
    .await;
    assert!(scoped_resp.starts_with("HTTP/1.1 403"), "{scoped_resp}");

    let thread_scoped_invite = expect_ok(
        rpc_as(
            &dispatcher,
            &Principal::local_admin(),
            HostRequest::CreateInvite {
                label: "thread-owner".into(),
                role: PrincipalRole::Participant,
                scope: PrincipalScope::Thread {
                    thread_id: thread_id.clone(),
                },
                ttl_secs: Some(600),
            },
        )
        .await,
        "create thread scoped invite",
    );
    let thread_scoped_invite: CreatedInviteResponse =
        serde_json::from_value(thread_scoped_invite).unwrap();
    let missing_thread_resp = http_request(
        addr,
        "POST",
        "/api/surfaces/th_missing/surf_s5/frame-ticket",
        &format!("Authorization: Bearer {}\r\n", thread_scoped_invite.token),
        "",
    )
    .await;
    assert!(
        missing_thread_resp.starts_with("HTTP/1.1 403"),
        "thread-scoped principal must not probe thread existence: {missing_thread_resp}"
    );

    // 外层页面注入 Overlay 容器且零内联脚本；Overlay 脚本按最小权限暴露。 ~keep
    let index_resp = http_request(addr, "GET", "/", "", "").await;
    let (index_head, index_body) = split_response(&index_resp);
    assert!(index_head.starts_with("HTTP/1.1 200"), "{index_resp}");
    let outer_csp = header_value(&index_head, "content-security-policy").expect("outer csp");
    assert_eq!(
        outer_csp,
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; img-src 'self' blob: data:; frame-src 'self'"
    );
    assert!(!outer_csp.contains("unsafe-inline"));
    let div_pos = index_body
        .find("<div id=\"xylitol-thing-overlay\" hidden></div>")
        .expect("overlay container injected");
    let script_pos = index_body
        .find("<script src=\"/overlay/thing-overlay.js\"></script>")
        .expect("overlay script injected");
    let body_end = index_body.find("</body>").expect("body end");
    assert!(div_pos < body_end && script_pos < body_end);
    assert!(div_pos < script_pos);

    let overlay_resp = http_request(addr, "GET", "/overlay/thing-overlay.js", "", "").await;
    let (overlay_head, overlay_body) = split_response(&overlay_resp);
    assert!(overlay_head.starts_with("HTTP/1.1 200"), "{overlay_resp}");
    assert_eq!(
        header_value(&overlay_head, "content-type").as_deref(),
        Some("application/javascript; charset=utf-8")
    );
    assert!(overlay_body.contains("window.__xylitolOverlay"));
    assert!(overlay_body.contains("MessageChannel"));
    assert!(overlay_body.contains("allow-scripts"));
    assert!(!overlay_body.contains("allow-same-origin"));
    assert!(overlay_body.contains("normalizePatch"));
    let close_pos = overlay_body
        .find("data.type === \"thing.close\"")
        .expect("thing.close handler");
    let viewer_pos = overlay_body
        .find("if (session.role === \"viewer\") return;")
        .expect("viewer guard");
    assert!(close_pos < viewer_pos);
    assert!(overlay_body.contains("\"thing.patch\""));
    assert!(overlay_body.contains("type: \"raw\""));
    assert!(overlay_body.contains("previous.onClose"));

    server.shutdown();
    runtime.shutdown().await.unwrap();
}

#[test]
fn overlay_script_normalizes_raw_patch_and_allows_viewer_close() {
    let script = include_str!("../src/overlay.js");
    assert!(script.contains("function normalizePatch"));
    assert!(script.contains("\"thing.patch\""));
    assert!(script.contains("type: \"raw\""));
    assert!(script.contains("data.data_patch"));
    assert!(script.contains("data.dataPatch"));
    assert!(script.contains("source.data_patch"));
    assert!(script.contains("state_text"));
    assert!(script.contains("previous.onClose"));
    let close_pos = script
        .find("data.type === \"thing.close\"")
        .expect("thing.close handler");
    let viewer_pos = script
        .find("if (session.role === \"viewer\") return;")
        .expect("viewer guard");
    assert!(
        close_pos < viewer_pos,
        "thing.close must be handled before the viewer guard"
    );
}

#[tokio::test]
async fn surface_tool_schema_declares_six_blocks_actions_and_patch_variants() {
    let dir = TempDir::new().unwrap();
    let (runtime, _clock, _dispatcher, _provider) = boot_host(&dir).await;
    let tool = SurfaceTool::new(Arc::clone(runtime.engine()));
    let schema = &tool.descriptor().json_schema;

    let block_variants = schema["properties"]["blocks"]["items"]["anyOf"]
        .as_array()
        .expect("blocks.items.anyOf");
    assert_eq!(block_variants.len(), 6);
    let block_types: Vec<&str> = block_variants
        .iter()
        .map(|variant| {
            variant["properties"]["type"]["enum"][0]
                .as_str()
                .expect("block type enum")
        })
        .collect();
    assert_eq!(
        block_types,
        vec!["markdown", "kv", "checklist", "select", "input", "table"]
    );

    let action_required = schema["properties"]["actions"]["items"]["required"]
        .as_array()
        .expect("actions.items.required");
    assert!(action_required.iter().any(|v| v == "id"));
    assert!(action_required.iter().any(|v| v == "label"));

    let patch_variants = schema["properties"]["patch"]["anyOf"]
        .as_array()
        .expect("patch.anyOf");
    assert_eq!(patch_variants.len(), 4);
    let patch_types: Vec<&str> = patch_variants
        .iter()
        .map(|variant| {
            variant["properties"]["type"]["enum"][0]
                .as_str()
                .expect("patch type enum")
        })
        .collect();
    assert_eq!(
        patch_types,
        vec!["toggle_checklist", "set_select", "set_input", "raw"]
    );

    runtime.shutdown().await.unwrap();
}
