//! V1 端到端集成测试：真实 `DirectLocalExecutor` + 真实本地 mock Provider SSE + 真实 Stdio MCP 子进程。
//!
//! 覆盖四条主干：`bash` 工具全链路流式、Configured-only MCP 预热与 `mcp_call_tool`、
//! 重启后账本与 `[[EpochManifest]]` 可复读、以及进程组取消与 64 KiB CAS 溢写。

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use xylitol_cli::client::build_host_config;
use xylitol_cli::print::{OutputFormat, execute_print_with_dispatcher};
use xylitol_host::{HostDispatcher, HostRuntime};
use xylitol_sdk::*;

fn sse_event(event: &str, data: &Value) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

fn openai_usage(input: u64, output: u64) -> Value {
    json!({
        "input_tokens": input,
        "input_tokens_details": { "cached_tokens": 0 },
        "output_tokens": output,
        "output_tokens_details": { "reasoning_tokens": 0 },
        "total_tokens": input + output,
    })
}

fn openai_envelope(output: Value) -> Value {
    json!({
        "id": "resp_mock_1",
        "object": "response",
        "created_at": 1_700_000_000,
        "status": "completed",
        "model": "mock-openai-model",
        "output": output,
        "usage": openai_usage(120, 24),
    })
}

fn openai_function_call_sse(command: &str) -> String {
    let arguments = serde_json::to_string(&json!({ "command": command })).unwrap();
    let text_delta = json!({
        "type": "response.output_text.delta",
        "sequence_number": 1,
        "item_id": "msg_mock_1",
        "output_index": 0,
        "content_index": 0,
        "delta": "running the tool",
    });
    let completed = json!({
        "type": "response.completed",
        "sequence_number": 2,
        "response": openai_envelope(json!([{
            "type": "function_call",
            "id": "fc_mock_1",
            "call_id": "call_bash_1",
            "name": "bash",
            "arguments": arguments,
            "status": "completed",
        }])),
    });
    let mut out = sse_event("response.output_text.delta", &text_delta);
    out.push_str(&sse_event("response.completed", &completed));
    out
}

fn openai_text_sse(text: &str) -> String {
    let text_delta = json!({
        "type": "response.output_text.delta",
        "sequence_number": 1,
        "item_id": "msg_mock_2",
        "output_index": 0,
        "content_index": 0,
        "delta": text,
    });
    let completed = json!({
        "type": "response.completed",
        "sequence_number": 2,
        "response": openai_envelope(json!([{
            "type": "message",
            "id": "msg_mock_2",
            "status": "completed",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": text, "annotations": [] }],
        }])),
    });
    let mut out = sse_event("response.output_text.delta", &text_delta);
    out.push_str(&sse_event("response.completed", &completed));
    out
}

#[derive(Clone)]
struct OpenAiMock {
    calls: Arc<AtomicUsize>,
    first_command: Arc<String>,
}

async fn openai_handler(
    State(state): State<OpenAiMock>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    let n = state.calls.fetch_add(1, Ordering::SeqCst);
    let sse = if n == 0 {
        openai_function_call_sse(state.first_command.as_str())
    } else {
        openai_text_sse("hello-v1-e2e is done")
    };
    (StatusCode::OK, [("content-type", "text/event-stream")], sse)
}

async fn spawn_openai_mock(first_command: &str) -> (String, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/v1/responses", post(openai_handler))
        .with_state(OpenAiMock {
            calls: Arc::clone(&calls),
            first_command: Arc::new(first_command.to_owned()),
        });
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/v1"), calls)
}

fn openai_yaml(base_url: &str, extra: &str) -> String {
    format!(
        r#"
schema_version: 1
default_provider: mock_openai
default_model: mock-openai-model

providers:
  mock_openai:
    dialect: openai_responses
    base_url: "{base_url}"
    api_key: "sk-mock-openai"

profiles:
  neutral:
    context_mode: neutral

models:
  mock-openai-model:
    provider: mock_openai
    profile: neutral
    context_window: 32768
{extra}
"#
    )
}

fn ndjson_lines(raw: &[u8]) -> Vec<Value> {
    String::from_utf8(raw.to_vec())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn fact_kinds(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .filter(|v| v["frame"] == "fact")
        .filter_map(|v| {
            v["envelope"]["payload"]["kind"]
                .as_str()
                .map(ToOwned::to_owned)
        })
        .collect()
}

fn delta_kinds(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .filter(|v| v["frame"] == "delta")
        .filter_map(|v| v["delta"]["kind"].as_str().map(ToOwned::to_owned))
        .collect()
}

fn fact_by_kind<'a>(lines: &'a [Value], kind: &str) -> Option<&'a Value> {
    lines
        .iter()
        .filter(|v| v["frame"] == "fact")
        .find(|v| v["envelope"]["payload"]["kind"] == kind)
        .map(|v| &v["envelope"]["payload"])
}

#[tokio::test]
async fn v1_e2e_openai_responses_bash_tool_and_stream_json() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let (base_url, calls) = spawn_openai_mock("printf 'hello-v1-e2e'").await;
    let cfg_path = dir.path().join("config.yaml");
    fs::write(&cfg_path, openai_yaml(&base_url, "")).unwrap();

    let cfg = build_host_config(&data_dir, Some(&cfg_path), None).unwrap();
    assert!(
        cfg.extensions.mcp_bridge.is_none(),
        "未配置 extensions.mcp 时不得挂载 MCP 桥"
    );
    assert!(
        cfg.extensions.tools.is_empty(),
        "未配置 MCP 时 Rust 侧不再预挂载任何业务工具"
    );

    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    assert!(
        runtime
            .js_tools()
            .descriptors()
            .iter()
            .any(|descriptor| descriptor.wire_name == "bash"
                && descriptor.plugin_id == "xylitol.builtin.bash"),
        "bash 必须在 HostRuntime::boot 后经 JsToolRegistry 挂载"
    );
    assert!(
        runtime
            .plugin_mount()
            .has_tool_entry("xylitol.builtin.bash", "1.0.0", "bash"),
        "JS bash 必须注册进插件挂载目录"
    );
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let mut out = Vec::new();
    let code = execute_print_with_dispatcher(
        &dispatcher,
        &project,
        "please run the bash tool",
        OutputFormat::StreamJson,
        true,
        Duration::ZERO,
        CancellationToken::new(),
        &mut out,
    )
    .await
    .unwrap();

    assert_eq!(code, 0, "端到端 turn 应正常收束");
    assert_eq!(calls.load(Ordering::SeqCst), 2, "一次工具调用 + 一次收束");

    let lines = ndjson_lines(&out);
    let kinds = fact_kinds(&lines);
    for expected in [
        "tool_call_planned",
        "tool_call_completed",
        "llm_call_committed",
        "turn_completed",
    ] {
        assert!(
            kinds.iter().any(|k| k == expected),
            "NDJSON 缺少事实 {expected}，实际: {kinds:?}"
        );
    }

    let chunk_kinds = delta_kinds(&lines);
    assert!(
        chunk_kinds.iter().any(|k| k == "tool_output_chunk"),
        "应流式发出 ToolOutputChunk，实际: {chunk_kinds:?}"
    );

    let streamed: String = lines
        .iter()
        .filter(|v| v["frame"] == "delta" && v["delta"]["kind"] == "tool_output_chunk")
        .filter_map(|v| v["delta"]["chunk"].as_str())
        .collect();
    assert!(
        streamed.contains("hello-v1-e2e"),
        "流式输出应包含真实子进程 stdout，实际: {streamed:?}"
    );

    let completed = fact_by_kind(&lines, "tool_call_completed").expect("tool_call_completed");
    assert_eq!(completed["wire_name"], "bash");
    assert_eq!(completed["is_error"], false);
    assert!(
        completed["output"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("hello-v1-e2e")),
        "工具结果应携带真实 stdout"
    );

    assert_eq!(lines.last().unwrap()["frame"], "summary");
    assert_eq!(lines.last().unwrap()["exit_code"], 0);

    runtime.shutdown().await.unwrap();
}

const MCP_STDIO_SCRIPT: &str = r#"
import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    method = req.get("method")
    if rid is None:
        continue
    if method == "initialize":
        res = {
            "protocolVersion": "2025-03-26",
            "instructions": "Local echo server for V1 end-to-end coverage.",
            "capabilities": {"tools": {"listChanged": True}},
            "serverInfo": {"name": "mock-v1-stdio", "version": "1.0"},
        }
    elif method == "tools/list":
        res = {"tools": [{
            "name": "echo",
            "description": "echo back the provided message",
            "inputSchema": {"type": "object", "properties": {"msg": {"type": "string"}}},
        }]}
    elif method == "tools/call":
        res = {"content": [{"type": "text", "text": "echo:" + str(req["params"]["arguments"].get("msg", ""))}]}
    else:
        res = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": res}) + "\n")
    sys.stdout.flush()
"#;

fn anthropic_tool_use_sse(tool_name: &str, tool_input: &Value) -> String {
    let start = json!({
        "type": "message_start",
        "message": {
            "id": "msg_anthropic_1",
            "type": "message",
            "role": "assistant",
            "content": [],
            "model": "mock-anthropic-model",
            "stop_reason": null,
            "stop_sequence": null,
            "usage": {
                "input_tokens": 90,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 0,
                "output_tokens": 1,
            },
        },
    });
    let block_start = json!({
        "type": "content_block_start",
        "index": 0,
        "content_block": { "type": "tool_use", "id": "toolu_v1_1", "name": tool_name, "input": {} },
    });
    let block_delta = json!({
        "type": "content_block_delta",
        "index": 0,
        "delta": { "type": "input_json_delta", "partial_json": serde_json::to_string(tool_input).unwrap() },
    });
    let block_stop = json!({ "type": "content_block_stop", "index": 0 });
    let message_delta = json!({
        "type": "message_delta",
        "delta": { "stop_reason": "tool_use", "stop_sequence": null },
        "usage": { "output_tokens": 24 },
    });
    let message_stop = json!({ "type": "message_stop" });
    let mut out = sse_event("message_start", &start);
    out.push_str(&sse_event("content_block_start", &block_start));
    out.push_str(&sse_event("content_block_delta", &block_delta));
    out.push_str(&sse_event("content_block_stop", &block_stop));
    out.push_str(&sse_event("message_delta", &message_delta));
    out.push_str(&sse_event("message_stop", &message_stop));
    out
}

fn anthropic_text_sse(text: &str) -> String {
    let start = json!({
        "type": "message_start",
        "message": {
            "id": "msg_anthropic_2",
            "type": "message",
            "role": "assistant",
            "content": [],
            "model": "mock-anthropic-model",
            "stop_reason": null,
            "stop_sequence": null,
            "usage": {
                "input_tokens": 120,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 0,
                "output_tokens": 1,
            },
        },
    });
    let block_start = json!({
        "type": "content_block_start",
        "index": 0,
        "content_block": { "type": "text", "text": "" },
    });
    let block_delta = json!({
        "type": "content_block_delta",
        "index": 0,
        "delta": { "type": "text_delta", "text": text },
    });
    let block_stop = json!({ "type": "content_block_stop", "index": 0 });
    let message_delta = json!({
        "type": "message_delta",
        "delta": { "stop_reason": "end_turn", "stop_sequence": null },
        "usage": { "output_tokens": 12 },
    });
    let message_stop = json!({ "type": "message_stop" });
    let mut out = sse_event("message_start", &start);
    out.push_str(&sse_event("content_block_start", &block_start));
    out.push_str(&sse_event("content_block_delta", &block_delta));
    out.push_str(&sse_event("content_block_stop", &block_stop));
    out.push_str(&sse_event("message_delta", &message_delta));
    out.push_str(&sse_event("message_stop", &message_stop));
    out
}

#[derive(Clone)]
struct AnthropicMock {
    calls: Arc<AtomicUsize>,
}

async fn anthropic_handler(
    State(state): State<AnthropicMock>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    let n = state.calls.fetch_add(1, Ordering::SeqCst);
    let sse = if n == 0 {
        anthropic_tool_use_sse(
            "mcp_call_tool",
            &json!({
                "server": "local_echo",
                "tool": "echo",
                "arguments": { "msg": "hi-v1" },
            }),
        )
    } else {
        anthropic_text_sse("mcp tool finished")
    };
    (StatusCode::OK, [("content-type", "text/event-stream")], sse)
}

async fn spawn_anthropic_mock() -> (String, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/v1/messages", post(anthropic_handler))
        .with_state(AnthropicMock {
            calls: Arc::clone(&calls),
        });
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), calls)
}

fn anthropic_yaml_with_mcp(base_url: &str) -> String {
    let script = MCP_STDIO_SCRIPT
        .lines()
        .map(|line| format!("              {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"
schema_version: 1
default_provider: mock_anthropic
default_model: mock-anthropic-model

providers:
  mock_anthropic:
    dialect: anthropic_messages
    base_url: "{base_url}"
    api_key: "sk-mock-anthropic"

profiles:
  neutral:
    context_mode: neutral

models:
  mock-anthropic-model:
    provider: mock_anthropic
    profile: neutral
    context_window: 32768

extensions:
  mcp:
    servers:
      local_echo:
        timeout_ms: 10000
        transport:
          type: stdio
          command: python3
          args:
            - "-u"
            - "-c"
            - |
{script}
"#
    )
}

#[tokio::test]
async fn v1_e2e_anthropic_messages_mcp_stdio_wait_and_call() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let (base_url, calls) = spawn_anthropic_mock().await;
    let cfg_path = dir.path().join("config.yaml");
    fs::write(&cfg_path, anthropic_yaml_with_mcp(&base_url)).unwrap();

    let cfg = build_host_config(&data_dir, Some(&cfg_path), None).unwrap();
    assert!(
        cfg.extensions.mcp_bridge.is_some(),
        "配置了 extensions.mcp 必须挂载 MCP 桥"
    );
    let wire_names: Vec<String> = cfg
        .extensions
        .tools
        .iter()
        .map(|t| t.descriptor().wire_name.clone())
        .collect();
    assert!(
        !wire_names.iter().any(|n| n == "bash"),
        "bash 已收口到 JS 工具层，不再由 Rust 侧预挂载"
    );
    assert!(wire_names.iter().any(|n| n == "mcp_call_tool"));

    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    assert!(
        runtime
            .js_tools()
            .descriptors()
            .iter()
            .any(|descriptor| descriptor.wire_name == "bash"),
        "boot 后 JS bash 必须可用"
    );
    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

    let mut out = Vec::new();
    let code = execute_print_with_dispatcher(
        &dispatcher,
        &project,
        "call the local echo MCP tool",
        OutputFormat::StreamJson,
        true,
        Duration::from_secs(3),
        CancellationToken::new(),
        &mut out,
    )
    .await
    .unwrap();

    assert_eq!(code, 0, "MCP 调用后应正常收束");
    assert_eq!(calls.load(Ordering::SeqCst), 2, "一次工具调用 + 一次收束");

    let thread_id = {
        let lines = ndjson_lines(&out);
        let kinds = fact_kinds(&lines);
        assert!(
            kinds.iter().any(|k| k == "tool_call_completed"),
            "缺少 tool_call_completed，实际: {kinds:?}"
        );
        let completed = fact_by_kind(&lines, "tool_call_completed").unwrap();
        assert_eq!(completed["wire_name"], "mcp_call_tool");
        assert_eq!(completed["is_error"], false);
        assert!(
            completed["output"]["text"]
                .as_str()
                .is_some_and(|t| t.contains("echo:hi-v1")),
            "MCP 工具结果应包含子进程 echo 内容，实际: {}",
            completed["output"]
        );
        lines.last().unwrap()["thread_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&ThreadId::from(thread_id), 0, 512)
        .await
        .unwrap();
    let injected_delta = facts.iter().any(|f| {
        f.fact_type == "extension.fact"
            && f.payload_json.get("namespace").and_then(Value::as_str) == Some("context.delta")
            && f.payload_json.get("ext_type").and_then(Value::as_str) == Some("mcp")
    });
    assert!(
        injected_delta,
        "Turn 边界必须注入 Fact::ExtensionFact(namespace=context.delta, ext_type=mcp)"
    );

    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn v1_e2e_restart_recovers_ledger_and_epoch_manifest() {
    let dir = TempDir::new().unwrap();
    let data_dir = dir.path().join("data");
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let (base_url, _calls) = spawn_openai_mock("printf 'restart-me'").await;
    let cfg_path = dir.path().join("config.yaml");
    fs::write(&cfg_path, openai_yaml(&base_url, "")).unwrap();

    let thread_id = {
        let cfg = build_host_config(&data_dir, Some(&cfg_path), None).unwrap();
        let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
        let dispatcher = HostDispatcher::new(Arc::clone(&runtime));

        let mut out = Vec::new();
        let code = execute_print_with_dispatcher(
            &dispatcher,
            &project,
            "run a tool then finish",
            OutputFormat::StreamJson,
            false,
            Duration::ZERO,
            CancellationToken::new(),
            &mut out,
        )
        .await
        .unwrap();
        assert_eq!(code, 0);

        let lines = ndjson_lines(&out);
        let tid = lines.last().unwrap()["thread_id"]
            .as_str()
            .unwrap()
            .to_owned();

        runtime.shutdown().await.unwrap();
        drop(dispatcher);
        drop(runtime);
        tid
    };

    let cfg = build_host_config(&data_dir, Some(&cfg_path), None).unwrap();
    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    let report = runtime.boot_report();
    assert_eq!(report.expired_decisions_closed, 0);
    assert_eq!(report.auto_recovered_completed, 0);
    assert_eq!(report.auto_recovered_aborted, 0);
    assert_eq!(report.marked_indeterminate, 0);

    let tid = ThreadId::from(thread_id);
    let thread = runtime
        .engine()
        .store()
        .get_thread(&tid)
        .await
        .unwrap()
        .expect("历史 [[Thread]] 投影必须可读");
    assert_eq!(thread.project_root, fs::canonicalize(&project).unwrap());
    assert!(thread.head_thread_seq > 0);

    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&tid, 0, 512)
        .await
        .unwrap();
    assert!(!facts.is_empty(), "重启后历史 [[Fact]] 必须完整可读");
    assert!(
        facts.iter().any(|f| f.fact_type == "tool.call_completed"),
        "历史工具事实必须保留"
    );

    let epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&tid)
        .await
        .unwrap()
        .expect("活跃 [[ContextEpoch]] 必须可读");
    let cfg_bytes = runtime
        .storage()
        .get_bytes(&epoch.manifest.harness_config_hash)
        .await
        .unwrap()
        .expect("[[EpochManifest]] 配置快照 CAS 对象必须可读");
    let stored_cfg: HarnessConfigSnapshot =
        serde_json::from_slice(&cfg_bytes).expect("配置快照必须可反序列化");
    assert_eq!(stored_cfg.model_id, "mock-openai-model");

    let manifest_bytes = runtime
        .storage()
        .get_bytes(&epoch.manifest.tool_manifest_hash)
        .await
        .unwrap()
        .expect("[[EpochManifest]] 工具清单 CAS 对象必须可读");
    let stored_manifest: ToolManifestSnapshot =
        serde_json::from_slice(&manifest_bytes).expect("工具清单必须可反序列化");
    assert!(
        stored_manifest.tools.iter().any(|t| t.wire_name == "bash"),
        "工具清单必须钉死 bash"
    );

    runtime.shutdown().await.unwrap();
}

#[test]
fn build_host_config_rejects_malformed_mcp_extension_instead_of_silently_ignoring() {
    let dir = TempDir::new().unwrap();
    let cfg_path = dir.path().join("bad-mcp.yaml");
    fs::write(
        &cfg_path,
        r#"
schema_version: 1
default_provider: mock
providers:
  mock:
    dialect: openai_responses
    base_url: "http://127.0.0.1:9999/v1"
    api_key: "sk-test"
extensions:
  mcp:
    servers:
      broken: "not-a-valid-server-object"
"#,
    )
    .unwrap();

    let err = build_host_config(&dir.path().join("data"), Some(&cfg_path), None)
        .err()
        .expect("畸形 extensions.mcp 必须显式报错，绝不静默跳过");
    assert!(
        err.contains("extensions.mcp"),
        "错误信息应指向 extensions.mcp，实际: {err}"
    );
}
