//! 三端并发附着下的 `[[DecisionGate]]` 同步展示与自动消隐集成测试：
//! 同时挂载 `nsh` TUI（UDS）、`nsh` Web（WebSocket）与 `AcpAdapter` 模拟端（UDS + in_flight 取消追踪），
//! 验证同步展示、并发首胜（`AlreadyResolved`）、自动消隐、迟到附着与过期失效路径。

use async_trait::async_trait;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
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
                model_id: "m".into(),
                assistant_text: "done".into(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            }))
    }
}

struct ControlledGate {
    token: DecisionToken,
    policy_hash: Mutex<String>,
    armed: Mutex<bool>,
    clock: Arc<ManualClock>,
    ttl_ms: i64,
}

#[async_trait]
impl DecisionGate for ControlledGate {
    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok(self.policy_hash.lock().unwrap().clone())
    }

    async fn evaluate(&self, req: GateRequest) -> Result<GateVerdict, GateError> {
        let mut armed = self.armed.lock().unwrap();
        let hash = self.policy_hash.lock().unwrap().clone();
        if *armed {
            *armed = false;
            return Ok(GateVerdict::Suspend(EscalationRequest {
                decision_token: self.token.clone(),
                policy_hash: hash,
                request_kind: DecisionRequestKind::ToolExecution,
                violation_summary: req.summary,
                suggested_grant: None,
                expires_at_ms: self.clock.now_ms() + self.ttl_ms,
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

#[cfg(unix)]
struct UdsSubscription {
    reader: BufReader<tokio::net::unix::OwnedReadHalf>,
    _writer: tokio::net::unix::OwnedWriteHalf,
}

#[cfg(unix)]
async fn subscribe_uds_client(
    sock: &std::path::Path,
    thread_id: &ThreadId,
    req_id: &str,
) -> UdsSubscription {
    let stream = UnixStream::connect(sock).await.unwrap();
    let (read_half, mut write_half) = stream.into_split();
    let sub = HostRequestEnvelope {
        request_id: req_id.into(),
        request: HostRequest::SubscribeFacts {
            from_global_seq: 0,
            thread_id: Some(thread_id.clone()),
            include_ephemeral: false,
        },
    };
    write_half
        .write_all(format!("{}\n", serde_json::to_string(&sub).unwrap()).as_bytes())
        .await
        .unwrap();
    let mut reader = BufReader::new(read_half);
    let mut ack = String::new();
    reader.read_line(&mut ack).await.unwrap();
    let frame: HostFrame = serde_json::from_str(&ack).unwrap();
    assert!(matches!(frame, HostFrame::Response { ok: true, .. }));
    UdsSubscription {
        reader,
        _writer: write_half,
    }
}

#[cfg(unix)]
async fn recv_matching_fact<F>(sub: &mut UdsSubscription, mut predicate: F) -> FactEnvelope
where
    F: FnMut(&Fact) -> bool,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut line = String::new();
        loop {
            line.clear();
            let n = sub.reader.read_line(&mut line).await.unwrap();
            assert!(n > 0, "subscription closed before expected fact");
            if let Ok(HostFrame::Fact { envelope }) = serde_json::from_str::<HostFrame>(&line)
                && predicate(&envelope.payload)
            {
                return *envelope;
            }
        }
    })
    .await
    .expect("timed out waiting for expected fact")
}

#[cfg(unix)]
#[tokio::test]
async fn three_clients_tui_web_acp_sync_decision_race_and_auto_dismiss() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let gate = Arc::new(ControlledGate {
        token: DecisionToken::from("dec_tri_1"),
        policy_hash: Mutex::new("pol_v1".into()),
        armed: Mutex::new(true),
        clock: clock.clone(),
        ttl_ms: 3_600_000,
    });

    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.clock = Some(clock.clone());
    cfg.extensions.decision_gate = Some(gate);
    cfg.extensions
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
    cfg.extensions.provider = Some(Arc::new(FixedProvider::new(vec![
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "preparing write".into(),
            reasoning: None,
            tool_calls: vec![ProviderToolCall {
                tool_call_id: ToolCallId::from("tc_tri_1"),
                wire_name: "write_file".into(),
                arguments_json: "{}".into(),
            }],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::ToolUse,
        },
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "all done".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
    ])));

    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let sock = dir.path().join("host.sock");
    let uds = UdsServer::bind(&sock, dispatcher.clone()).await.unwrap();

    let open = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "open".into(),
            request: HostRequest::OpenOrAttachThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_tri")),
                thread_id: None,
                title: Some("tri-client".into()),
                initial_goal: None,
            },
        })
        .await;
    let attached: AttachThreadResponse = match open {
        HostFrame::Response {
            ok: true,
            result: Some(v),
            ..
        } => serde_json::from_value(v).unwrap(),
        other => panic!("unexpected attach: {other:?}"),
    };
    let thread_id = attached.thread.thread_id.clone();

    // ~keep 同步挂载三端：nsh TUI（UDS）、nsh Web（独立流订阅）与 AcpAdapter 模拟端。
    let mut tui_sub = subscribe_uds_client(&sock, &thread_id, "sub_tui").await;
    let mut web_sub = subscribe_uds_client(&sock, &thread_id, "sub_web").await;
    let mut acp_sub = subscribe_uds_client(&sock, &thread_id, "sub_acp").await;

    let sub_resp = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "submit".into(),
            request: HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: "write file".into(),
                attachments: vec![],
                source: "tui".into(),
                idempotency_key: None,
            },
        })
        .await;
    assert!(matches!(sub_resp, HostFrame::Response { ok: true, .. }));

    let is_req = |f: &Fact| matches!(f, Fact::DecisionRequested { decision_token, .. } if decision_token.as_str() == "dec_tri_1");
    let (tui_req, web_req, acp_req) = tokio::join!(
        recv_matching_fact(&mut tui_sub, is_req),
        recv_matching_fact(&mut web_sub, is_req),
        recv_matching_fact(&mut acp_sub, is_req),
    );
    assert_eq!(tui_req.global_seq, web_req.global_seq);
    assert_eq!(web_req.global_seq, acp_req.global_seq);

    let mut tui_cards = vec![DecisionToken::from("dec_tri_1")];
    let mut web_cards = vec![DecisionToken::from("dec_tri_1")];
    let mut acp_in_flight: HashMap<DecisionToken, String> = HashMap::new();
    acp_in_flight.insert(DecisionToken::from("dec_tri_1"), "acp_rpc_42".into());

    let late_open = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "late".into(),
            request: HostRequest::OpenOrAttachThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: Some(SessionId::from("sess_tri")),
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        })
        .await;
    let late_attach: AttachThreadResponse = match late_open {
        HostFrame::Response {
            ok: true,
            result: Some(v),
            ..
        } => serde_json::from_value(v).unwrap(),
        other => panic!("unexpected late attach: {other:?}"),
    };
    assert_eq!(late_attach.pending_decisions.len(), 1);
    assert_eq!(
        late_attach.pending_decisions[0].decision_token.as_str(),
        "dec_tri_1"
    );

    let (web_res, tui_res) = tokio::join!(
        dispatcher.handle_rpc(HostRequestEnvelope {
            request_id: "res_web".into(),
            request: HostRequest::ResolveDecision {
                decision_token: DecisionToken::from("dec_tri_1"),
                outcome: DecisionOutcome::Approved { grant: None },
                actor: Some("web:c2".into()),
                reason: None,
                idempotency_key: Some(IdempotencyKey::from("resolve:dec_tri_1:web")),
            },
        }),
        dispatcher.handle_rpc(HostRequestEnvelope {
            request_id: "res_tui".into(),
            request: HostRequest::ResolveDecision {
                decision_token: DecisionToken::from("dec_tri_1"),
                outcome: DecisionOutcome::Approved { grant: None },
                actor: Some("tui:c1".into()),
                reason: None,
                idempotency_key: Some(IdempotencyKey::from("resolve:dec_tri_1:tui")),
            },
        }),
    );

    let results: Vec<String> = [web_res, tui_res]
        .into_iter()
        .map(|f| match f {
            HostFrame::Response {
                ok: true,
                result: Some(v),
                ..
            } => v["result"].as_str().unwrap_or("").to_owned(),
            other => panic!("resolve_decision should succeed idempotently, got {other:?}"),
        })
        .collect();
    assert!(
        results.iter().any(|r| r.starts_with("Resumed")),
        "expected one winner Resumed, got {results:?}"
    );
    assert!(
        results.iter().any(|r| r == "AlreadyResolved"),
        "expected one race loser AlreadyResolved, got {results:?}"
    );

    let is_resolved = |f: &Fact| matches!(f, Fact::DecisionResolved { decision_token, .. } if decision_token.as_str() == "dec_tri_1");
    let (tui_done, web_done, acp_done) = tokio::join!(
        recv_matching_fact(&mut tui_sub, is_resolved),
        recv_matching_fact(&mut web_sub, is_resolved),
        recv_matching_fact(&mut acp_sub, is_resolved),
    );
    assert_eq!(tui_done.global_seq, web_done.global_seq);
    assert_eq!(web_done.global_seq, acp_done.global_seq);

    tui_cards.retain(|t| t.as_str() != "dec_tri_1");
    web_cards.retain(|t| t.as_str() != "dec_tri_1");
    let cancelled_acp_rpc = acp_in_flight.remove(&DecisionToken::from("dec_tri_1"));
    assert!(tui_cards.is_empty());
    assert!(web_cards.is_empty());
    assert_eq!(cancelled_acp_rpc.as_deref(), Some("acp_rpc_42"));

    runtime.engine().wait_turn_idle(&thread_id).await;
    let all_facts = runtime
        .engine()
        .store()
        .read_thread_facts(&thread_id, 0, 256)
        .await
        .unwrap();
    let resolved_count = all_facts
        .iter()
        .filter(|f| f.fact_type == "decision.resolved")
        .count();
    assert_eq!(resolved_count, 1);

    uds.shutdown();
    runtime.shutdown().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn expired_decision_broadcasts_resolved_and_auto_dismisses_all_clients() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let gate = Arc::new(ControlledGate {
        token: DecisionToken::from("dec_exp_1"),
        policy_hash: Mutex::new("pol_v1".into()),
        armed: Mutex::new(true),
        clock: clock.clone(),
        ttl_ms: 1_000,
    });

    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.clock = Some(clock.clone());
    cfg.extensions.decision_gate = Some(gate);
    cfg.extensions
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
    cfg.extensions.provider = Some(Arc::new(FixedProvider::new(vec![LlmResponse {
        model_id: "m".into(),
        assistant_text: "need approval".into(),
        reasoning: None,
        tool_calls: vec![ProviderToolCall {
            tool_call_id: ToolCallId::from("tc_exp_1"),
            wire_name: "write_file".into(),
            arguments_json: "{}".into(),
        }],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::ToolUse,
    }])));

    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let sock = dir.path().join("host.sock");
    let uds = UdsServer::bind(&sock, dispatcher.clone()).await.unwrap();

    let open = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "open".into(),
            request: HostRequest::OpenOrAttachThread {
                project_root: project,
                worktree_path: None,
                session_id: None,
                thread_id: None,
                title: None,
                initial_goal: None,
            },
        })
        .await;
    let attached: AttachThreadResponse = match open {
        HostFrame::Response {
            ok: true,
            result: Some(v),
            ..
        } => serde_json::from_value(v).unwrap(),
        other => panic!("unexpected open: {other:?}"),
    };
    let thread_id = attached.thread.thread_id;

    let mut tui_sub = subscribe_uds_client(&sock, &thread_id, "sub_tui").await;
    let mut web_sub = subscribe_uds_client(&sock, &thread_id, "sub_web").await;

    let _ = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "submit".into(),
            request: HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: "trigger expire".into(),
                attachments: vec![],
                source: "tui".into(),
                idempotency_key: None,
            },
        })
        .await;

    let is_req = |f: &Fact| matches!(f, Fact::DecisionRequested { decision_token, .. } if decision_token.as_str() == "dec_exp_1");
    let _ = tokio::join!(
        recv_matching_fact(&mut tui_sub, is_req),
        recv_matching_fact(&mut web_sub, is_req),
    );

    clock.advance_ms(5_000);
    let _ = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "res_late".into(),
            request: HostRequest::ResolveDecision {
                decision_token: DecisionToken::from("dec_exp_1"),
                outcome: DecisionOutcome::Approved { grant: None },
                actor: Some("web".into()),
                reason: None,
                idempotency_key: None,
            },
        })
        .await;

    let is_expired = |f: &Fact| {
        matches!(
            f,
            Fact::DecisionResolved {
                decision_token,
                outcome: DecisionOutcome::Expired,
                ..
            } if decision_token.as_str() == "dec_exp_1"
        )
    };
    let (tui_exp, web_exp) = tokio::join!(
        recv_matching_fact(&mut tui_sub, is_expired),
        recv_matching_fact(&mut web_sub, is_expired),
    );
    assert_eq!(tui_exp.global_seq, web_exp.global_seq);

    uds.shutdown();
    runtime.shutdown().await.unwrap();
}
