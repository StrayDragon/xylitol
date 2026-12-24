//! OpenAI Responses API 基类适配（基于 `async-openai`）。

use crate::catalog::ModelCatalog;
use crate::config::ProviderDialect;
use crate::manifest::canonical_json_bytes;
use crate::normalize::{normalize_messages_for_dialect, strip_foreign_provider_options};
use async_openai::Client;
use async_openai::config::OpenAIConfig;
use async_openai::error::OpenAIError;
use async_openai::types::responses::{
    CreateResponse, EasyInputContent, EasyInputMessage, FunctionCallOutput,
    FunctionCallOutputItemParam, FunctionTool, FunctionToolCall, InputItem, InputParam, Item,
    OutputItem, OutputMessageContent, Reasoning, ReasoningEffort, Response, ResponseStreamEvent,
    Role, Status, Tool,
};
use async_trait::async_trait;
use futures_util::StreamExt;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::*;

/// OpenAI Responses API 提供方实现。
pub struct OpenAiResponsesProvider {
    id: String,
    client: Client<OpenAIConfig>,
    catalog: Arc<ModelCatalog>,
}

impl OpenAiResponsesProvider {
    /// 以指定 `base_url` 与 `api_key` 构造 OpenAI Responses 适配器。
    pub fn new(
        id: impl Into<String>,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        catalog: Arc<ModelCatalog>,
    ) -> Self {
        let cfg = OpenAIConfig::new()
            .with_api_base(base_url)
            .with_api_key(api_key);
        Self {
            id: id.into(),
            client: Client::with_config(cfg),
            catalog,
        }
    }
}

/// 将纯函数投影得到的 `LlmRequest` 映射为 `async-openai` 的 `CreateResponse` 线协议载荷。
pub fn build_create_response(req: &LlmRequest) -> CreateResponse {
    let normalized_messages =
        normalize_messages_for_dialect(&req.messages, ProviderDialect::OpenAiResponses);
    let provider_options =
        strip_foreign_provider_options(&req.provider_options, ProviderDialect::OpenAiResponses);
    let instructions = if req.system_blocks.is_empty() {
        None
    } else {
        Some(req.system_blocks.join("\n\n"))
    };

    let mut items = Vec::new();
    for msg in &normalized_messages {
        match msg {
            ProviderMessage::User { content } => {
                items.push(InputItem::EasyMessage(EasyInputMessage {
                    r#type: Default::default(),
                    role: Role::User,
                    content: EasyInputContent::Text(content.clone()),
                    phase: None,
                }));
            }
            ProviderMessage::Assistant {
                content,
                tool_calls,
            } => {
                if !content.is_empty() {
                    items.push(InputItem::EasyMessage(EasyInputMessage {
                        r#type: Default::default(),
                        role: Role::Assistant,
                        content: EasyInputContent::Text(content.clone()),
                        phase: None,
                    }));
                }
                for tc in tool_calls {
                    items.push(InputItem::Item(Item::FunctionCall(FunctionToolCall {
                        arguments: tc.arguments_json.clone(),
                        call_id: tc.tool_call_id.as_str().to_owned(),
                        namespace: None,
                        name: tc.wire_name.clone(),
                        id: None,
                        status: None,
                        caller: None,
                        r#async: None,
                    })));
                }
            }
            ProviderMessage::ToolResult {
                tool_call_id,
                wire_name,
                content,
                ..
            } => {
                items.push(InputItem::Item(Item::FunctionCallOutput(
                    FunctionCallOutputItemParam {
                        call_id: Some(tool_call_id.as_str().to_owned()),
                        output: FunctionCallOutput::Text(content.clone()),
                        id: None,
                        status: None,
                        name: Some(wire_name.clone()),
                        namespace: None,
                        caller: None,
                    },
                )));
            }
            ProviderMessage::ReadOnlyHistoricalFact { label, body } => {
                items.push(InputItem::EasyMessage(EasyInputMessage {
                    r#type: Default::default(),
                    role: Role::User,
                    content: EasyInputContent::Text(format!("[historical_fact:{label}]\n{body}")),
                    phase: None,
                }));
            }
        }
    }

    let native_defer = provider_options
        .get("openai")
        .and_then(|v| v.get("native_defer_loading"))
        .and_then(|b| b.as_bool())
        .or_else(|| {
            provider_options
                .get("native_defer_loading")
                .and_then(|b| b.as_bool())
        })
        .unwrap_or(false);

    let tools = if req.tools.is_empty() {
        None
    } else {
        Some(
            req.tools
                .iter()
                .map(|t| {
                    let defer = if native_defer && t.plugin_id.starts_with("mcp") {
                        Some(true)
                    } else {
                        None
                    };
                    Tool::Function(FunctionTool {
                        name: t.wire_name.clone(),
                        parameters: Some(t.json_schema.clone()),
                        strict: Some(false),
                        description: Some(t.description.clone()),
                        defer_loading: defer,
                        r#async: None,
                        output_schema: None,
                        allowed_callers: None,
                    })
                })
                .collect(),
        )
    };

    let cache_hash = blake3::hash(&canonical_json_bytes(&req.fingerprint))
        .to_hex()
        .to_string();
    let prompt_cache_key = Some(format!("xylitol:{}", &cache_hash[..32]));

    let reasoning = provider_options
        .get("openai")
        .and_then(|v| {
            v.get("reasoning")
                .and_then(|r| r.get("effort"))
                .or_else(|| v.get("reasoning_effort"))
        })
        .and_then(|v| v.as_str())
        .and_then(parse_reasoning_effort)
        .map(|effort| Reasoning {
            effort: Some(effort),
            summary: None,
            ..Default::default()
        });

    let mut create = CreateResponse {
        input: InputParam::Items(items),
        instructions,
        max_output_tokens: req.max_output_tokens,
        model: Some(req.fingerprint.model_id.clone()),
        prompt_cache_key,
        reasoning,
        store: Some(false),
        stream: Some(true),
        temperature: req.temperature,
        tools,
        ..Default::default()
    };

    if create.model.as_deref() == Some("") {
        create.model = None;
    }
    create
}

fn parse_reasoning_effort(raw: &str) -> Option<ReasoningEffort> {
    match raw {
        "none" => Some(ReasoningEffort::None),
        "minimal" => Some(ReasoningEffort::Minimal),
        "low" => Some(ReasoningEffort::Low),
        "medium" => Some(ReasoningEffort::Medium),
        "high" => Some(ReasoningEffort::High),
        "xhigh" => Some(ReasoningEffort::Xhigh),
        _ => None,
    }
}

#[async_trait]
impl ModelProvider for OpenAiResponsesProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    async fn complete(
        &self,
        req: LlmRequest,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }

        let create_req = build_create_response(&req);
        let responses = self.client.responses();
        let mut stream = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = responses.create_stream(create_req) => {
                res.map_err(map_openai_error)?
            }
        };

        let mut streamed_text = String::new();
        let mut streamed_reasoning = String::new();
        let mut final_response: Option<Response> = None;

        loop {
            let next_item = tokio::select! {
                _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                item = stream.next() => item,
            };
            let Some(item) = next_item else {
                break;
            };
            let event = item.map_err(map_openai_error)?;
            match event {
                ResponseStreamEvent::ResponseOutputTextDelta(ev) => {
                    streamed_text.push_str(&ev.delta);
                    let _ = delta_tx.try_send(EphemeralDelta::AssistantTextDelta {
                        thread_id: ThreadId::from(""),
                        correlation_id: CorrelationId::from(""),
                        step_index: 0,
                        delta: ev.delta,
                    });
                }
                ResponseStreamEvent::ResponseReasoningSummaryTextDelta(ev) => {
                    streamed_reasoning.push_str(&ev.delta);
                    let _ = delta_tx.try_send(EphemeralDelta::ReasoningDelta {
                        thread_id: ThreadId::from(""),
                        correlation_id: CorrelationId::from(""),
                        step_index: 0,
                        delta: ev.delta,
                    });
                }
                ResponseStreamEvent::ResponseReasoningTextDelta(ev) => {
                    streamed_reasoning.push_str(&ev.delta);
                    let _ = delta_tx.try_send(EphemeralDelta::ReasoningDelta {
                        thread_id: ThreadId::from(""),
                        correlation_id: CorrelationId::from(""),
                        step_index: 0,
                        delta: ev.delta,
                    });
                }
                ResponseStreamEvent::ResponseCompleted(ev) => {
                    final_response = Some(ev.response);
                }
                ResponseStreamEvent::ResponseIncomplete(ev) => {
                    final_response = Some(ev.response);
                }
                ResponseStreamEvent::ResponseFailed(ev) => {
                    let msg = ev
                        .response
                        .error
                        .map(|e| format!("{:?}: {}", e.code, e.message))
                        .unwrap_or_else(|| "response failed".into());
                    return Err(ProviderError::Transient(msg));
                }
                _ => {}
            }
        }

        let Some(resp) = final_response else {
            return Err(ProviderError::Transient(
                "openai responses stream closed without terminal event".into(),
            ));
        };

        let mut assistant_text = String::new();
        let mut tool_calls = Vec::new();
        for item in &resp.output {
            match item {
                OutputItem::Message(msg) => {
                    for part in &msg.content {
                        if let OutputMessageContent::OutputText(t) = part {
                            assistant_text.push_str(&t.text);
                        }
                    }
                }
                OutputItem::FunctionCall(fc) => {
                    tool_calls.push(ProviderToolCall {
                        tool_call_id: ToolCallId::from(fc.call_id.clone()),
                        wire_name: fc.name.clone(),
                        arguments_json: fc.arguments.clone(),
                    });
                }
                _ => {}
            }
        }
        if assistant_text.is_empty() {
            assistant_text = streamed_text;
        }

        let mut usage = match resp.usage {
            Some(u) => TokenUsage {
                input_tokens: u64::from(u.input_tokens),
                output_tokens: u64::from(u.output_tokens),
                cache_read_tokens: u64::from(u.input_tokens_details.cached_tokens),
                cache_write_tokens: 0,
                cost_micros: 0,
            },
            None => TokenUsage::default(),
        };
        let model_id = if resp.model.is_empty() {
            req.fingerprint.model_id.clone()
        } else {
            resp.model
        };
        usage.cost_micros = self.catalog.estimate_cost_micros(&model_id, &usage);

        let finish_reason = if !tool_calls.is_empty() {
            FinishReason::ToolUse
        } else {
            match resp.status {
                Status::Completed => FinishReason::Stop,
                Status::Incomplete => FinishReason::Length,
                other => FinishReason::Other {
                    detail: format!("{other:?}"),
                },
            }
        };

        Ok(LlmResponse {
            model_id,
            assistant_text,
            reasoning: (!streamed_reasoning.is_empty()).then_some(streamed_reasoning),
            tool_calls,
            usage,
            finish_reason,
        })
    }
}

fn map_openai_error(err: OpenAIError) -> ProviderError {
    match err {
        OpenAIError::ApiError(api) => {
            let status = api.status_code.as_u16();
            let code = api.api_error.code.as_deref().unwrap_or("");
            let msg = format!("{status} {code}: {}", api.api_error.message);
            if status == 429
                || status >= 500
                || matches!(
                    code,
                    "rate_limit_exceeded" | "server_error" | "overloaded" | "timeout"
                )
            {
                ProviderError::Transient(msg)
            } else {
                ProviderError::Fatal(msg)
            }
        }
        OpenAIError::Reqwest(e) => {
            if let Some(status) = e.status() {
                let code = status.as_u16();
                if code == 429 || code >= 500 {
                    return ProviderError::Transient(e.to_string());
                }
                if (400..500).contains(&code) {
                    return ProviderError::Fatal(e.to_string());
                }
            }
            ProviderError::Transient(e.to_string())
        }
        OpenAIError::StreamError(e) => ProviderError::Transient(e.to_string()),
        OpenAIError::InvalidArgument(msg) => ProviderError::Fatal(msg),
        other => ProviderError::Transient(other.to_string()),
    }
}
