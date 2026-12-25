//! 协作鉴权红队与在线状态集成测试（S1–S4 / F1）。
//! 全程使用 `ManualClock` 与 `TempDir`，不依赖墙钟睡眠与全局环境变量。

use async_trait::async_trait;
use std::collections::VecDeque;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::{Clock, ManualClock, default_verify_resume};
use xylitol_host::*;
use xylitol_sdk::*;

// ---- 测试替身：固定模型供应商 / 可挂起决策门 / 写工具 ---- ~keep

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
                model_id: "m".into(),
                assistant_text: "done".into(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            }))
    }
}

struct SuspendGate {
    remaining: Mutex<usize>,
    next_token: Mutex<u64>,
    clock: Arc<ManualClock>,
    policy_hash: Mutex<String>,
}

impl SuspendGate {
    fn new(clock: Arc<ManualClock>, suspend_count: usize) -> Self {
        Self {
            remaining: Mutex::new(suspend_count),
            next_token: Mutex::new(1),
            clock,
            policy_hash: Mutex::new("pol_auth".into()),
        }
    }
}

#[async_trait]
impl DecisionGate for SuspendGate {
    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok(self.policy_hash.lock().unwrap().clone())
    }

    async fn evaluate(&self, req: GateRequest) -> Result<GateVerdict, GateError> {
        let hash = self.policy_hash.lock().unwrap().clone();
        let mut remaining = self.remaining.lock().unwrap();
        if *remaining > 0 {
            *remaining -= 1;
            let mut next = self.next_token.lock().unwrap();
            let id = *next;
            *next += 1;
            return Ok(GateVerdict::Suspend(EscalationRequest {
                decision_token: DecisionToken::from(format!("dec_auth_{id}")),
                policy_hash: hash,
                request_kind: DecisionRequestKind::ToolExecution,
                violation_summary: req.summary,
                suggested_grant: None,
                expires_at_ms: self.clock.now_ms() + 3_600_000,
            }));
        }
        Ok(GateVerdict::Allow { policy_hash: hash })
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
            output: PayloadOrCas::Inline {
                text: "written".into(),
            },
            exit_code: Some(0),
        })
    }
}

fn write_tool_descriptor() -> ToolDescriptor {
    ToolDescriptor {
        plugin_id: "test".into(),
        wire_name: "write_file".into(),
        version: "1.0.0".into(),
        schema_digest: "d".into(),
        description: "write".into(),
        json_schema: serde_json::json!({"type": "object"}),
        side_effect: SideEffectClass::ProjectWrite,
        idempotent_hint: false,
    }
}

fn tool_use_response(tool_call_id: &str) -> LlmResponse {
    LlmResponse {
        model_id: "m".into(),
        assistant_text: "preparing write".into(),
        reasoning: None,
        tool_calls: vec![ProviderToolCall {
            tool_call_id: ToolCallId::from(tool_call_id),
            wire_name: "write_file".into(),
            arguments_json: "{}".into(),
        }],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::ToolUse,
    }
}

async fn boot_host(
    dir: &TempDir,
    suspend_count: usize,
    responses: Vec<LlmResponse>,
) -> (Arc<HostRuntime>, Arc<ManualClock>, HostDispatcher) {
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.clock = Some(clock.clone());
    if suspend_count > 0 {
        cfg.extensions.decision_gate =
            Some(Arc::new(SuspendGate::new(clock.clone(), suspend_count)));
        cfg.extensions
            .tools
            .push(Arc::new(WriteTool(write_tool_descriptor())));
    }
    cfg.extensions.provider = Some(Arc::new(FixedProvider::new(responses)));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot"));
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    (runtime, clock, dispatcher)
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

fn expect_forbidden(frame: HostFrame, context: &str) {
    match frame {
        HostFrame::Response {
            ok: false,
            error: Some(err),
            ..
        } => assert!(
            err.starts_with("forbidden:"),
            "expected forbidden for {context}, got {err}"
        ),
        other => panic!("expected forbidden error for {context}, got {other:?}"),
    }
}

fn expect_not_forbidden(frame: HostFrame, context: &str) {
    if let HostFrame::Response {
        ok: false,
        error: Some(err),
        ..
    } = frame
    {
        assert!(
            !err.starts_with("forbidden:"),
            "unexpected forbidden for {context}: {err}"
        );
    }
}

fn admin_principal() -> Principal {
    Principal::local_admin()
}

fn principal_with_role(actor_id: &str, role: PrincipalRole, scope: PrincipalScope) -> Principal {
    Principal {
        actor_id: actor_id.into(),
        role,
        scope,
        invite_id: None,
    }
}

async fn create_thread(
    dispatcher: &HostDispatcher,
    root: &std::path::Path,
    session_id: &str,
) -> AttachThreadResponse {
    let frame = rpc_as(
        dispatcher,
        &admin_principal(),
        HostRequest::OpenOrAttachThread {
            project_root: root.to_path_buf(),
            worktree_path: None,
            session_id: Some(SessionId::from(session_id)),
            thread_id: None,
            title: Some(format!("thread-{session_id}")),
            initial_goal: None,
        },
    )
    .await;
    let value = expect_ok(frame, "create thread");
    serde_json::from_value(value).expect("attach response")
}

async fn wait_pending(runtime: &HostRuntime, thread_id: &ThreadId) -> PendingDecisionProjection {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(list) = runtime
                .engine()
                .store()
                .list_pending_decisions(Some(thread_id))
                .await
                && let Some(pending) = list.into_iter().next()
            {
                return pending;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("pending decision timeout")
}

async fn wait_fact<F>(runtime: &HostRuntime, thread_id: &ThreadId, mut predicate: F) -> Fact
where
    F: FnMut(&Fact) -> bool,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(stored) = runtime
                .engine()
                .store()
                .read_thread_facts(thread_id, 0, 512)
                .await
                && let Some(found) = stored.into_iter().find_map(|row| {
                    let fact: Fact = serde_json::from_value(row.payload_json).ok()?;
                    predicate(&fact).then_some(fact)
                })
            {
                return found;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("fact timeout")
}

// ---- 极简 WebSocket 测试客户端（零新增依赖） ---- ~keep

#[derive(Debug)]
enum WsMessage {
    Text(String),
    Close(u16),
}

struct WsClient {
    stream: TcpStream,
    buf: Vec<u8>,
    next_id: u64,
}

impl WsClient {
    async fn connect(
        addr: SocketAddr,
        path_and_query: &str,
        bearer: Option<&str>,
    ) -> Result<Self, String> {
        let mut stream = TcpStream::connect(addr)
            .await
            .map_err(|e| format!("ws connect: {e}"))?;
        let auth = bearer
            .map(|token| format!("Authorization: Bearer {token}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "GET {path_and_query} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{auth}\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|e| format!("ws write handshake: {e}"))?;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        let header_end = loop {
            let n = stream
                .read(&mut tmp)
                .await
                .map_err(|e| format!("ws read handshake: {e}"))?;
            if n == 0 {
                return Err("ws closed during handshake".into());
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
        if !headers.starts_with("HTTP/1.1 101") {
            return Err(format!("ws handshake rejected: {headers}"));
        }
        let leftover = buf[header_end..].to_vec();
        Ok(Self {
            stream,
            buf: leftover,
            next_id: 1,
        })
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::new();
        frame.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65_535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        frame.extend_from_slice(&mask);
        for (idx, byte) in payload.iter().enumerate() {
            frame.push(byte ^ mask[idx % 4]);
        }
        self.stream
            .write_all(&frame)
            .await
            .map_err(|e| format!("ws write frame: {e}"))
    }

    async fn read_exact(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut tmp = [0u8; 1024];
        while self.buf.len() < n {
            let got = self
                .stream
                .read(&mut tmp)
                .await
                .map_err(|e| format!("ws read frame: {e}"))?;
            if got == 0 {
                return Err("ws connection closed".into());
            }
            self.buf.extend_from_slice(&tmp[..got]);
        }
        let out = self.buf[..n].to_vec();
        self.buf.drain(..n);
        Ok(out)
    }

    async fn recv_message(&mut self, timeout: Duration) -> Result<WsMessage, String> {
        tokio::time::timeout(timeout, async {
            loop {
                let head = self.read_exact(2).await?;
                let opcode = head[0] & 0x0f;
                let masked = head[1] & 0x80 != 0;
                let mut len = (head[1] & 0x7f) as u64;
                if len == 126 {
                    let b = self.read_exact(2).await?;
                    len = u16::from_be_bytes([b[0], b[1]]) as u64;
                } else if len == 127 {
                    let b = self.read_exact(8).await?;
                    len = u64::from_be_bytes(b.try_into().unwrap());
                }
                let mask = if masked {
                    Some(self.read_exact(4).await?)
                } else {
                    None
                };
                let mut payload = self.read_exact(len as usize).await?;
                if let Some(mask) = mask {
                    for (idx, byte) in payload.iter_mut().enumerate() {
                        *byte ^= mask[idx % 4];
                    }
                }
                match opcode {
                    0x1 => {
                        return Ok(WsMessage::Text(
                            String::from_utf8_lossy(&payload).into_owned(),
                        ));
                    }
                    0x8 => {
                        let code = if payload.len() >= 2 {
                            u16::from_be_bytes([payload[0], payload[1]])
                        } else {
                            0
                        };
                        return Ok(WsMessage::Close(code));
                    }
                    // ~keep 忽略 ping/pong 等控制帧，保持测试客户端最小实现。
                    _ => continue,
                }
            }
        })
        .await
        .map_err(|_| "ws recv timeout".to_string())?
    }

    async fn send_json(&mut self, request_id: &str, request: HostRequest) -> Result<(), String> {
        let env = envelope(request_id, request);
        let text = serde_json::to_string(&env).map_err(|e| e.to_string())?;
        self.send_frame(0x1, text.as_bytes()).await
    }

    async fn send_request(&mut self, request: HostRequest) -> Result<String, String> {
        let id = format!("ws_req_{}", self.next_id);
        self.next_id += 1;
        self.send_json(&id, request).await?;
        Ok(id)
    }

    async fn close(&mut self) -> Result<(), String> {
        self.send_frame(0x8, &[]).await
    }
}

async fn ws_recv_until<F>(client: &mut WsClient, mut predicate: F) -> HostFrame
where
    F: FnMut(&HostFrame) -> bool,
{
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match client.recv_message(Duration::from_secs(5)).await {
                Ok(WsMessage::Text(text)) => {
                    let frame: HostFrame = serde_json::from_str(&text).expect("parse host frame");
                    if predicate(&frame) {
                        return frame;
                    }
                }
                Ok(WsMessage::Close(code)) => panic!("unexpected ws close {code}"),
                Err(err) => panic!("ws recv failed: {err}"),
            }
        }
    })
    .await
    .expect("ws frame timeout")
}

async fn ws_subscribe(
    client: &mut WsClient,
    thread_id: ThreadId,
    include_ephemeral: bool,
) -> Vec<PresenceEntry> {
    let request_id = client
        .send_request(HostRequest::SubscribeFacts {
            from_global_seq: 0,
            thread_id: Some(thread_id),
            include_ephemeral,
        })
        .await
        .expect("send subscribe");
    let frame = ws_recv_until(
        client,
        |frame| matches!(frame, HostFrame::Response { request_id: id, .. } if id == &request_id),
    )
    .await;
    match frame {
        HostFrame::Response {
            ok: true,
            result: Some(value),
            ..
        } => {
            assert_eq!(value["subscribed"], serde_json::json!(true));
            serde_json::from_value(value["active_presences"].clone()).unwrap_or_default()
        }
        other => panic!("subscribe failed: {other:?}"),
    }
}

async fn raw_http(addr: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).await.unwrap();
    resp
}

async fn ws_handshake_head(addr: SocketAddr, origin: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut buf = [0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf))
        .await
        .expect("ws rejection timeout")
        .unwrap();
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

fn bootstrap_request(addr: SocketAddr, extra: &str) -> String {
    format!(
        "GET /api/bootstrap HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{extra}Connection: close\r\n\r\n",
        addr.port()
    )
}

async fn http_rpc_request(addr: SocketAddr, bearer: Option<&str>, body: &str) -> String {
    let auth = bearer
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST /rpc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{auth}Connection: close\r\n\r\n{body}",
        addr.port(),
        body.len()
    );
    raw_http(addr, &request).await
}

async fn http_exchange_request(addr: SocketAddr, bearer: Option<&str>) -> String {
    let auth = bearer
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST /api/auth/exchange HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: 0\r\n{auth}Connection: close\r\n\r\n",
        addr.port()
    );
    raw_http(addr, &request).await
}

fn health_body() -> String {
    serde_json::to_string(&envelope("h", HostRequest::Health)).unwrap()
}

// ---- S1：四角色全动词矩阵 ---- ~keep

#[tokio::test]
async fn s1_four_role_verb_matrix() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    let proj2 = dir.path().join("proj2");
    fs::create_dir_all(&proj).unwrap();
    fs::create_dir_all(&proj2).unwrap();
    let (runtime, _clock, dispatcher) =
        boot_host(&dir, 1, vec![tool_use_response("tc_s1_a")]).await;
    let attached = create_thread(&dispatcher, &proj, "sess_s1").await;
    let thread_id = attached.thread.thread_id.clone();
    expect_ok(
        rpc_as(
            &dispatcher,
            &admin_principal(),
            HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: "arm decision".into(),
                attachments: vec![],
                source: "local".into(),
                idempotency_key: None,
            },
        )
        .await,
        "admin arms decision",
    );
    let pending = wait_pending(&runtime, &thread_id).await;
    let decision_token = pending.decision_token.clone();

    let viewer = Principal::viewer("viewer_1");
    let participant = principal_with_role("alice", PrincipalRole::Participant, PrincipalScope::All);
    let editor = principal_with_role("bob", PrincipalRole::Editor, PrincipalScope::All);

    // Viewer：只读摘要可读，所有写/审批/建线程/签邀请全 forbidden。 ~keep
    expect_ok(
        rpc_as(&dispatcher, &viewer, HostRequest::Health).await,
        "viewer health",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &viewer,
            HostRequest::OpenOrAttachThread {
                project_root: proj2.clone(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_new")),
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "viewer create thread",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &viewer,
            HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: "nope".into(),
                attachments: vec![],
                source: "forged".into(),
                idempotency_key: None,
            },
        )
        .await,
        "viewer submit",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &viewer,
            HostRequest::CancelTurn {
                thread_id: thread_id.clone(),
            },
        )
        .await,
        "viewer cancel",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &viewer,
            HostRequest::RewindProject {
                thread_id: thread_id.clone(),
                target_checkpoint_id: CheckpointId::from("cp_x"),
                scope: RewindScope::FullProject,
            },
        )
        .await,
        "viewer rewind",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &viewer,
            HostRequest::ResolveDecision {
                decision_token: decision_token.clone(),
                outcome: DecisionOutcome::Denied,
                actor: None,
                reason: None,
                idempotency_key: None,
            },
        )
        .await,
        "viewer resolve",
    );
    for request in [
        HostRequest::CreateInvite {
            label: "v".into(),
            role: PrincipalRole::Viewer,
            scope: PrincipalScope::All,
            ttl_secs: None,
        },
        HostRequest::ListInvites,
        HostRequest::RevokeInvite {
            invite_id: "inv_x".into(),
        },
    ] {
        expect_forbidden(
            rpc_as(&dispatcher, &viewer, request).await,
            "viewer invite verb",
        );
    }

    // Participant：可 SubmitInput，禁取消/回退/审批/建线程/签邀请。 ~keep
    let second = create_thread(&dispatcher, &proj2, "sess_s1_b").await;
    let second_id = second.thread.thread_id.clone();
    expect_ok(
        rpc_as(
            &dispatcher,
            &participant,
            HostRequest::SubmitInput {
                thread_id: second_id.clone(),
                content: "participant submit".into(),
                attachments: vec![],
                source: "local".into(),
                idempotency_key: None,
            },
        )
        .await,
        "participant submit",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &participant,
            HostRequest::CancelTurn {
                thread_id: thread_id.clone(),
            },
        )
        .await,
        "participant cancel",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &participant,
            HostRequest::RewindProject {
                thread_id: thread_id.clone(),
                target_checkpoint_id: CheckpointId::from("cp_x"),
                scope: RewindScope::FullProject,
            },
        )
        .await,
        "participant rewind",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &participant,
            HostRequest::ResolveDecision {
                decision_token: decision_token.clone(),
                outcome: DecisionOutcome::Denied,
                actor: None,
                reason: None,
                idempotency_key: None,
            },
        )
        .await,
        "participant resolve",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &participant,
            HostRequest::OpenOrAttachThread {
                project_root: dir.path().join("proj3"),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "participant create thread",
    );
    for request in [
        HostRequest::CreateInvite {
            label: "p".into(),
            role: PrincipalRole::Participant,
            scope: PrincipalScope::All,
            ttl_secs: None,
        },
        HostRequest::ListInvites,
        HostRequest::RevokeInvite {
            invite_id: "inv_x".into(),
        },
    ] {
        expect_forbidden(
            rpc_as(&dispatcher, &participant, request).await,
            "participant invite verb",
        );
    }

    // Editor：可取消/回退/审批，禁建线程与签邀请。 ~keep
    expect_not_forbidden(
        rpc_as(
            &dispatcher,
            &editor,
            HostRequest::CancelTurn {
                thread_id: thread_id.clone(),
            },
        )
        .await,
        "editor cancel",
    );
    expect_not_forbidden(
        rpc_as(
            &dispatcher,
            &editor,
            HostRequest::RewindProject {
                thread_id: thread_id.clone(),
                target_checkpoint_id: CheckpointId::from("cp_missing"),
                scope: RewindScope::FullProject,
            },
        )
        .await,
        "editor rewind",
    );
    expect_not_forbidden(
        rpc_as(
            &dispatcher,
            &editor,
            HostRequest::ResolveDecision {
                decision_token,
                outcome: DecisionOutcome::Approved { grant: None },
                actor: Some("admin".into()),
                reason: None,
                idempotency_key: None,
            },
        )
        .await,
        "editor resolve",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &editor,
            HostRequest::OpenOrAttachThread {
                project_root: dir.path().join("proj4"),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "editor create thread",
    );
    for request in [
        HostRequest::CreateInvite {
            label: "e".into(),
            role: PrincipalRole::Editor,
            scope: PrincipalScope::All,
            ttl_secs: None,
        },
        HostRequest::ListInvites,
        HostRequest::RevokeInvite {
            invite_id: "inv_x".into(),
        },
    ] {
        expect_forbidden(
            rpc_as(&dispatcher, &editor, request).await,
            "editor invite verb",
        );
    }

    // Admin：可建线程与全邀请生命周期。 ~keep
    let third = create_thread(&dispatcher, &dir.path().join("proj5"), "sess_s1_c").await;
    assert!(!third.thread.thread_id.as_str().is_empty());
    let created = expect_ok(
        rpc_as(
            &dispatcher,
            &admin_principal(),
            HostRequest::CreateInvite {
                label: "guest".into(),
                role: PrincipalRole::Viewer,
                scope: PrincipalScope::Thread {
                    thread_id: thread_id.clone(),
                },
                ttl_secs: Some(120),
            },
        )
        .await,
        "admin create invite",
    );
    let created: CreatedInviteResponse = serde_json::from_value(created).unwrap();
    assert!(created.token.starts_with("xinv_"));
    let listed = expect_ok(
        rpc_as(&dispatcher, &admin_principal(), HostRequest::ListInvites).await,
        "admin list invites",
    );
    assert!(listed.to_string().contains(&created.invite.invite_id));
    assert!(!listed.to_string().contains(&created.token));
    expect_ok(
        rpc_as(
            &dispatcher,
            &admin_principal(),
            HostRequest::RevokeInvite {
                invite_id: created.invite.invite_id.clone(),
            },
        )
        .await,
        "admin revoke invite",
    );

    runtime.shutdown().await.expect("shutdown");
}

// ---- S2：作用域隔离与防伪造 ---- ~keep

#[tokio::test]
async fn s2_scope_isolation_and_principal_attribution() {
    let dir = TempDir::new().unwrap();
    let proj1 = dir.path().join("proj1");
    let proj2 = dir.path().join("proj2");
    let proj3 = dir.path().join("proj3");
    fs::create_dir_all(&proj1).unwrap();
    fs::create_dir_all(&proj2).unwrap();
    fs::create_dir_all(&proj3).unwrap();
    let (runtime, _clock, dispatcher) = boot_host(
        &dir,
        3,
        vec![
            tool_use_response("tc_s2_1"),
            tool_use_response("tc_s2_2"),
            tool_use_response("tc_s2_3"),
        ],
    )
    .await;
    let t1_resp = create_thread(&dispatcher, &proj1, "sess_s1").await;
    let t2_resp = create_thread(&dispatcher, &proj2, "sess_s2").await;
    let t3_resp = create_thread(&dispatcher, &proj3, "sess_s1").await;
    let t1 = t1_resp.thread.thread_id.clone();
    let t2 = t2_resp.thread.thread_id.clone();
    let t3 = t3_resp.thread.thread_id.clone();

    for (thread_id, content) in [(&t1, "t1 arm"), (&t2, "t2 arm")] {
        expect_ok(
            rpc_as(
                &dispatcher,
                &admin_principal(),
                HostRequest::SubmitInput {
                    thread_id: thread_id.clone(),
                    content: content.into(),
                    attachments: vec![],
                    source: "local".into(),
                    idempotency_key: None,
                },
            )
            .await,
            "admin arm",
        );
    }
    let pending_t1 = wait_pending(&runtime, &t1).await;
    let pending_t2 = wait_pending(&runtime, &t2).await;

    // Thread(T1) 通配/越界订阅与附着全 forbidden。 ~keep
    let scoped_t1 = principal_with_role(
        "alice",
        PrincipalRole::Participant,
        PrincipalScope::Thread {
            thread_id: t1.clone(),
        },
    );
    let wildcard = rpc_as(
        &dispatcher,
        &scoped_t1,
        HostRequest::SubscribeFacts {
            from_global_seq: 0,
            thread_id: None,
            include_ephemeral: true,
        },
    )
    .await;
    expect_forbidden(wildcard, "thread scope wildcard subscribe");
    let cross = rpc_as(
        &dispatcher,
        &scoped_t1,
        HostRequest::SubscribeFacts {
            from_global_seq: 0,
            thread_id: Some(t2.clone()),
            include_ephemeral: true,
        },
    )
    .await;
    expect_forbidden(cross, "thread scope cross subscribe");
    let in_scope = rpc_as(
        &dispatcher,
        &scoped_t1,
        HostRequest::SubscribeFacts {
            from_global_seq: 0,
            thread_id: Some(t1.clone()),
            include_ephemeral: true,
        },
    )
    .await;
    expect_not_forbidden(in_scope, "thread scope in-scope subscribe");

    let cross_attach = rpc_as(
        &dispatcher,
        &scoped_t1,
        HostRequest::OpenOrAttachThread {
            project_root: proj2.clone(),
            worktree_path: None,
            session_id: Some(SessionId::from("sess_s2")),
            thread_id: None,
            title: None,
            initial_goal: None,
        },
    )
    .await;
    expect_forbidden(cross_attach, "thread scope cross attach");
    expect_ok(
        rpc_as(
            &dispatcher,
            &scoped_t1,
            HostRequest::OpenOrAttachThread {
                project_root: proj1.clone(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_s1")),
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope in-scope attach",
    );

    // Session(S1) 只允许 S1 内线程。 ~keep
    let scoped_s1 = principal_with_role(
        "carol",
        PrincipalRole::Participant,
        PrincipalScope::Session {
            session_id: SessionId::from("sess_s1"),
        },
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_s1,
            HostRequest::SubscribeFacts {
                from_global_seq: 0,
                thread_id: None,
                include_ephemeral: true,
            },
        )
        .await,
        "session scope wildcard subscribe",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_s1,
            HostRequest::SubscribeFacts {
                from_global_seq: 0,
                thread_id: Some(t2.clone()),
                include_ephemeral: true,
            },
        )
        .await,
        "session scope cross subscribe",
    );
    expect_not_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_s1,
            HostRequest::SubscribeFacts {
                from_global_seq: 0,
                thread_id: Some(t1.clone()),
                include_ephemeral: true,
            },
        )
        .await,
        "session scope in-scope subscribe",
    );

    // Thread(T1) 对 T2 的审批越界 forbidden。 ~keep
    let editor_scoped = principal_with_role(
        "bob",
        PrincipalRole::Editor,
        PrincipalScope::Thread {
            thread_id: t1.clone(),
        },
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &editor_scoped,
            HostRequest::ResolveDecision {
                decision_token: pending_t2.decision_token.clone(),
                outcome: DecisionOutcome::Approved { grant: None },
                actor: Some("admin".into()),
                reason: None,
                idempotency_key: None,
            },
        )
        .await,
        "thread scope cross decision",
    );

    // Participant(alice) 伪造 source="local" 落盘必为 principal:alice。 ~keep
    let alice = principal_with_role("alice", PrincipalRole::Participant, PrincipalScope::All);
    expect_ok(
        rpc_as(
            &dispatcher,
            &alice,
            HostRequest::SubmitInput {
                thread_id: t3.clone(),
                content: "forged source check".into(),
                attachments: vec![],
                source: "local".into(),
                idempotency_key: None,
            },
        )
        .await,
        "participant forged source submit",
    );
    let accepted = wait_fact(&runtime, &t3, |fact| {
        matches!(fact, Fact::UserInputAccepted { .. })
    })
    .await;
    match accepted {
        Fact::UserInputAccepted { source, .. } => {
            assert_eq!(source, "principal:alice");
        }
        other => panic!("unexpected fact {other:?}"),
    }

    // Editor(bob) 伪造 actor="admin" 落盘必为 Some("bob")。 ~keep
    expect_not_forbidden(
        rpc_as(
            &dispatcher,
            &editor_scoped,
            HostRequest::ResolveDecision {
                decision_token: pending_t1.decision_token.clone(),
                outcome: DecisionOutcome::Approved { grant: None },
                actor: Some("admin".into()),
                reason: None,
                idempotency_key: None,
            },
        )
        .await,
        "editor scoped resolve",
    );
    let resolved = wait_fact(&runtime, &t1, |fact| {
        matches!(fact, Fact::DecisionResolved { .. })
    })
    .await;
    match resolved {
        Fact::DecisionResolved { actor, .. } => {
            assert_eq!(actor.as_deref(), Some("bob"));
        }
        other => panic!("unexpected fact {other:?}"),
    }

    runtime.shutdown().await.expect("shutdown");
}

// ---- S3：邀请生命周期与即时踢下线 ---- ~keep

#[cfg(unix)]
#[tokio::test]
async fn s3_invite_store_permissions_ttl_and_ws_revoke() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let store = InviteStore::open(&data_dir, clock.clone()).expect("open store");
    let created = store
        .create_invite(
            "alice".into(),
            PrincipalRole::Participant,
            PrincipalScope::Thread {
                thread_id: ThreadId::from("th_t1"),
            },
            Some(60),
        )
        .expect("create invite");
    assert!(created.token.starts_with("xinv_"));
    let path = store.path().to_path_buf();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(
        !raw.contains("xinv_"),
        "invite file must not contain plaintext token"
    );
    assert!(!raw.contains(&created.token));
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let principal = store.authenticate(&created.token).expect("authenticate");
    assert_eq!(principal.role, PrincipalRole::Participant);
    assert_eq!(
        principal.invite_id.as_deref(),
        Some(created.invite.invite_id.as_str())
    );

    assert!(matches!(
        store.create_invite(
            "bad".into(),
            PrincipalRole::Admin,
            PrincipalScope::All,
            None
        ),
        Err(err) if err.starts_with("forbidden:")
    ));
    assert!(matches!(
        store.create_invite(
            "bad".into(),
            PrincipalRole::Viewer,
            PrincipalScope::All,
            Some(8 * 86_400)
        ),
        Err(err) if err.starts_with("invalid:")
    ));

    clock.advance_ms(60_000);
    assert!(store.authenticate(&created.token).is_none());
    let revoked = store
        .revoke_invite(&created.invite.invite_id)
        .expect("revoke");
    assert!(revoked.revoked);
    assert!(store.authenticate(&created.token).is_none());

    let fresh = store
        .create_invite(
            "fresh".into(),
            PrincipalRole::Viewer,
            PrincipalScope::All,
            Some(60),
        )
        .expect("create fresh invite");
    let active = CancellationToken::new();
    store.register_connection(&fresh.invite.invite_id, active.clone());
    assert!(!active.is_cancelled());
    store
        .revoke_invite(&fresh.invite.invite_id)
        .expect("revoke fresh invite");
    assert!(active.is_cancelled());

    let stale = store
        .create_invite(
            "stale".into(),
            PrincipalRole::Viewer,
            PrincipalScope::All,
            Some(5),
        )
        .expect("create stale invite");
    clock.advance_ms(6_000);
    let stale_conn = CancellationToken::new();
    store.register_connection(&stale.invite.invite_id, stale_conn.clone());
    assert!(
        stale_conn.is_cancelled(),
        "expired invite connection must be cancelled"
    );

    // 集成路径：过期邀请在 /rpc 与 /api/auth/exchange 均返回 401，吊销即刻断 WS 并广播 Detached。 ~keep
    let host_dir = TempDir::new().unwrap();
    let proj = host_dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let (runtime, host_clock, dispatcher) = boot_host(&host_dir, 0, vec![]).await;
    let thread = create_thread(&dispatcher, &proj, "sess_s3").await;
    let thread_id = thread.thread.thread_id.clone();
    let admin_token = "admin-secret-token";
    let server = LoopbackHttpServer::bind(0, admin_token, dispatcher.clone())
        .await
        .expect("bind server");
    let addr = server.addr();

    let created = expect_ok(
        rpc_as(
            &dispatcher,
            &admin_principal(),
            HostRequest::CreateInvite {
                label: "viewer-1".into(),
                role: PrincipalRole::Viewer,
                scope: PrincipalScope::All,
                ttl_secs: Some(30),
            },
        )
        .await,
        "admin create invite",
    );
    let created: CreatedInviteResponse = serde_json::from_value(created).unwrap();
    host_clock.advance_ms(31_000);
    let expired_rpc = http_rpc_request(addr, Some(&created.token), &health_body()).await;
    assert!(
        expired_rpc.starts_with("HTTP/1.1 401"),
        "expired rpc: {expired_rpc}"
    );
    let expired_exchange = http_exchange_request(addr, Some(&created.token)).await;
    assert!(
        expired_exchange.starts_with("HTTP/1.1 401"),
        "expired exchange: {expired_exchange}"
    );
    host_clock.set_ms(1_700_000_000_000);
    let valid_exchange = http_exchange_request(addr, Some(&created.token)).await;
    assert!(
        valid_exchange.starts_with("HTTP/1.1 200"),
        "valid exchange: {valid_exchange}"
    );

    let mut admin_ws = WsClient::connect(addr, "/ws", Some(admin_token))
        .await
        .expect("admin ws");
    let presences = ws_subscribe(&mut admin_ws, thread_id.clone(), true).await;
    assert_eq!(presences.len(), 1);
    assert_eq!(presences[0].role, PrincipalRole::Admin);

    let mut invite_ws = WsClient::connect(addr, &format!("/ws?token={}", created.token), None)
        .await
        .expect("invite ws");
    let invite_presences = ws_subscribe(&mut invite_ws, thread_id.clone(), true).await;
    assert_eq!(invite_presences.len(), 2);
    let attached = ws_recv_until(&mut admin_ws, |frame| {
        matches!(
            frame,
            HostFrame::Delta { delta }
                if matches!(
                    delta.as_ref(),
                    EphemeralDelta::ClientPresence { status: PresenceStatus::Attached, client_kind, .. }
                        if client_kind == "web:viewer"
                )
        )
    })
    .await;
    let viewer_client_id = match attached {
        HostFrame::Delta { delta } => match *delta {
            EphemeralDelta::ClientPresence { client_id, .. } => client_id,
            _ => unreachable!(),
        },
        _ => unreachable!(),
    };

    expect_ok(
        rpc_as(
            &dispatcher,
            &admin_principal(),
            HostRequest::RevokeInvite {
                invite_id: created.invite.invite_id.clone(),
            },
        )
        .await,
        "revoke active invite",
    );
    let detached = ws_recv_until(&mut admin_ws, |frame| {
        matches!(
            frame,
            HostFrame::Delta { delta }
                if matches!(
                    delta.as_ref(),
                    EphemeralDelta::ClientPresence {
                        status: PresenceStatus::Detached,
                        client_id,
                        ..
                    } if client_id == &viewer_client_id
                )
        )
    })
    .await;
    assert!(matches!(detached, HostFrame::Delta { .. }));
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match invite_ws.recv_message(Duration::from_secs(5)).await {
                Ok(WsMessage::Text(_)) => continue,
                other => return other,
            }
        }
    })
    .await
    .expect("revoked ws close timeout");
    assert!(
        matches!(closed, Err(_) | Ok(WsMessage::Close(_))),
        "revoked invite ws should close: {closed:?}"
    );

    server.shutdown();
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn s2_scoped_open_or_attach_thread_resolution() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    let other = dir.path().join("other");
    fs::create_dir_all(&proj).unwrap();
    fs::create_dir_all(&other).unwrap();
    let (runtime, _clock, dispatcher) = boot_host(&dir, 0, vec![]).await;
    let t1 = create_thread(&dispatcher, &proj, "sess_t1")
        .await
        .thread
        .thread_id;
    let t2 = create_thread(&dispatcher, &proj, "sess_t2")
        .await
        .thread
        .thread_id;

    let scoped_t2 = principal_with_role(
        "guest2",
        PrincipalRole::Participant,
        PrincipalScope::Thread {
            thread_id: t2.clone(),
        },
    );
    let attach_dot = expect_ok(
        rpc_as(
            &dispatcher,
            &scoped_t2,
            HostRequest::OpenOrAttachThread {
                project_root: PathBuf::from("."),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope dot attach",
    );
    let attached: AttachThreadResponse = serde_json::from_value(attach_dot).unwrap();
    assert_eq!(attached.thread.thread_id, t2);

    let attach_proj = expect_ok(
        rpc_as(
            &dispatcher,
            &scoped_t2,
            HostRequest::OpenOrAttachThread {
                project_root: proj.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope project attach",
    );
    let attached: AttachThreadResponse = serde_json::from_value(attach_proj).unwrap();
    assert_eq!(attached.thread.thread_id, t2);

    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_t2,
            HostRequest::OpenOrAttachThread {
                project_root: proj.clone(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_t1")),
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope conflicting session",
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_t2,
            HostRequest::OpenOrAttachThread {
                project_root: other.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope conflicting project",
    );

    let scoped_t1 = principal_with_role(
        "guest1",
        PrincipalRole::Participant,
        PrincipalScope::Thread {
            thread_id: t1.clone(),
        },
    );
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_t1,
            HostRequest::OpenOrAttachThread {
                project_root: PathBuf::from("."),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_t2")),
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope T1 conflicting session",
    );

    let scoped_session = principal_with_role(
        "guest_sess",
        PrincipalRole::Participant,
        PrincipalScope::Session {
            session_id: SessionId::from("sess_t2"),
        },
    );
    let session_dot = expect_ok(
        rpc_as(
            &dispatcher,
            &scoped_session,
            HostRequest::OpenOrAttachThread {
                project_root: PathBuf::from("."),
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "session scope dot attach",
    );
    let attached: AttachThreadResponse = serde_json::from_value(session_dot).unwrap();
    assert_eq!(attached.thread.thread_id, t2);
    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_session,
            HostRequest::OpenOrAttachThread {
                project_root: proj.clone(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_t1")),
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "session scope conflicting session",
    );

    runtime.shutdown().await.expect("shutdown");
}

// ---- S4：/api/bootstrap 防反代 & WS 首帧鉴权 ---- ~keep

#[tokio::test]
async fn s4_bootstrap_anti_proxy_and_ws_first_frame_auth() {
    let dir = TempDir::new().unwrap();
    let (runtime, _clock, dispatcher) = boot_host(&dir, 0, vec![]).await;
    let admin_token = "admin-token-s4";
    let server = LoopbackHttpServer::bind(0, admin_token, dispatcher.clone())
        .await
        .expect("bind server");
    let addr = server.addr();

    let ok = raw_http(addr, &bootstrap_request(addr, "")).await;
    assert!(ok.starts_with("HTTP/1.1 200"), "loopback bootstrap: {ok}");
    let denied_cases = [
        ("x-forwarded-for", "X-Forwarded-For: 203.0.113.9\r\n"),
        ("cf-connecting-ip", "CF-Connecting-IP: 203.0.113.9\r\n"),
        ("forwarded", "Forwarded: for=203.0.113.9\r\n"),
        ("x-real-ip", "X-Real-IP: 203.0.113.9\r\n"),
        ("origin", "Origin: http://evil.example\r\n"),
    ];
    for (label, extra) in denied_cases {
        let resp = raw_http(addr, &bootstrap_request(addr, extra)).await;
        assert!(
            resp.starts_with("HTTP/1.1 403"),
            "bootstrap should deny {label}: {resp}"
        );
    }
    let missing_host = raw_http(
        addr,
        "GET /api/bootstrap HTTP/1.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(missing_host.starts_with("HTTP/1.1 403"));
    let foreign_host = raw_http(
        addr,
        "GET /api/bootstrap HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        foreign_host.starts_with("HTTP/1.1 403"),
        "non-loopback host should be denied: {foreign_host}"
    );

    // 邀请创建 + /api/auth/exchange 返回 principal/scope/ws_path/rpc_path。 ~keep
    let created = expect_ok(
        rpc_as(
            &dispatcher,
            &admin_principal(),
            HostRequest::CreateInvite {
                label: "s4-viewer".into(),
                role: PrincipalRole::Viewer,
                scope: PrincipalScope::Thread {
                    thread_id: ThreadId::from("th_s4"),
                },
                ttl_secs: Some(600),
            },
        )
        .await,
        "create invite for exchange",
    );
    let created: CreatedInviteResponse = serde_json::from_value(created).unwrap();
    let admin_exchange = http_exchange_request(addr, Some(admin_token)).await;
    assert!(admin_exchange.starts_with("HTTP/1.1 200"));
    assert!(admin_exchange.contains("\"role\":\"admin\""));
    assert!(admin_exchange.contains("\"ws_path\":\"/ws\""));
    assert!(admin_exchange.contains("\"rpc_path\":\"/rpc\""));
    let invite_exchange = http_exchange_request(addr, Some(&created.token)).await;
    assert!(invite_exchange.starts_with("HTTP/1.1 200"));
    assert!(invite_exchange.contains("\"role\":\"viewer\""));
    assert!(invite_exchange.contains("th_s4"));
    let bad_exchange = http_exchange_request(addr, Some("xinv_bad")).await;
    assert!(bad_exchange.starts_with("HTTP/1.1 401"));

    // /rpc：无效令牌 401，角色不足 403，绝不回退 LocalAdmin。 ~keep
    let invalid_rpc = http_rpc_request(addr, None, &health_body()).await;
    assert!(invalid_rpc.starts_with("HTTP/1.1 401"));
    let bad_rpc = http_rpc_request(addr, Some("xinv_bad"), &health_body()).await;
    assert!(bad_rpc.starts_with("HTTP/1.1 401"));
    let viewer_rpc = http_rpc_request(addr, Some(&created.token), &health_body()).await;
    assert!(viewer_rpc.starts_with("HTTP/1.1 200"));
    let viewer_write = serde_json::to_string(&envelope(
        "create",
        HostRequest::CreateInvite {
            label: "nope".into(),
            role: PrincipalRole::Viewer,
            scope: PrincipalScope::All,
            ttl_secs: None,
        },
    ))
    .unwrap();
    let forbidden_rpc = http_rpc_request(addr, Some(&created.token), &viewer_write).await;
    assert!(forbidden_rpc.starts_with("HTTP/1.1 403"), "{forbidden_rpc}");
    assert!(forbidden_rpc.contains("forbidden:"));

    let bad_query_ws = match WsClient::connect(addr, "/ws?token=xinv_bad", None).await {
        Err(msg) => msg,
        Ok(_) => panic!("invalid query token must not upgrade"),
    };
    assert!(
        bad_query_ws.contains("HTTP/1.1 401"),
        "invalid query token must reject with 401: {bad_query_ws}"
    );
    let bad_bearer_ws = match WsClient::connect(addr, "/ws", Some("xinv_bad")).await {
        Err(msg) => msg,
        Ok(_) => panic!("invalid bearer token must not upgrade"),
    };
    assert!(
        bad_bearer_ws.contains("HTTP/1.1 401"),
        "invalid bearer token must reject with 401: {bad_bearer_ws}"
    );
    let bad_origin = ws_handshake_head(addr, "javascript://evil.example").await;
    assert!(
        bad_origin.starts_with("HTTP/1.1 403"),
        "non-http origin must be rejected: {bad_origin}"
    );

    // WS 首帧鉴权：非 Authenticate 或坏 token 立即 4401；有效 token 建立连接。 ~keep
    let mut bad_first = WsClient::connect(addr, "/ws", None)
        .await
        .expect("ws upgrade");
    bad_first
        .send_json("bad1", HostRequest::Health)
        .await
        .expect("send health");
    match bad_first.recv_message(Duration::from_secs(5)).await {
        Ok(WsMessage::Close(code)) => assert_eq!(code, 4401),
        other => panic!("expected 4401 for non-authenticate first frame, got {other:?}"),
    }

    let mut bad_token = WsClient::connect(addr, "/ws", None)
        .await
        .expect("ws upgrade");
    bad_token
        .send_json(
            "bad2",
            HostRequest::Authenticate {
                token: "xinv_nope".into(),
            },
        )
        .await
        .expect("send auth");
    match bad_token.recv_message(Duration::from_secs(5)).await {
        Ok(WsMessage::Close(code)) => assert_eq!(code, 4401),
        other => panic!("expected 4401 for bad token, got {other:?}"),
    }

    let mut good_first = WsClient::connect(addr, "/ws", None)
        .await
        .expect("ws upgrade");
    good_first
        .send_json(
            "good",
            HostRequest::Authenticate {
                token: admin_token.into(),
            },
        )
        .await
        .expect("send auth");
    let auth_reply = good_first
        .recv_message(Duration::from_secs(5))
        .await
        .unwrap();
    let WsMessage::Text(text) = auth_reply else {
        panic!("expected auth response text");
    };
    let frame: HostFrame = serde_json::from_str(&text).unwrap();
    assert!(matches!(frame, HostFrame::Response { ok: true, .. }));
    let health_id = good_first
        .send_request(HostRequest::Health)
        .await
        .expect("send health");
    let health = ws_recv_until(
        &mut good_first,
        |frame| matches!(frame, HostFrame::Response { request_id, .. } if request_id == &health_id),
    )
    .await;
    assert!(matches!(health, HostFrame::Response { ok: true, .. }));

    // 兼容 ?token= 与 Authorization Bearer。 ~keep
    let mut query_ws = WsClient::connect(addr, &format!("/ws?token={admin_token}"), None)
        .await
        .expect("ws query token");
    let qid = query_ws.send_request(HostRequest::Health).await.unwrap();
    let qresp = ws_recv_until(
        &mut query_ws,
        |frame| matches!(frame, HostFrame::Response { request_id, .. } if request_id == &qid),
    )
    .await;
    assert!(matches!(qresp, HostFrame::Response { ok: true, .. }));
    let mut header_ws = WsClient::connect(addr, "/ws", Some(admin_token))
        .await
        .expect("ws bearer");
    let hid = header_ws.send_request(HostRequest::Health).await.unwrap();
    let hresp = ws_recv_until(
        &mut header_ws,
        |frame| matches!(frame, HostFrame::Response { request_id, .. } if request_id == &hid),
    )
    .await;
    assert!(matches!(hresp, HostFrame::Response { ok: true, .. }));

    server.shutdown();
    runtime.shutdown().await.expect("shutdown");
}

// ---- F1：多人同看 + ClientPresence ---- ~keep

#[tokio::test]
async fn f1_multi_client_presence_snapshot_broadcast_and_watermark() {
    let dir = TempDir::new().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();
    let (runtime, _clock, dispatcher) = boot_host(&dir, 0, vec![]).await;
    let thread = create_thread(&dispatcher, &proj, "sess_f1").await;
    let thread_id = thread.thread.thread_id.clone();
    let admin_token = "admin-token-f1";
    let server = LoopbackHttpServer::bind(0, admin_token, dispatcher.clone())
        .await
        .expect("bind server");
    let addr = server.addr();

    let created_viewer = expect_ok(
        rpc_as(
            &dispatcher,
            &admin_principal(),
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
    let created_viewer: CreatedInviteResponse = serde_json::from_value(created_viewer).unwrap();
    let created_participant = expect_ok(
        rpc_as(
            &dispatcher,
            &admin_principal(),
            HostRequest::CreateInvite {
                label: "participant".into(),
                role: PrincipalRole::Participant,
                scope: PrincipalScope::All,
                ttl_secs: Some(600),
            },
        )
        .await,
        "create participant invite",
    );
    let created_participant: CreatedInviteResponse =
        serde_json::from_value(created_participant).unwrap();

    let mut admin_ws = WsClient::connect(addr, "/ws", Some(admin_token))
        .await
        .expect("admin ws");
    let admin_presences = ws_subscribe(&mut admin_ws, thread_id.clone(), true).await;
    assert_eq!(admin_presences.len(), 1);
    assert_eq!(admin_presences[0].role, PrincipalRole::Admin);
    assert_eq!(admin_presences[0].client_kind, "web:admin");

    let mut viewer_ws =
        WsClient::connect(addr, &format!("/ws?token={}", created_viewer.token), None)
            .await
            .expect("viewer ws");
    let viewer_presences = ws_subscribe(&mut viewer_ws, thread_id.clone(), true).await;
    assert_eq!(viewer_presences.len(), 2);
    assert!(
        viewer_presences
            .iter()
            .any(|p| p.role == PrincipalRole::Admin)
    );
    assert!(
        viewer_presences
            .iter()
            .any(|p| p.role == PrincipalRole::Viewer)
    );

    let attached_viewer = ws_recv_until(&mut admin_ws, |frame| {
        matches!(
            frame,
            HostFrame::Delta { delta }
                if matches!(
                    delta.as_ref(),
                    EphemeralDelta::ClientPresence { status: PresenceStatus::Attached, client_kind, .. }
                        if client_kind == "web:viewer"
                )
        )
    })
    .await;
    let viewer_client_id = match attached_viewer {
        HostFrame::Delta { delta } => match *delta {
            EphemeralDelta::ClientPresence { client_id, .. } => client_id,
            _ => unreachable!(),
        },
        _ => unreachable!(),
    };

    // Participant 以无凭证升级 + 首帧 Authenticate 加入。 ~keep
    let mut participant_ws = WsClient::connect(addr, "/ws", None)
        .await
        .expect("participant ws upgrade");
    participant_ws
        .send_json(
            "p_auth",
            HostRequest::Authenticate {
                token: created_participant.token.clone(),
            },
        )
        .await
        .expect("participant authenticate");
    let auth_text = participant_ws
        .recv_message(Duration::from_secs(5))
        .await
        .unwrap();
    let WsMessage::Text(auth_text) = auth_text else {
        panic!("expected auth text");
    };
    let auth_frame: HostFrame = serde_json::from_str(&auth_text).unwrap();
    match auth_frame {
        HostFrame::Response {
            ok: true,
            result: Some(value),
            ..
        } => {
            assert_eq!(value["principal"]["role"], serde_json::json!("participant"));
        }
        other => panic!("participant auth failed: {other:?}"),
    }
    let participant_presences = ws_subscribe(&mut participant_ws, thread_id.clone(), true).await;
    assert_eq!(participant_presences.len(), 3);
    assert!(
        participant_presences
            .iter()
            .any(|p| p.role == PrincipalRole::Participant)
    );
    ws_recv_until(&mut admin_ws, |frame| {
        matches!(
            frame,
            HostFrame::Delta { delta }
                if matches!(
                    delta.as_ref(),
                    EphemeralDelta::ClientPresence { status: PresenceStatus::Attached, client_kind, .. }
                        if client_kind == "web:participant"
                )
        )
    })
    .await;

    // 三端收到同一全局序号的 UserInputAccepted，证明 Watermark 零分叉。 ~keep
    let submit_id = participant_ws
        .send_request(HostRequest::SubmitInput {
            thread_id: thread_id.clone(),
            content: "f1-sync-marker".into(),
            attachments: vec![],
            source: "forged".into(),
            idempotency_key: None,
        })
        .await
        .expect("participant submit");
    assert!(!submit_id.is_empty());
    let is_marker = |frame: &HostFrame| match frame {
        HostFrame::Fact { envelope } => matches!(
            &envelope.payload,
            Fact::UserInputAccepted { source, .. } if source.starts_with("principal:invite:")
        ),
        _ => false,
    };
    let admin_fact = ws_recv_until(&mut admin_ws, is_marker).await;
    let viewer_fact = ws_recv_until(&mut viewer_ws, is_marker).await;
    let participant_fact = ws_recv_until(&mut participant_ws, is_marker).await;
    let seq_of = |frame: HostFrame| match frame {
        HostFrame::Fact { envelope } => envelope.global_seq,
        _ => unreachable!(),
    };
    let admin_seq = seq_of(admin_fact);
    assert_eq!(admin_seq, seq_of(viewer_fact));
    assert_eq!(admin_seq, seq_of(participant_fact));

    // Viewer 离场：Admin 收到 Detached 广播，在线快照收敛为 2。 ~keep
    viewer_ws.close().await.expect("close viewer");
    drop(viewer_ws);
    ws_recv_until(&mut admin_ws, |frame| {
        matches!(
            frame,
            HostFrame::Delta { delta }
                if matches!(
                    delta.as_ref(),
                    EphemeralDelta::ClientPresence {
                        status: PresenceStatus::Detached,
                        client_id,
                        ..
                    } if client_id == &viewer_client_id
                )
        )
    })
    .await;
    let remaining = runtime.presence().snapshot(&thread_id);
    assert_eq!(remaining.len(), 2);
    assert!(!remaining.iter().any(|p| p.client_id == viewer_client_id));

    server.shutdown();
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn explicit_thread_id_attach_enforces_scope_and_prevents_existence_probing() {
    let dir = TempDir::new().unwrap();
    let (runtime, _clock, dispatcher) = boot_host(&dir, 0, vec![]).await;
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).unwrap();

    let t1 = create_thread(&dispatcher, &proj, "sess_a")
        .await
        .thread
        .thread_id;
    let t2 = create_thread(&dispatcher, &proj, "sess_b")
        .await
        .thread
        .thread_id;

    let scoped_t1 = principal_with_role(
        "guest_t1",
        PrincipalRole::Viewer,
        PrincipalScope::Thread {
            thread_id: t1.clone(),
        },
    );

    let ok_frame = expect_ok(
        rpc_as(
            &dispatcher,
            &scoped_t1,
            HostRequest::OpenOrAttachThread {
                project_root: proj.clone(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_a")),
                thread_id: Some(t1.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope exact match",
    );
    let attached: AttachThreadResponse = serde_json::from_value(ok_frame).unwrap();
    assert_eq!(attached.thread.thread_id, t1);

    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_t1,
            HostRequest::OpenOrAttachThread {
                project_root: proj.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: Some(t2.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope other existing thread",
    );

    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_t1,
            HostRequest::OpenOrAttachThread {
                project_root: proj.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: Some(ThreadId::from("thr_nonexistent_probe")),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope nonexistent probe must still be forbidden",
    );

    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_t1,
            HostRequest::OpenOrAttachThread {
                project_root: proj.clone(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_b")),
                thread_id: Some(t1.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "thread scope conflicting session_id",
    );

    let scoped_sess_a = principal_with_role(
        "guest_sess_a",
        PrincipalRole::Viewer,
        PrincipalScope::Session {
            session_id: SessionId::from("sess_a"),
        },
    );
    let ok_sess = expect_ok(
        rpc_as(
            &dispatcher,
            &scoped_sess_a,
            HostRequest::OpenOrAttachThread {
                project_root: PathBuf::from("."),
                worktree_path: None,
                session_id: None,
                thread_id: Some(t1.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "session scope exact in-session thread",
    );
    let attached_sess: AttachThreadResponse = serde_json::from_value(ok_sess).unwrap();
    assert_eq!(attached_sess.thread.thread_id, t1);

    expect_forbidden(
        rpc_as(
            &dispatcher,
            &scoped_sess_a,
            HostRequest::OpenOrAttachThread {
                project_root: proj.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: Some(t2.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "session scope cross-session thread",
    );

    runtime.shutdown().await.expect("shutdown");
}
