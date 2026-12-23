//! `xylitol-mcp` Tier 1 TDD 集成测试：覆盖 `MCP_CLIENT_CAPABILITIES` 中每一项声明的真实行为与三层机械防漂移锁。

use async_trait::async_trait;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_mcp::*;
use xylitol_providers::PROVIDER_EXTENSIONS_NAMESPACE;
use xylitol_sdk::*;

struct DummyCas;

#[async_trait]
impl CasStore for DummyCas {
    async fn put_bytes(&self, bytes: &[u8], content_type: &str) -> Result<CasRef, StorageError> {
        Ok(CasRef {
            blake3: blake3::hash(bytes).to_hex().to_string(),
            byte_len: bytes.len() as u64,
            preview: utf8_preview(bytes, 64).0,
            content_type: content_type.into(),
            truncated: bytes.len() > 64,
        })
    }

    async fn put_stream(
        &self,
        _stream: ByteChunkStream,
        _content_type: &str,
    ) -> Result<CasRef, StorageError> {
        unreachable!()
    }

    async fn adopt_local_temp_file(
        &self,
        _temp_path: &std::path::Path,
        _expected_blake3: &str,
        _already_zstd: bool,
        _content_type: &str,
    ) -> Result<CasRef, StorageError> {
        unreachable!()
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

struct DummyExec;

#[async_trait]
impl ExecDriver for DummyExec {
    async fn resolve_project_root(
        &self,
        _thread_id: &ThreadId,
        project_root: &std::path::Path,
    ) -> Result<std::path::PathBuf, ExecDriverError> {
        Ok(project_root.to_path_buf())
    }

    async fn commit_workspace(
        &self,
        _req: WorkspaceCommitRequest,
    ) -> Result<WorkspaceCommitOutcome, ExecDriverError> {
        Ok(WorkspaceCommitOutcome::NoOp)
    }

    async fn execute(
        &self,
        _req: ExecRequest,
        _delta_tx: mpsc::Sender<EphemeralExecDelta>,
        _cancel: CancellationToken,
    ) -> Result<ExecOutcome, ExecDriverError> {
        unreachable!()
    }

    async fn inspect(
        &self,
        _idempotency_key: &IdempotencyKey,
    ) -> Result<ExecInspectState, ExecDriverError> {
        Ok(ExecInspectState::Unknown)
    }

    async fn apply_grant(&self, _grant: DecisionGrant) -> Result<(), ExecDriverError> {
        Ok(())
    }

    async fn open_spill_stream(
        &self,
        _spill: &OutputSpill,
    ) -> Result<ByteChunkStream, ExecDriverError> {
        unreachable!()
    }
}

fn make_tool_ctx() -> ToolExecContext {
    let (delta_tx, _rx) = mpsc::channel(8);
    ToolExecContext {
        thread_id: ThreadId::from("th_mcp"),
        correlation_id: CorrelationId::from("corr_mcp"),
        tool_call_id: ToolCallId::from("tc_mcp"),
        exec_idempotency_key: IdempotencyKey::from("tc_mcp:attempt:1"),
        effective_project_root: std::path::PathBuf::from("."),
        exec_driver: Arc::new(DummyExec),
        cas: Arc::new(DummyCas),
        delta_tx,
        cancel: CancellationToken::new(),
    }
}

struct FakeConn {
    tools: std::sync::Mutex<Vec<McpToolInfo>>,
}

#[async_trait]
impl McpConnection for FakeConn {
    async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value, McpError> {
        Ok(json!({ "called": name, "args": arguments }))
    }

    async fn list_tools(&self) -> Result<Vec<McpToolInfo>, McpError> {
        Ok(self.tools.lock().unwrap().clone())
    }

    async fn read_resource(&self, uri: &str) -> Result<Value, McpError> {
        Ok(json!({ "contents": [{ "uri": uri, "text": "resource-body" }] }))
    }

    async fn get_prompt(&self, name: &str, _arguments: Option<Value>) -> Result<Value, McpError> {
        Ok(json!({ "messages": [{ "role": "user", "content": name }] }))
    }
}

#[tokio::test]
async fn stdio_transport_handshake_tools_resources_prompts() {
    let script = r#"
import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    m = req.get("method")
    rid = req.get("id")
    if rid is None:
        continue
    if m == "initialize":
        res = {
            "protocolVersion": "2025-03-26",
            "instructions": "Use echo tool for diagnostics.",
            "capabilities": {"tools": {"listChanged": True}, "resources": {}, "prompts": {}},
            "serverInfo": {"name": "mock-stdio", "version": "1.0"}
        }
    elif m == "tools/list":
        res = {"tools": [{"name": "echo", "description": "echo back", "inputSchema": {"type": "object"}}]}
    elif m == "tools/call":
        res = {"content": [{"type": "text", "text": req["params"]["arguments"].get("msg", "")}]}
    elif m == "resources/list":
        res = {"resources": [{"uri": "ui://demo/card", "name": "demo"}]}
    elif m == "resources/read":
        res = {"contents": [{"uri": req["params"]["uri"], "text": "hello-resource"}]}
    elif m == "prompts/list":
        res = {"prompts": [{"name": "review", "description": "code review"}]}
    elif m == "prompts/get":
        res = {"messages": [{"role": "user", "content": {"type": "text", "text": "review prompt"}}]}
    else:
        res = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": res}) + "\n")
    sys.stdout.flush()
"#;

    let (conn, snap) = StdioMcpConnection::connect(
        "python3",
        &["-u".into(), "-c".into(), script.into()],
        &BTreeMap::new(),
        ClientCapBuildOptions::default(),
        Duration::from_secs(5),
    )
    .await
    .unwrap();

    assert_eq!(
        snap.instructions.as_deref(),
        Some("Use echo tool for diagnostics.")
    );
    assert!(snap.server_caps.has_tools);
    assert!(snap.server_caps.has_resources);
    assert!(snap.server_caps.has_prompts);
    assert_eq!(snap.tools.len(), 1);
    assert_eq!(snap.tools[0].name, "echo");

    let call_res = conn
        .call_tool("echo", json!({ "msg": "pong" }))
        .await
        .unwrap();
    assert_eq!(call_res["content"][0]["text"], "pong");

    let res_body = conn.read_resource("ui://demo/card").await.unwrap();
    assert_eq!(res_body["contents"][0]["text"], "hello-resource");

    let prompt_body = conn.get_prompt("review", None).await.unwrap();
    assert_eq!(
        prompt_body["messages"][0]["content"]["text"],
        "review prompt"
    );
}

#[derive(Clone)]
struct MockHttpState {
    require_auth: bool,
    sse_mode: bool,
    seen_session: Arc<AtomicUsize>,
}

async fn mock_mcp_http_handler(
    State(state): State<MockHttpState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if state.require_auth {
        let mut resp_headers = HeaderMap::new();
        resp_headers.insert(
            header::WWW_AUTHENTICATE,
            "Bearer resource_metadata=\"https://mcp.example/.well-known/oauth-protected-resource\""
                .parse()
                .unwrap(),
        );
        return (
            StatusCode::UNAUTHORIZED,
            resp_headers,
            "unauthorized".to_owned(),
        );
    }

    if headers.get("mcp-session-id").and_then(|v| v.to_str().ok()) == Some("sid_42") {
        state.seen_session.fetch_add(1, Ordering::Relaxed);
    }

    let method = body.get("method").and_then(Value::as_str).unwrap_or("");
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2025-03-26",
            "capabilities": { "tools": { "listChanged": true } },
            "instructions": "http server ready"
        }),
        "tools/list" => json!({
            "tools": [{ "name": "ping", "description": "ping over http", "inputSchema": {"type": "object"} }]
        }),
        "tools/call" => json!({ "ok": true }),
        _ => json!({}),
    };
    let rpc_resp = json!({ "jsonrpc": "2.0", "id": id, "result": result });

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert("mcp-session-id", "sid_42".parse().unwrap());
    if state.sse_mode {
        resp_headers.insert(
            header::CONTENT_TYPE,
            "text/event-stream; charset=utf-8".parse().unwrap(),
        );
        (
            StatusCode::OK,
            resp_headers,
            format!("event: message\ndata: {rpc_resp}\n\n"),
        )
    } else {
        resp_headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        (StatusCode::OK, resp_headers, rpc_resp.to_string())
    }
}

async fn spawn_mock_http(require_auth: bool, sse_mode: bool) -> (String, Arc<AtomicUsize>) {
    let seen = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/mcp", post(mock_mcp_http_handler))
        .with_state(MockHttpState {
            require_auth,
            sse_mode,
            seen_session: Arc::clone(&seen),
        });
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/mcp"), seen)
}

#[tokio::test]
async fn streamable_http_handshake_sse_session_and_401_needs_auth() {
    let (sse_url, seen_sid) = spawn_mock_http(false, true).await;
    let (conn, snap) = StreamableHttpMcpConnection::connect(
        "remote_sse",
        sse_url,
        None,
        BTreeMap::new(),
        ClientCapBuildOptions::default(),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(snap.tools.len(), 1);
    assert_eq!(snap.tools[0].name, "ping");
    assert!(seen_sid.load(Ordering::Relaxed) >= 1);
    let out = conn.call_tool("ping", json!({})).await.unwrap();
    assert_eq!(out["ok"], true);

    let (auth_url, _) = spawn_mock_http(true, false).await;
    let mut servers = BTreeMap::new();
    servers.insert(
        "secured".into(),
        McpServerConfig {
            transport: McpTransportConfig::StreamableHttp {
                url: auth_url,
                bearer_token: None,
                headers: BTreeMap::new(),
            },
            disabled: false,
            timeout_ms: 5_000,
        },
    );
    let hub = McpHub::new(McpConfig { servers }, ClientCapBuildOptions::default());
    hub.start_warmup();
    hub.wait_settled(Duration::from_secs(5)).await;

    let statuses = hub.statuses();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].phase, McpPhase::NeedsAuth);
}

#[test]
fn oauth21_pkce_state_iss_and_rfc9728_discovery() {
    let session = OAuthSessionState::new(
        "http://127.0.0.1:43123/callback",
        Some("https://auth.example.com".into()),
    );
    assert_eq!(session.pkce.method, "S256");
    assert!(session.pkce.verifier.len() >= 43);

    let auth_url = build_authorization_url(
        "https://auth.example.com/authorize",
        "xylitol-cli",
        Some("mcp:read mcp:write"),
        &session,
    )
    .unwrap();
    assert!(auth_url.contains("code_challenge_method=S256"));
    assert!(auth_url.contains(&session.state));

    let valid_query = format!(
        "code=auth_code_99&state={}&iss=https%3A%2F%2Fauth.example.com",
        session.state
    );
    assert_eq!(
        validate_callback_query(&valid_query, &session).unwrap(),
        "auth_code_99"
    );

    let bad_state = "code=auth_code_99&state=wrong&iss=https%3A%2F%2Fauth.example.com";
    assert!(validate_callback_query(bad_state, &session).is_err());

    let bad_iss = format!(
        "code=auth_code_99&state={}&iss=https%3A%2F%2Fevil.com",
        session.state
    );
    assert!(validate_callback_query(&bad_iss, &session).is_err());

    let meta = parse_www_authenticate_resource_metadata(
        "Bearer realm=\"mcp\", resource_metadata=\"https://mcp.example/.well-known/oauth-protected-resource\"",
    );
    assert_eq!(
        meta.as_deref(),
        Some("https://mcp.example/.well-known/oauth-protected-resource")
    );
}

#[tokio::test]
async fn hub_non_blocking_warmup_and_generation_guard() {
    let empty_hub = McpHub::new(McpConfig::default(), ClientCapBuildOptions::default());
    assert!(empty_hub.is_empty());
    assert_eq!(empty_hub.revision(), 0);
    assert!(empty_hub.statuses().is_empty());
    empty_hub.start_warmup();
    assert_eq!(empty_hub.revision(), 0);

    let mut servers = BTreeMap::new();
    servers.insert(
        "docs".into(),
        McpServerConfig {
            transport: McpTransportConfig::StreamableHttp {
                url: "http://127.0.0.1:1/unreachable".into(),
                bearer_token: None,
                headers: BTreeMap::new(),
            },
            disabled: false,
            timeout_ms: 500,
        },
    );
    let hub = McpHub::new(McpConfig { servers }, ClientCapBuildOptions::default());
    let next_gen = hub.bump_generation("docs").unwrap();
    assert_eq!(next_gen, 2);

    let fake_conn: Arc<dyn McpConnection> = Arc::new(FakeConn {
        tools: std::sync::Mutex::new(vec![]),
    });
    let stale_applied = hub.apply_generation_guarded_ready(
        "docs",
        1,
        Arc::clone(&fake_conn),
        McpDiscoverySnapshot::default(),
    );
    assert!(!stale_applied, "过期 generation=1 的回调必须被静默丢弃");
    assert_eq!(hub.statuses()[0].phase, McpPhase::Connecting);

    let fresh_applied = hub.apply_generation_guarded_ready(
        "docs",
        2,
        fake_conn,
        McpDiscoverySnapshot {
            server_caps: McpServerCaps {
                has_tools: true,
                ..Default::default()
            },
            tools: vec![McpToolInfo {
                name: "search".into(),
                description: "search docs".into(),
                input_schema: json!({"type": "object"}),
            }],
            ..Default::default()
        },
    );
    assert!(fresh_applied);
    assert_eq!(hub.statuses()[0].phase, McpPhase::Ready);
}

#[tokio::test]
async fn gateway_meta_tools_and_native_defer_loading_upgrade() {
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
    servers.insert(
        "pending_srv".into(),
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
    let fake_conn: Arc<dyn McpConnection> = Arc::new(FakeConn {
        tools: std::sync::Mutex::new(vec![McpToolInfo {
            name: "lookup".into(),
            description: "lookup docs".into(),
            input_schema: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
        }]),
    });
    assert!(hub.apply_generation_guarded_ready(
        "docs",
        1,
        fake_conn,
        McpDiscoverySnapshot {
            server_caps: McpServerCaps {
                has_tools: true,
                has_resources: true,
                has_prompts: true,
                ..Default::default()
            },
            tools: vec![McpToolInfo {
                name: "lookup".into(),
                description: "lookup docs".into(),
                input_schema: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
            }],
            ..Default::default()
        },
    ));

    let gw = build_gateway_tools(Arc::clone(&hub), true, true);
    let names: Vec<&str> = gw
        .iter()
        .map(|t| t.descriptor().wire_name.as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "mcp_call_tool",
            "mcp_describe_tool",
            "mcp_get_prompt",
            "mcp_read_resource",
            "mcp_search_tools"
        ]
    );

    let search_tool = McpSearchTools::new(Arc::clone(&hub));
    let ToolExecOutput::Completed {
        output, is_error, ..
    } = search_tool
        .execute(make_tool_ctx(), json!({ "query": "lookup" }))
        .await
        .unwrap()
    else {
        panic!("expected completed");
    };
    assert!(!is_error);
    assert!(output.text_or_preview().contains("lookup"));

    let call_tool = McpCallTool::new(Arc::clone(&hub));
    let ToolExecOutput::Completed {
        output: unready_out,
        is_error: unready_err,
        ..
    } = call_tool
        .execute(
            make_tool_ctx(),
            json!({ "server": "pending_srv", "tool": "x", "arguments": {} }),
        )
        .await
        .unwrap()
    else {
        panic!("expected completed error payload");
    };
    assert!(unready_err);
    assert!(unready_out.text_or_preview().contains("TOOL_NOT_READY"));

    let mut cfg = HarnessConfigSnapshot {
        schema_version: 1,
        profile_name: "frontier".into(),
        model_id: "claude".into(),
        context_mode: ContextEvolutionMode::Frontier,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: BTreeMap::new(),
    };
    assert_eq!(
        resolve_tool_exposure_mode(&cfg),
        McpToolExposureMode::GatewayMetaTools
    );
    cfg.extensions.insert(
        PROVIDER_EXTENSIONS_NAMESPACE.into(),
        json!({ "native_defer_loading": true }),
    );
    assert_eq!(
        resolve_tool_exposure_mode(&cfg),
        McpToolExposureMode::NativeDeferLoading
    );
    let deferred = build_deferred_tool_descriptors(&hub);
    assert_eq!(deferred.len(), 1);
    assert_eq!(deferred[0].wire_name, "mcp__docs__lookup");
}

#[tokio::test]
async fn hub_tools_list_changed_refreshes_catalog_and_delta() {
    let mut servers = BTreeMap::new();
    servers.insert(
        "dyn".into(),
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
    let conn = Arc::new(FakeConn {
        tools: std::sync::Mutex::new(vec![McpToolInfo {
            name: "v1".into(),
            description: "old".into(),
            input_schema: json!({"type": "object"}),
        }]),
    });
    hub.apply_generation_guarded_ready(
        "dyn",
        1,
        conn.clone(),
        McpDiscoverySnapshot {
            server_caps: McpServerCaps {
                has_tools: true,
                tools_list_changed: true,
                ..Default::default()
            },
            tools: vec![McpToolInfo {
                name: "v1".into(),
                description: "old".into(),
                input_schema: json!({"type": "object"}),
            }],
            ..Default::default()
        },
    );

    let d1 = hub.next_context_delta(0, None, "hi").unwrap();
    assert!(
        hub.next_context_delta(d1.revision, Some(&d1.content_hash), "hi")
            .is_none()
    );

    *conn.tools.lock().unwrap() = vec![
        McpToolInfo {
            name: "v1".into(),
            description: "old".into(),
            input_schema: json!({"type": "object"}),
        },
        McpToolInfo {
            name: "v2".into(),
            description: "new".into(),
            input_schema: json!({"type": "object"}),
        },
    ];
    let refreshed = hub.handle_tools_list_changed("dyn").await.unwrap();
    assert_eq!(refreshed, 2);

    let d2 = hub
        .next_context_delta(d1.revision, Some(&d1.content_hash), "next")
        .unwrap();
    assert!(d2.revision > d1.revision);
    assert_ne!(d2.content_hash, d1.content_hash);
    assert_eq!(d2.servers[0].tool_index.len(), 2);
}

#[test]
fn context_delta_idempotent_truncation_and_unready_mention() {
    let mut servers = BTreeMap::new();
    for id in ["alpha", "beta", "gamma", "slow_srv"] {
        servers.insert(
            id.into(),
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
    }
    let hub = McpHub::new(McpConfig { servers }, ClientCapBuildOptions::default());
    let conn: Arc<dyn McpConnection> = Arc::new(FakeConn {
        tools: std::sync::Mutex::new(vec![]),
    });

    for id in ["alpha", "beta", "gamma"] {
        hub.apply_generation_guarded_ready(
            id,
            1,
            Arc::clone(&conn),
            McpDiscoverySnapshot {
                instructions: Some("中".repeat(2_000)),
                ..Default::default()
            },
        );
    }

    let delta = hub.next_context_delta(0, None, "hello").unwrap();
    let total_chars: usize = delta
        .servers
        .iter()
        .filter_map(|s| s.instructions_excerpt.as_ref())
        .map(|s| s.chars().count())
        .sum();
    assert!(total_chars <= MAX_TOTAL_INSTRUCTIONS_CHARS);
    for s in &delta.servers {
        if let Some(ex) = &s.instructions_excerpt {
            assert!(ex.chars().count() <= MAX_SERVER_INSTRUCTIONS_CHARS);
        }
    }

    let fact = delta.to_extension_fact();
    match fact {
        Fact::ExtensionFact {
            namespace,
            ext_type,
            critical,
            ..
        } => {
            assert_eq!(namespace, "context.delta");
            assert_eq!(ext_type, "mcp");
            assert!(!critical);
        }
        other => panic!("expected ExtensionFact, got {other:?}"),
    }

    assert!(
        hub.next_context_delta(delta.revision, Some(&delta.content_hash), "ordinary prompt")
            .is_none()
    );
    let mentioned = hub
        .next_context_delta(
            delta.revision,
            Some(&delta.content_hash),
            "please query @mcp:slow_srv/status",
        )
        .unwrap();
    assert_eq!(mentioned.mentioned_unready, vec!["slow_srv".to_owned()]);
}

#[test]
fn capability_matrix_wire_derivation_for_tui_and_web() {
    let tui_caps = build_wire_client_capabilities(ClientCapBuildOptions {
        enable_mcp_apps_iframe: false,
        enable_elicitation: false,
    });
    assert!(tui_caps.get("experimental").is_none());
    assert!(tui_caps.get("elicitation").is_none());

    let web_caps = build_wire_client_capabilities(ClientCapBuildOptions {
        enable_mcp_apps_iframe: true,
        enable_elicitation: true,
    });
    assert!(web_caps["experimental"]["io.modelcontextprotocol/ui"].is_object());
    assert!(web_caps["elicitation"].is_object());
}

#[test]
fn capability_matrix_enforces_intentional_omits() {
    let wire = build_wire_client_capabilities(ClientCapBuildOptions {
        enable_mcp_apps_iframe: true,
        enable_elicitation: true,
    });
    assert!(wire.get("roots").is_none());
    assert!(wire.get("sampling").is_none());

    let omitted: HashSet<&str> = MCP_CLIENT_CAPABILITIES
        .iter()
        .filter(|c| c.status == CapabilityStatus::IntentionalOmit)
        .map(|c| c.id)
        .collect();
    assert!(omitted.contains("transport.legacy_sse"));
    assert!(omitted.contains("client.roots"));
    assert!(omitted.contains("client.sampling"));
}

#[test]
fn capability_matrix_test_symbols_all_registered() {
    // ~keep 机械锁三：强制核验 MCP_CLIENT_CAPABILITIES 中声明的每一项 test_symbol 都在本套测试中真实落地。
    let verified_tests: HashSet<&str> = [
        "stdio_transport_handshake_tools_resources_prompts",
        "streamable_http_handshake_sse_session_and_401_needs_auth",
        "oauth21_pkce_state_iss_and_rfc9728_discovery",
        "hub_non_blocking_warmup_and_generation_guard",
        "gateway_meta_tools_and_native_defer_loading_upgrade",
        "hub_tools_list_changed_refreshes_catalog_and_delta",
        "context_delta_idempotent_truncation_and_unready_mention",
        "capability_matrix_wire_derivation_for_tui_and_web",
        "capability_matrix_enforces_intentional_omits",
    ]
    .into_iter()
    .collect();

    for cap in MCP_CLIENT_CAPABILITIES {
        assert!(
            verified_tests.contains(cap.test_symbol),
            "capability `{}` references unverified test_symbol `{}`",
            cap.id,
            cap.test_symbol
        );
    }
}
