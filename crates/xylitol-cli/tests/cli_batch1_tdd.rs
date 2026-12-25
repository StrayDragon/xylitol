//! Batch 1 端到端 TDD 集成测试：`xylitol serve`（UDS/WS + 0600 锁文件 + 静态 Web CSP）、
//! `xylitol print`（`text` / `stream-json` 与退出码）、`Principal` 薄占位与 `GetMcpStatus`。

use async_trait::async_trait;
use std::collections::VecDeque;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
#[cfg(unix)]
use xylitol_cli::client::UdsClient;
use xylitol_cli::print::{OutputFormat, execute_print_with_dispatcher, exit_codes};
use xylitol_cli::serve::RunningHostStack;
use xylitol_core::{Clock, ManualClock, default_verify_resume};
use xylitol_host::*;
use xylitol_sdk::*;

struct FixedProvider {
    responses: Mutex<VecDeque<LlmResponse>>,
    emit_delta: Option<String>,
}

impl FixedProvider {
    fn new(responses: Vec<LlmResponse>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            emit_delta: None,
        }
    }

    fn with_delta(mut self, delta: impl Into<String>) -> Self {
        self.emit_delta = Some(delta.into());
        self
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
        delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        if let Some(chunk) = &self.emit_delta {
            let _ = delta_tx
                .send(EphemeralDelta::AssistantTextDelta {
                    thread_id: ThreadId::from("ignored"),
                    correlation_id: CorrelationId::from("ignored"),
                    step_index: 1,
                    delta: chunk.clone(),
                })
                .await;
        }
        Ok(self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(LlmResponse {
                model_id: "fixed-m".into(),
                assistant_text: "默认回复".into(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            }))
    }
}

struct StubMcpBridge {
    statuses: Vec<McpServerStatus>,
    rev: u64,
    hash: String,
}

impl McpHostBridge for StubMcpBridge {
    fn statuses(&self) -> Vec<McpServerStatus> {
        self.statuses.clone()
    }

    fn next_context_delta(
        &self,
        last_injected_rev: u64,
        last_injected_hash: Option<&str>,
        _user_input: &str,
    ) -> Option<serde_json::Value> {
        if self.statuses.is_empty() {
            return None;
        }
        if last_injected_rev >= self.rev && last_injected_hash == Some(self.hash.as_str()) {
            return None;
        }
        Some(serde_json::json!({
            "revision": self.rev,
            "content_hash": self.hash,
            "servers": self.statuses,
        }))
    }
}

struct SuspendGate {
    clock: Arc<ManualClock>,
}

#[async_trait]
impl DecisionGate for SuspendGate {
    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok("policy_v1".into())
    }

    async fn evaluate(&self, req: GateRequest) -> Result<GateVerdict, GateError> {
        Ok(GateVerdict::Suspend(EscalationRequest {
            decision_token: DecisionToken::from("dec_print_1"),
            policy_hash: "policy_v1".into(),
            request_kind: DecisionRequestKind::ToolExecution,
            violation_summary: req.summary,
            suggested_grant: None,
            expires_at_ms: self.clock.now_ms() + 60_000,
        }))
    }

    async fn verify_resume(
        &self,
        pending: &PendingDecisionProjection,
        outcome: &DecisionOutcome,
        current_policy_hash: &str,
        now_ms: i64,
        budget_remaining: bool,
    ) -> Result<ResumeVerification, GateError> {
        Ok(default_verify_resume(
            pending,
            outcome,
            current_policy_hash,
            now_ms,
            budget_remaining,
        ))
    }
}

struct WriteTool(ToolDescriptor);

#[async_trait]
impl Tool for WriteTool {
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
            output: PayloadOrCas::Inline { text: "ok".into() },
            exit_code: Some(0),
        })
    }
}

#[tokio::test]
async fn principal_viewer_readonly_and_mcp_status_and_turn_boundary_delta() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.provider = Some(Arc::new(FixedProvider::new(vec![
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "turn 1 done".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "turn 2 done".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
    ])));
    cfg.extensions.mcp_bridge = Some(Arc::new(StubMcpBridge {
        statuses: vec![McpServerStatus {
            server_id: "docs".into(),
            phase: McpServerPhase::Ready,
            tool_count: 3,
            generation: 1,
            last_error: None,
        }],
        rev: 1,
        hash: "hash_v1".into(),
    }));

    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let viewer = Principal::viewer("guest_1");
    let mcp_resp = dispatcher
        .handle_rpc_as(
            HostRequestEnvelope {
                request_id: "r1".into(),
                request: HostRequest::GetMcpStatus,
            },
            &viewer,
        )
        .await;
    match mcp_resp {
        HostFrame::Response {
            ok: true,
            result: Some(v),
            ..
        } => {
            let list: Vec<McpServerStatus> = serde_json::from_value(v).unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].server_id, "docs");
            assert_eq!(list[0].phase, McpServerPhase::Ready);
        }
        other => panic!("expected mcp status ok, got {other:?}"),
    }

    let denied_create = dispatcher
        .handle_rpc_as(
            HostRequestEnvelope {
                request_id: "r2".into(),
                request: HostRequest::OpenOrAttachThread {
                    project_root: project.clone(),
                    worktree_path: None,
                    session_id: None,
                    thread_id: None,
                    title: None,
                    initial_goal: None,
                },
            },
            &viewer,
        )
        .await;
    assert!(matches!(
        denied_create,
        HostFrame::Response { ok: false, .. }
    ));

    let open = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "r3".into(),
            request: HostRequest::OpenOrAttachThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: Some("t".into()),
                initial_goal: None,
            },
        })
        .await;
    let attach: AttachThreadResponse = match open {
        HostFrame::Response {
            ok: true,
            result: Some(v),
            ..
        } => serde_json::from_value(v).unwrap(),
        other => panic!("unexpected open resp: {other:?}"),
    };

    let denied_submit = dispatcher
        .handle_rpc_as(
            HostRequestEnvelope {
                request_id: "r4".into(),
                request: HostRequest::SubmitInput {
                    thread_id: attach.thread.thread_id.clone(),
                    content: "nope".into(),
                    attachments: vec![],
                    source: "viewer".into(),
                    idempotency_key: None,
                },
            },
            &viewer,
        )
        .await;
    assert!(matches!(
        denied_submit,
        HostFrame::Response { ok: false, .. }
    ));

    let sub1 = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "r5".into(),
            request: HostRequest::SubmitInput {
                thread_id: attach.thread.thread_id.clone(),
                content: "first turn".into(),
                attachments: vec![],
                source: "cli".into(),
                idempotency_key: None,
            },
        })
        .await;
    assert!(matches!(sub1, HostFrame::Response { ok: true, .. }));
    runtime
        .engine()
        .wait_turn_idle(&attach.thread.thread_id)
        .await;

    let sub2 = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "r6".into(),
            request: HostRequest::SubmitInput {
                thread_id: attach.thread.thread_id.clone(),
                content: "second turn".into(),
                attachments: vec![],
                source: "cli".into(),
                idempotency_key: None,
            },
        })
        .await;
    assert!(matches!(sub2, HostFrame::Response { ok: true, .. }));
    runtime
        .engine()
        .wait_turn_idle(&attach.thread.thread_id)
        .await;

    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&attach.thread.thread_id, 0, 256)
        .await
        .unwrap();
    let delta_facts: Vec<_> = facts
        .iter()
        .filter(|f| {
            f.fact_type == "extension.fact"
                && f.payload_json.get("namespace").and_then(|v| v.as_str())
                    == Some(CONTEXT_DELTA_NAMESPACE)
                && f.payload_json.get("ext_type").and_then(|v| v.as_str())
                    == Some(MCP_CONTEXT_DELTA_EXT_TYPE)
        })
        .collect();
    assert_eq!(
        delta_facts.len(),
        1,
        "revision 与 hash 未变化时第二轮必须幂等跳过"
    );

    runtime.shutdown().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn serve_stack_writes_0600_lock_and_serves_uds_and_web_csp() {
    let dir = TempDir::new().unwrap();
    let web_dir = dir.path().join("web");
    fs::create_dir_all(&web_dir).unwrap();
    fs::write(web_dir.join("index.html"), "<html>ok</html>").unwrap();
    fs::write(web_dir.join("app.abc123.js"), "console.log('hi');").unwrap();
    fs::write(web_dir.join("app.abc123.js.br"), b"FAKE_BR").unwrap();

    let sock = dir.path().join("host.sock");
    let lock = dir.path().join("host.lock.json");
    let cfg = HostConfig::new(dir.path().join("data"));

    let stack = RunningHostStack::start(cfg, sock.clone(), lock.clone(), 0, Some(web_dir))
        .await
        .unwrap();

    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(&lock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let read_back = HostLockInfo::read(&lock).unwrap().unwrap();
    assert_eq!(read_back.http_addr, stack.lock_info.http_addr);

    let mut uds = UdsClient::connect(&sock).await.unwrap();
    let health = uds.rpc(HostRequest::Health).await.unwrap();
    assert!(matches!(health, HostFrame::Response { ok: true, .. }));

    let mut tcp = TcpStream::connect(stack.lock_info.http_addr).await.unwrap();
    let req = format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        stack.lock_info.http_addr.port()
    );
    tcp.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    tcp.read_to_string(&mut resp).await.unwrap();
    assert!(resp.contains("200 OK"));
    assert!(
        resp.to_ascii_lowercase()
            .contains("cache-control: no-cache")
    );
    assert!(resp.contains("'wasm-unsafe-eval'"));

    let mut tcp_br = TcpStream::connect(stack.lock_info.http_addr).await.unwrap();
    let req_br = format!(
        "GET /app.abc123.js HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept-Encoding: br, gzip\r\nConnection: close\r\n\r\n",
        stack.lock_info.http_addr.port()
    );
    tcp_br.write_all(req_br.as_bytes()).await.unwrap();
    let mut resp_br = String::new();
    tcp_br.read_to_string(&mut resp_br).await.unwrap();
    assert!(
        resp_br
            .to_ascii_lowercase()
            .contains("content-encoding: br")
    );
    assert!(resp_br.contains("immutable"));

    let mut tcp_boot = TcpStream::connect(stack.lock_info.http_addr).await.unwrap();
    let req_boot = format!(
        "GET /api/bootstrap HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        stack.lock_info.http_addr.port()
    );
    tcp_boot.write_all(req_boot.as_bytes()).await.unwrap();
    let mut resp_boot = String::new();
    tcp_boot.read_to_string(&mut resp_boot).await.unwrap();
    assert!(resp_boot.contains(&stack.lock_info.token));

    stack.shutdown().await.unwrap();
    assert!(!lock.exists(), "关闭后应自动清理归属本进程的锁文件");
}

#[tokio::test]
async fn print_stream_json_and_text_and_suspended_exit_code() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let mut cfg = HostConfig::new(dir.path().join("data_ok"));
    cfg.extensions.provider = Some(Arc::new(
        FixedProvider::new(vec![LlmResponse {
            model_id: "m".into(),
            assistant_text: "你好，这是无头输出".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        }])
        .with_delta("你好"),
    ));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let mut out = Vec::new();
    let code = execute_print_with_dispatcher(
        &dispatcher,
        &project,
        "打个招呼",
        OutputFormat::StreamJson,
        true,
        Duration::from_millis(0),
        CancellationToken::new(),
        &mut out,
    )
    .await
    .unwrap();
    assert_eq!(code, exit_codes::OK);

    let text = String::from_utf8(out).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(lines.iter().any(|v| v["frame"] == "fact"));
    assert_eq!(lines.last().unwrap()["frame"], "summary");
    assert_eq!(lines.last().unwrap()["exit_code"], 0);
    runtime.shutdown().await.unwrap();

    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let mut cfg_susp = HostConfig::new(dir.path().join("data_susp"));
    cfg_susp.extensions.clock = Some(clock.clone());
    cfg_susp.extensions.decision_gate = Some(Arc::new(SuspendGate { clock }));
    cfg_susp
        .extensions
        .tools
        .push(Arc::new(WriteTool(ToolDescriptor {
            plugin_id: "test".into(),
            wire_name: "write_file".into(),
            version: "1.0.0".into(),
            schema_digest: "d".into(),
            description: "write".into(),
            json_schema: serde_json::json!({"type": "object"}),
            side_effect: SideEffectClass::ProjectWrite,
            idempotent_hint: false,
        })));
    cfg_susp.extensions.provider = Some(Arc::new(FixedProvider::new(vec![LlmResponse {
        model_id: "m".into(),
        assistant_text: "need approval".into(),
        reasoning: None,
        tool_calls: vec![ProviderToolCall {
            tool_call_id: ToolCallId::from("tc_1"),
            wire_name: "write_file".into(),
            arguments_json: "{}".into(),
        }],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::ToolUse,
    }])));
    let runtime_susp = Arc::new(HostRuntime::boot(cfg_susp).await.unwrap());
    let disp_susp = HostDispatcher::new(Arc::clone(&runtime_susp));

    let mut out_susp = Vec::new();
    let code_susp = execute_print_with_dispatcher(
        &disp_susp,
        &project,
        "修改文件",
        OutputFormat::Text,
        false,
        Duration::from_millis(0),
        CancellationToken::new(),
        &mut out_susp,
    )
    .await
    .unwrap();
    assert_eq!(code_susp, exit_codes::SUSPENDED);
    runtime_susp.shutdown().await.unwrap();
}
