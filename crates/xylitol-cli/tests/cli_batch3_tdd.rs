//! Batch 3 CLI 端到端集成测试：`xylitol mcp capabilities` 渲染、`McpHubHostBridge` 与 `HostDispatcher` 联动、
//! 以及 Herdr Tier 1 被动终端状态信号。

use async_trait::async_trait;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_cli::mcp_cmd::{CapabilitiesFormat, McpHubHostBridge, format_capabilities};
use xylitol_cli::term_status::{
    HerdrTermState, format_osc_sequence, state_from_fact, state_from_thread, write_term_status,
};
use xylitol_host::*;
use xylitol_mcp::*;
use xylitol_sdk::*;

struct StaticConn;

#[async_trait]
impl McpConnection for StaticConn {
    async fn call_tool(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, McpError> {
        Ok(json!({ "name": name, "arguments": arguments }))
    }

    async fn list_tools(&self) -> Result<Vec<McpToolInfo>, McpError> {
        Ok(vec![])
    }

    async fn read_resource(&self, _uri: &str) -> Result<serde_json::Value, McpError> {
        Ok(json!({}))
    }

    async fn get_prompt(
        &self,
        _name: &str,
        _arguments: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, McpError> {
        Ok(json!({}))
    }
}

struct CaptureProvider {
    seen_labels: std::sync::Mutex<Vec<String>>,
}

#[async_trait]
impl ModelProvider for CaptureProvider {
    fn provider_id(&self) -> &str {
        "capture"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        let mut guard = self.seen_labels.lock().unwrap();
        for msg in &req.messages {
            if let ProviderMessage::ReadOnlyHistoricalFact { label, .. } = msg {
                guard.push(label.clone());
            }
        }
        Ok(LlmResponse {
            model_id: "m".into(),
            assistant_text: "ok".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        })
    }
}

#[test]
fn herdr_passive_term_status_maps_all_four_states_and_respects_gates() {
    assert_eq!(
        state_from_thread(ThreadStatus::Running, false),
        HerdrTermState::Working
    );
    assert_eq!(
        state_from_thread(ThreadStatus::WaitingDecision, false),
        HerdrTermState::Blocked
    );
    assert_eq!(
        state_from_thread(ThreadStatus::Running, true),
        HerdrTermState::Blocked
    );
    assert_eq!(
        state_from_thread(ThreadStatus::Idle, false),
        HerdrTermState::Idle
    );
    assert_eq!(
        state_from_fact(&Fact::TurnCompleted {
            final_checkpoint_id: None,
            total_steps: 1
        }),
        Some(HerdrTermState::Done)
    );

    assert!(format_osc_sequence(HerdrTermState::Working).contains("\x1b]9;4;3;0\x07"));
    assert!(format_osc_sequence(HerdrTermState::Blocked).contains("\x1b]9;4;4;100\x07"));
    assert!(format_osc_sequence(HerdrTermState::Done).contains("[done]"));
    assert!(format_osc_sequence(HerdrTermState::Idle).contains("[idle]"));

    let mut buf = Vec::new();
    assert!(!write_term_status(&mut buf, HerdrTermState::Working, false, false).unwrap());
    assert!(buf.is_empty());

    assert!(!write_term_status(&mut buf, HerdrTermState::Working, true, true).unwrap());
    assert!(buf.is_empty());

    assert!(write_term_status(&mut buf, HerdrTermState::Blocked, true, false).unwrap());
    assert!(String::from_utf8(buf).unwrap().contains("[blocked]"));
}

#[test]
fn mcp_capabilities_cli_renders_markdown_and_json_from_ssot_table() {
    let md = format_capabilities(CapabilitiesFormat::Markdown, None);
    assert!(md.contains("transport.streamable_http"));
    assert!(md.contains("client.roots"));
    assert!(md.contains("intentional_omit"));

    let raw_json = format_capabilities(CapabilitiesFormat::Json, None);
    let parsed: serde_json::Value = serde_json::from_str(&raw_json).unwrap();
    let arr = parsed["capabilities"].as_array().unwrap();
    assert_eq!(arr.len(), MCP_CLIENT_CAPABILITIES.len());
}

#[tokio::test]
async fn mcp_hub_host_bridge_feeds_get_mcp_status_and_projects_context_delta() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let mut servers = BTreeMap::new();
    servers.insert(
        "docs".into(),
        McpServerConfig {
            transport: McpTransportConfig::StreamableHttp {
                url: "http://127.0.0.1:1/unused".into(),
                bearer_token: None,
                headers: BTreeMap::new(),
            },
            disabled: false,
            timeout_ms: 500,
        },
    );
    let hub = McpHub::new(McpConfig { servers }, ClientCapBuildOptions::default());
    hub.apply_generation_guarded_ready(
        "docs",
        1,
        Arc::new(StaticConn),
        McpDiscoverySnapshot {
            instructions: Some("Use docs MCP for SDK references.".into()),
            server_caps: McpServerCaps {
                has_tools: true,
                ..Default::default()
            },
            tools: vec![McpToolInfo {
                name: "find_doc".into(),
                description: "find documentation".into(),
                input_schema: json!({"type": "object"}),
            }],
            ..Default::default()
        },
    );

    let capture = Arc::new(CaptureProvider {
        seen_labels: std::sync::Mutex::new(vec![]),
    });

    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.provider = Some(capture.clone());
    cfg.extensions.mcp_bridge = Some(Arc::new(McpHubHostBridge::new(Arc::clone(&hub))));
    cfg.extensions.tools = build_gateway_tools(Arc::clone(&hub), false, false);

    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let mcp_frame = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "r_mcp".into(),
            request: HostRequest::GetMcpStatus,
        })
        .await;
    match mcp_frame {
        HostFrame::Response {
            ok: true,
            result: Some(v),
            ..
        } => {
            let list: Vec<McpServerStatus> = serde_json::from_value(v).unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].server_id, "docs");
            assert_eq!(list[0].tool_count, 1);
        }
        other => panic!("unexpected mcp status: {other:?}"),
    }

    let open = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "r_open".into(),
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
    let attach: AttachThreadResponse = match open {
        HostFrame::Response {
            ok: true,
            result: Some(v),
            ..
        } => serde_json::from_value(v).unwrap(),
        other => panic!("unexpected open: {other:?}"),
    };

    let sub = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "r_sub".into(),
            request: HostRequest::SubmitInput {
                thread_id: attach.thread.thread_id.clone(),
                content: "check docs".into(),
                attachments: vec![],
                source: "cli".into(),
                idempotency_key: None,
            },
        })
        .await;
    assert!(matches!(sub, HostFrame::Response { ok: true, .. }));
    runtime
        .engine()
        .wait_turn_idle(&attach.thread.thread_id)
        .await;

    let labels = capture.seen_labels.lock().unwrap().clone();
    assert!(
        labels.contains(&"context.delta:mcp".to_owned()),
        "EpochProjector 应将 MCP ExtensionFact 投影为 context.delta:mcp，实际: {labels:?}"
    );

    runtime.shutdown().await.unwrap();
}
