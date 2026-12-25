//! `xylitol-host` 端到端 TDD 集成测试：`rutis` 装配与关闭、多客户端 UDS 广播、回环 HTTP 鉴权、同仓串行/Worktree 并行。

use async_trait::async_trait;
use std::collections::VecDeque;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::{Clock, ManualClock, default_verify_resume};
use xylitol_host::*;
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

struct SuspendOnceGate {
    armed: Mutex<bool>,
    clock: Arc<ManualClock>,
}

#[async_trait]
impl DecisionGate for SuspendOnceGate {
    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok("host_policy_v1".into())
    }

    async fn evaluate(&self, req: GateRequest) -> Result<GateVerdict, GateError> {
        let mut armed = self.armed.lock().unwrap();
        if *armed {
            *armed = false;
            return Ok(GateVerdict::Suspend(EscalationRequest {
                decision_token: DecisionToken::from("dec_shared_1"),
                policy_hash: "host_policy_v1".into(),
                request_kind: DecisionRequestKind::ToolExecution,
                violation_summary: req.summary,
                suggested_grant: None,
                expires_at_ms: self.clock.now_ms() + 3_600_000,
            }));
        }
        Ok(GateVerdict::Allow {
            policy_hash: "host_policy_v1".into(),
        })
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

struct NoopWriteTool(ToolDescriptor);

#[async_trait]
impl Tool for NoopWriteTool {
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

#[cfg(unix)]
#[tokio::test]
async fn rutis_host_uds_multi_client_catchup_and_decision_broadcast() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.clock = Some(clock.clone());
    cfg.extensions.decision_gate = Some(Arc::new(SuspendOnceGate {
        armed: Mutex::new(true),
        clock: clock.clone(),
    }));
    cfg.extensions.provider = Some(Arc::new(FixedProvider::new(vec![
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "need write".into(),
            reasoning: None,
            tool_calls: vec![ProviderToolCall {
                tool_call_id: ToolCallId::from("tc_1"),
                wire_name: "write_file".into(),
                arguments_json: "{}".into(),
            }],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::ToolUse,
        },
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "finished".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
    ])));
    cfg.extensions
        .tools
        .push(Arc::new(NoopWriteTool(ToolDescriptor {
            plugin_id: "builtin".into(),
            wire_name: "write_file".into(),
            version: "1.0.0".into(),
            schema_digest: "d".into(),
            description: "write".into(),
            json_schema: serde_json::json!({"type": "object"}),
            side_effect: SideEffectClass::ProjectWrite,
            idempotent_hint: false,
        })));

    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let sock_path = dir.path().join("run/host.sock");
    let uds = UdsServer::bind(&sock_path, dispatcher)
        .await
        .expect("bind uds");

    // ~keep 校验 UDS 文件权限严格为 0600。
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let stream_a = UnixStream::connect(&sock_path).await.unwrap();
    let (ra, mut wa) = stream_a.into_split();
    let mut lines_a = BufReader::new(ra).lines();

    let open_req = HostRequestEnvelope {
        request_id: "r1".into(),
        request: HostRequest::OpenOrAttachThread {
            project_root: project.clone(),
            worktree_path: None,
            session_id: Some(SessionId::from("sess_shared")),
            thread_id: None,
            title: Some("shared".into()),
            initial_goal: Some("verify multi-client".into()),
        },
    };
    wa.write_all(format!("{}\n", serde_json::to_string(&open_req).unwrap()).as_bytes())
        .await
        .unwrap();
    let open_resp: HostFrame =
        serde_json::from_str(&lines_a.next_line().await.unwrap().unwrap()).unwrap();
    let thread_id = match open_resp {
        HostFrame::Response {
            ok: true,
            result: Some(val),
            ..
        } => {
            let attach: AttachThreadResponse = serde_json::from_value(val).unwrap();
            attach.thread.thread_id
        }
        other => panic!("unexpected open response: {other:?}"),
    };

    let stream_b = UnixStream::connect(&sock_path).await.unwrap();
    let (rb, mut wb) = stream_b.into_split();
    let mut lines_b = BufReader::new(rb).lines();
    let sub_req = HostRequestEnvelope {
        request_id: "sub1".into(),
        request: HostRequest::SubscribeFacts {
            from_global_seq: 0,
            thread_id: Some(thread_id.clone()),
            include_ephemeral: false,
        },
    };
    wb.write_all(format!("{}\n", serde_json::to_string(&sub_req).unwrap()).as_bytes())
        .await
        .unwrap();
    let _sub_ack = lines_b.next_line().await.unwrap().unwrap();

    let submit_req = HostRequestEnvelope {
        request_id: "r2".into(),
        request: HostRequest::SubmitInput {
            thread_id: thread_id.clone(),
            content: "write something".into(),
            attachments: vec![],
            source: "tui".into(),
            idempotency_key: None,
        },
    };
    wa.write_all(format!("{}\n", serde_json::to_string(&submit_req).unwrap()).as_bytes())
        .await
        .unwrap();
    let _submit_ack = lines_a.next_line().await.unwrap().unwrap();

    loop {
        let line = tokio::time::timeout(Duration::from_secs(5), lines_b.next_line())
            .await
            .expect("wait decision_requested")
            .unwrap()
            .unwrap();
        let frame: HostFrame = serde_json::from_str(&line).unwrap();
        if let HostFrame::Fact { envelope } = frame
            && matches!(envelope.payload, Fact::DecisionRequested { .. })
        {
            break;
        }
    }

    let decide_req = HostRequestEnvelope {
        request_id: "r3".into(),
        request: HostRequest::ResolveDecision {
            decision_token: DecisionToken::from("dec_shared_1"),
            outcome: DecisionOutcome::Approved { grant: None },
            actor: Some("client_a".into()),
            reason: None,
            idempotency_key: None,
        },
    };
    wa.write_all(format!("{}\n", serde_json::to_string(&decide_req).unwrap()).as_bytes())
        .await
        .unwrap();
    let _decide_ack = lines_a.next_line().await.unwrap().unwrap();

    let mut saw_resolved = false;
    let mut saw_completed = false;
    while !(saw_resolved && saw_completed) {
        let line = tokio::time::timeout(Duration::from_secs(5), lines_b.next_line())
            .await
            .expect("wait turn completed")
            .unwrap()
            .unwrap();
        let frame: HostFrame = serde_json::from_str(&line).unwrap();
        if let HostFrame::Fact { envelope } = frame {
            match envelope.payload {
                Fact::DecisionResolved { .. } => saw_resolved = true,
                Fact::TurnCompleted { .. } => saw_completed = true,
                _ => {}
            }
        }
    }

    uds.shutdown();
    runtime.shutdown().await.expect("clean rutis shutdown");
}

#[tokio::test]
async fn loopback_http_enforces_bearer_token_and_serves_rpc() {
    let dir = TempDir::new().unwrap();
    let cfg = HostConfig::new(dir.path().join("data"));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot"));
    let server = LoopbackHttpServer::bind(0, "secret-token", HostDispatcher::new(runtime.clone()))
        .await
        .expect("bind http");

    let body = serde_json::to_string(&HostRequestEnvelope {
        request_id: "h1".into(),
        request: HostRequest::Health,
    })
    .unwrap();
    let unauth_resp = send_raw_http_post(server.addr(), "/rpc", None, &body).await;
    assert!(unauth_resp.starts_with("HTTP/1.1 401"));

    let auth_resp = send_raw_http_post(server.addr(), "/rpc", Some("secret-token"), &body).await;
    assert!(auth_resp.starts_with("HTTP/1.1 200"));
    assert!(auth_resp.contains("\"ok\":true"));

    server.shutdown();
    runtime.shutdown().await.expect("shutdown");
}

async fn send_raw_http_post(
    addr: std::net::SocketAddr,
    path: &str,
    bearer: Option<&str>,
    body: &str,
) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let auth_header = bearer
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{auth_header}Connection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).await.unwrap();
    resp
}

#[test]
fn write_coordinator_serializes_same_repo_and_allows_opt_in_worktree_parallelism() {
    let dir = TempDir::new().unwrap();
    let repo_main = dir.path().join("repo");
    let repo_wt = dir.path().join("repo-wt-b");
    fs::create_dir_all(&repo_main).unwrap();
    fs::create_dir_all(&repo_wt).unwrap();

    let coord = ProjectWriteCoordinator::new();
    let permit_main = coord
        .try_acquire_write_permit(&repo_main)
        .expect("first permit on main repo");

    // ~keep 同仓第二个写者默认被阻塞串行保护。
    assert!(coord.try_acquire_write_permit(&repo_main).is_none());

    // ~keep 显式 Opt-in 独立 worktree 映射到不同目录键，可立即并行获取写许可。
    let permit_wt = coord
        .try_acquire_write_permit(&repo_wt)
        .expect("opt-in worktree can write in parallel");

    drop(permit_main);
    drop(permit_wt);
    assert!(coord.try_acquire_write_permit(&repo_main).is_some());
}

struct GatedProvider {
    started: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    calls: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl ModelProvider for GatedProvider {
    fn provider_id(&self) -> &str {
        "gated"
    }

    async fn complete(
        &self,
        _req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        let idx = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if idx == 0 {
            self.started.notify_one();
            self.release.notified().await;
        }
        Ok(LlmResponse {
            model_id: "m".into(),
            assistant_text: format!("done {idx}"),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        })
    }
}

#[tokio::test]
async fn host_holds_write_permit_across_background_turn_and_allows_running_steer() {
    let dir = TempDir::new().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();

    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.provider = Some(Arc::new(GatedProvider {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
        calls: std::sync::atomic::AtomicUsize::new(0),
    }));

    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot"));
    let dispatcher = HostDispatcher::new(runtime.clone());

    let th_a = runtime
        .engine()
        .create_thread(xylitol_core::CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_lock_a")),
            session_id: None,
            project_root: repo.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    let submit_a = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "s1".into(),
            request: HostRequest::SubmitInput {
                thread_id: th_a.thread_id.clone(),
                content: "run a".into(),
                attachments: vec![],
                source: "test".into(),
                idempotency_key: None,
            },
        })
        .await;
    assert!(matches!(submit_a, HostFrame::Response { ok: true, .. }));
    started.notified().await;

    // ~keep 轮次仍在后台运行时，同仓写许可必须持续被持有，阻止其他线程并发写同一目录。
    assert!(
        runtime
            .write_coordinator()
            .try_acquire_write_permit(&repo)
            .is_none(),
        "write permit must remain held until background turn finishes"
    );

    // ~keep 同一运行中线程的 steer 提交必须跳过目录加锁，避免自死锁。
    let steer_a = tokio::time::timeout(
        Duration::from_secs(2),
        dispatcher.handle_rpc(HostRequestEnvelope {
            request_id: "s2".into(),
            request: HostRequest::SubmitInput {
                thread_id: th_a.thread_id.clone(),
                content: "steer while running".into(),
                attachments: vec![],
                source: "test".into(),
                idempotency_key: None,
            },
        }),
    )
    .await
    .expect("steer must not deadlock on write permit");
    assert!(matches!(steer_a, HostFrame::Response { ok: true, .. }));

    release.notify_waiters();
    runtime.engine().wait_turn_idle(&th_a.thread_id).await;

    assert!(
        runtime
            .write_coordinator()
            .try_acquire_write_permit(&repo)
            .is_some(),
        "write permit must be released once turn finishes"
    );

    runtime.shutdown().await.expect("shutdown");
}

#[cfg(unix)]
#[tokio::test]
async fn uds_subscription_filters_ephemeral_deltas_by_thread_id() {
    let dir = TempDir::new().unwrap();
    let cfg = HostConfig::new(dir.path().join("data"));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot"));
    let sock = dir.path().join("host-filter.sock");
    let uds = UdsServer::bind(&sock, HostDispatcher::new(runtime.clone()))
        .await
        .expect("bind uds");

    let stream = UnixStream::connect(&sock).await.expect("connect");
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();

    let sub = serde_json::to_string(&HostRequestEnvelope {
        request_id: "sub_a".into(),
        request: HostRequest::SubscribeFacts {
            from_global_seq: 0,
            thread_id: Some(ThreadId::from("th_only_a")),
            include_ephemeral: true,
        },
    })
    .unwrap();
    w.write_all(format!("{sub}\n").as_bytes()).await.unwrap();
    let ack = lines.next_line().await.unwrap().unwrap();
    assert!(ack.contains("\"subscribed\":true"));

    runtime
        .engine()
        .event_bus()
        .publish_delta(EphemeralDelta::AssistantTextDelta {
            thread_id: ThreadId::from("th_other_b"),
            correlation_id: CorrelationId::from("c_b"),
            step_index: 0,
            delta: "secret from b".into(),
        });
    runtime
        .engine()
        .event_bus()
        .publish_delta(EphemeralDelta::AssistantTextDelta {
            thread_id: ThreadId::from("th_only_a"),
            correlation_id: CorrelationId::from("c_a"),
            step_index: 0,
            delta: "expected from a".into(),
        });

    let line = tokio::time::timeout(Duration::from_secs(2), lines.next_line())
        .await
        .expect("receive delta for a")
        .unwrap()
        .unwrap();
    let frame: HostFrame = serde_json::from_str(&line).unwrap();
    match frame {
        HostFrame::Delta { delta } => {
            assert_eq!(delta.thread_id(), &ThreadId::from("th_only_a"));
        }
        other => panic!("expected filtered Delta for th_only_a, got {other:?}"),
    }

    uds.shutdown();
    runtime.shutdown().await.expect("shutdown");
}
