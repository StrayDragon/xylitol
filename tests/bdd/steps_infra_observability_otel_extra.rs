use std::net::SocketAddr;
use std::time::Duration;

use crate::bdd::prelude::*;
use crate::bdd::steps_infra_observability::OtelBdd;
use rstest::fixture;
use rstest_bdd_macros::{given, then, when};
use xylitol_official_plugin_provider_anthropic::provider::AnthropicMessagesAdapter;
use xylitol_official_plugin_provider_openai::provider::trace::ObservationIoTier;
use xylitol_plugin_sdk::XyModel;
use xylitol_plugin_sdk::model::XyChunk;

pub(crate) const BDD_MODEL: &str = "claude-bdd-mock";

fn c2830_options(gate: &xylitol_plugin_sdk::ObsGate) -> xylitol_plugin_sdk::XyGenerateOptions {
    xylitol_plugin_sdk::XyGenerateOptions {
        obs_session: xylitol_official_plugin_provider_openai::ObsSessionContext {
            session_id: Some(crate::bdd::steps_infra_observability::SESSION_UUID.into()),
            ..Default::default()
        },
        obs_gate: gate.clone(),
        ..Default::default()
    }
}

enum Frame {
    Sse { event: &'static str, data: String },
    Stall,
}

fn message_start() -> Frame {
    Frame::Sse {
        event: "message_start",
        data: r#"{"type":"message_start","message":{"id":"msg_bdd","role":"assistant","content":[],"model":"claude-bdd-mock","stop_reason":null,"usage":{"input_tokens":12,"output_tokens":1}}}"#.into(),
    }
}

fn block_start() -> Frame {
    Frame::Sse {
        event: "content_block_start",
        data:
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#
                .into(),
    }
}

fn text_delta(text: &str) -> Frame {
    Frame::Sse {
        event: "content_block_delta",
        data: format!(
            r#"{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":{}}}}}"#,
            serde_json::to_string(text).expect("quote text"),
        ),
    }
}

fn happy_script() -> Vec<Frame> {
    vec![
        message_start(),
        block_start(),
        text_delta("bdd 你好"),
        Frame::Sse {
            event: "content_block_stop",
            data: r#"{"type":"content_block_stop","index":0}"#.into(),
        },
        Frame::Sse {
            event: "message_delta",
            data: r#"{"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":7}}"#.into(),
        },
        Frame::Sse {
            event: "message_stop",
            data: r#"{"type":"message_stop"}"#.into(),
        },
    ]
}

fn stall_after_text_script() -> Vec<Frame> {
    vec![
        message_start(),
        block_start(),
        text_delta("半程"),
        Frame::Stall,
    ]
}

async fn spawn_mock(script: Vec<Frame>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock upstream");
    let addr = listener.local_addr().expect("mock addr");
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let Ok((mut sock, _)) = listener.accept().await else {
            return;
        };
        let mut buf = vec![0u8; 64 * 1024];
        let _ = tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf)).await;
        let head =
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        if sock.write_all(head).await.is_err() {
            return;
        }
        for frame in script {
            match frame {
                Frame::Sse { event, data } => {
                    let payload = format!("event: {event}\ndata: {data}\n\n");
                    if sock.write_all(payload.as_bytes()).await.is_err() {
                        return;
                    }
                    let _ = sock.flush().await;
                }
                Frame::Stall => {
                    let () = futures::future::pending().await;
                    return;
                }
            }
        }
    });
    addr
}

pub struct MockUpstreamBdd {
    pub(crate) addr: RefCell<Option<SocketAddr>>,
    pub(crate) saw_text: std::cell::Cell<bool>,
}

#[fixture]
pub fn mock_upstream_bdd() -> MockUpstreamBdd {
    MockUpstreamBdd {
        addr: RefCell::new(None),
        saw_text: std::cell::Cell::new(false),
    }
}

fn build_model(addr: SocketAddr) -> AnthropicMessagesAdapter {
    AnthropicMessagesAdapter::new(
        "bdd-key".into(),
        BDD_MODEL.into(),
        Some(format!("http://{addr}")),
        None,
    )
}

#[given("mock 上游按正常完成脚本回放 Anthropic SSE")]
pub(crate) async fn g_c2830_mock_happy(mock_upstream_bdd: &MockUpstreamBdd) {
    let addr = spawn_mock(happy_script()).await;
    *mock_upstream_bdd.addr.borrow_mut() = Some(addr);
}

#[given("mock 上游仅回放半程 SSE 后挂起")]
pub(crate) async fn g_c2830_mock_stall(mock_upstream_bdd: &MockUpstreamBdd) {
    let addr = spawn_mock(stall_after_text_script()).await;
    *mock_upstream_bdd.addr.borrow_mut() = Some(addr);
}

#[when("以 io=truncated 的观测闸对 mock 上游驱动一次流式生成并耗尽全部事件")]
pub(crate) async fn w_c2830_drive(otel_bdd: &OtelBdd, mock_upstream_bdd: &MockUpstreamBdd) {
    let gate = xylitol_plugin_sdk::ObsGate::new();
    otel_bdd.mount_io(&gate, ObservationIoTier::Truncated);
    let addr = mock_upstream_bdd.addr.borrow().expect("mock started");
    let model = build_model(addr);
    let mut stream = XyModel::generate_stream(&model, vec![], &[], true, c2830_options(&gate))
        .await
        .expect("mock stream established");
    while let Some(item) = stream.next().await {
        if let Err(e) = item {
            panic!("[c2830] mock stream error: {e}");
        }
    }
}

#[when("流式生成收到首个文本增量后放弃该流")]
pub(crate) async fn w_c2830_abort(otel_bdd: &OtelBdd, mock_upstream_bdd: &MockUpstreamBdd) {
    let gate = xylitol_plugin_sdk::ObsGate::new();
    otel_bdd.mount_io(&gate, ObservationIoTier::Truncated);
    let addr = mock_upstream_bdd.addr.borrow().expect("mock started");
    let model = build_model(addr);
    let mut stream = XyModel::generate_stream(&model, vec![], &[], true, c2830_options(&gate))
        .await
        .expect("mock stream established");
    while let Some(item) = stream.next().await {
        match item.expect("abort 前不得出错") {
            XyChunk::TextDelta(_) => {
                mock_upstream_bdd.saw_text.set(true);
                break;
            }
            _ => continue,
        }
    }
    assert!(
        mock_upstream_bdd.saw_text.get(),
        "c2830: 放弃前必须已收到文本增量"
    );
    drop(stream);
}

fn prop<'a>(record: &'a fastrace::collector::SpanRecord, key: &str) -> Option<&'a str> {
    record
        .properties
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_ref())
}

fn c2830_llm_span(records: &[fastrace::collector::SpanRecord]) -> &fastrace::collector::SpanRecord {
    records
        .iter()
        .rev()
        .find(|s| {
            s.name == "llm.request"
                && s.properties
                    .iter()
                    .any(|(k, v)| k == "langfuse.observation.model.name" && v.as_ref() == BDD_MODEL)
        })
        .expect("c2830: mock 模型的 llm.request span")
}

fn event_has(span: &fastrace::collector::SpanRecord, name: &str, key: &str, value: &str) -> bool {
    span.events.iter().any(|e| {
        e.name == name
            && e.properties
                .iter()
                .any(|(k, v)| k == key && v.as_ref() == value)
    })
}

#[then("同一 llm.request span 上同时记录 raw 与 mapped 事件")]
pub(crate) fn t_c2830_raw_mapped(otel_bdd: &OtelBdd) {
    let records = otel_bdd.records();
    let llm = c2830_llm_span(&records);
    assert!(
        event_has(llm, "raw", "kind", "raw"),
        "r1462: 应有 raw 事件，实际 {:?}",
        llm.events
    );
    assert!(
        event_has(llm, "mapped", "variant", "TextDelta"),
        "r1462: 应有 mapped TextDelta，实际 {:?}",
        llm.events
    );
    assert!(
        event_has(llm, "mapped", "variant", "Done"),
        "r1462: 应有 mapped Done，实际 {:?}",
        llm.events
    );
}

#[then("llm.request 携带来自适配器 HTTP 前捕获的观测输入")]
pub(crate) fn t_c2830_input(otel_bdd: &OtelBdd) {
    let records = otel_bdd.records();
    let llm = c2830_llm_span(&records);
    let input = prop(llm, "langfuse.observation.input")
        .expect("r1473: io=truncated 流式路径必须携带 observation.input");
    assert!(
        input.contains(BDD_MODEL) && input.contains("\"stream\":true"),
        "r1473: input 应为适配器组装的请求体：{input}"
    );
}

#[then("llm.request 以 ERROR/aborted 收口并按档 flush 输入输出且不伪造 usage")]
pub(crate) fn t_c2830_abort(otel_bdd: &OtelBdd) {
    let records = otel_bdd.records();
    let llm = c2830_llm_span(&records);
    assert_eq!(
        prop(llm, "langfuse.observation.level"),
        Some("ERROR"),
        "r1474: 提前结束必须标 ERROR"
    );
    assert_eq!(
        prop(llm, "langfuse.observation.status_message"),
        Some("aborted"),
        "r1474: status_message 必须为 aborted"
    );
    let input = prop(llm, "langfuse.observation.input")
        .expect("r1474: abort 也必须按档 flush 已缓冲 input");
    assert!(input.contains("\"stream\":true"), "{input}");
    let output = prop(llm, "langfuse.observation.output")
        .expect("r1474: abort 必须按档 flush 已缓冲 output");
    assert!(output.contains("半程"), "{output}");
    assert!(
        prop(llm, "langfuse.observation.usage_details").is_none(),
        "r1474: 不得伪造 usage_details"
    );
}
