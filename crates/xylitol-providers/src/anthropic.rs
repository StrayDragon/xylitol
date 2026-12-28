//! Anthropic Messages API 基类适配（基于官方 `anthropic` crate，`anthropics/anthropic-sdk-rust`）。

use crate::catalog::ModelCatalog;
use crate::config::{ProviderConfigError, ProviderDialect};
use crate::normalize::{normalize_request_messages, strip_foreign_provider_options};
use anthropic::Client;
use anthropic::error::{CallError, StreamError};
use anthropic::types::messages::{
    Base64ImageSourceMediaType, CacheControl, ContentBlockDelta, ContentBlockParam,
    ContentBlockStartEventContentBlock, DocumentBlockParam, DocumentBlockParamSource,
    ImageBlockParam, ImageBlockParamSource, MessageContentParam, MessageCreateParams,
    MessageCreateSystem, MessageParam, MessageStreamEvent, Model, StopReason, TextBlockParam, Tool,
    ToolInputSchema, ToolResultBlockParam, ToolSearchToolBm25_20251119,
    ToolSearchToolBm25_20251119Type, ToolUnion, ToolUseBlockParam,
};
use async_trait::async_trait;
use base64::Engine as _;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::*;

const DEFAULT_ANTHROPIC_MAX_TOKENS: i64 = 4096;
/// 单附件送模字节上限，与 Host 侧 CAS 暂存上限一致。
const MAX_ATTACHMENT_BYTES: usize = 16 * 1024 * 1024;

/// 构造后的 Anthropic Messages 线协议请求（携带可选服务端 `compaction` 等透传扩展字段）。
#[derive(Debug, Clone)]
pub struct AnthropicWireRequest {
    pub params: MessageCreateParams,
    pub extra_fields: serde_json::Map<String, serde_json::Value>,
}

impl AnthropicWireRequest {
    /// 序列化为可发送与单测断言的 JSON 对象（包含扩展透传字段）。
    pub fn to_json_value(&self) -> Result<serde_json::Value, ProviderError> {
        let mut val = serde_json::to_value(&self.params)
            .map_err(|e| ProviderError::Fatal(format!("serialize anthropic params: {e}")))?;
        if let Some(obj) = val.as_object_mut() {
            for (k, v) in &self.extra_fields {
                obj.insert(k.clone(), v.clone());
            }
        }
        Ok(val)
    }
}

/// Anthropic Messages API 提供方实现。
pub struct AnthropicMessagesProvider {
    id: String,
    client: Client,
    catalog: Arc<ModelCatalog>,
    cas_slot: Arc<OnceLock<Arc<dyn CasStore>>>,
}

impl AnthropicMessagesProvider {
    /// 以指定 `base_url` 与 `api_key` 构造 Anthropic Messages 适配器。
    pub fn new(
        id: impl Into<String>,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        catalog: Arc<ModelCatalog>,
    ) -> Result<Self, ProviderConfigError> {
        let client = Client::builder()
            .api_key(api_key)
            .base_url(base_url)
            .max_retries(0)
            .build()
            .map_err(|e| ProviderConfigError::ProviderInit(e.to_string()))?;
        Ok(Self {
            id: id.into(),
            client,
            catalog,
            cas_slot: Arc::new(OnceLock::new()),
        })
    }

    /// 注入 CAS 读取槽位，供 `complete` 懒读附件原始字节。
    pub fn with_cas(self, cas: Arc<dyn CasStore>) -> Self {
        let _ = self.cas_slot.set(cas);
        self
    }

    /// 与宿主共享同一个延迟绑定 CAS 槽位（装配完成后再填充）。
    pub fn with_cas_slot(mut self, slot: Arc<OnceLock<Arc<dyn CasStore>>>) -> Self {
        self.cas_slot = slot;
        self
    }
}

/// 将纯函数投影产物 `LlmRequest` 映射为 Anthropic Messages 线协议请求（含缓存断点、`defer_loading` 与合并同角色消息）。
pub fn build_anthropic_wire_request(req: &LlmRequest) -> AnthropicWireRequest {
    // ~keep 同步预览零 CAS 读取，附件一律降级为占位文本，避免 base64 落入遥测 CAS。
    assemble_anthropic_wire_request(req, &HashMap::new(), &ModelCatalog::default())
}

/// 发送期构造：按需从 CAS 懒读图片/PDF 并编码为 base64 块，不支持模态降级占位。
async fn build_anthropic_wire_request_with_cas(
    req: &LlmRequest,
    cas: Option<&dyn CasStore>,
    catalog: &ModelCatalog,
) -> AnthropicWireRequest {
    let resolved = load_supported_attachments(req, cas, catalog).await;
    assemble_anthropic_wire_request(req, &resolved, catalog)
}

async fn load_supported_attachments(
    req: &LlmRequest,
    cas: Option<&dyn CasStore>,
    catalog: &ModelCatalog,
) -> HashMap<String, Vec<u8>> {
    let mut resolved = HashMap::new();
    let Some(cas) = cas else {
        return resolved;
    };
    let model_id = req.fingerprint.model_id.as_str();
    for msg in &req.messages {
        let ProviderMessage::User { attachments, .. } = msg else {
            continue;
        };
        for attachment in attachments {
            if resolved.contains_key(&attachment.blake3)
                || !anthropic_modality_allows(model_id, &attachment.content_type, catalog)
            {
                continue;
            }
            match cas.get_bytes(&attachment.blake3).await {
                Ok(Some(bytes)) if bytes.len() <= MAX_ATTACHMENT_BYTES => {
                    resolved.insert(attachment.blake3.clone(), bytes);
                }
                _ => {}
            }
        }
    }
    resolved
}

fn anthropic_modality_allows(model_id: &str, content_type: &str, catalog: &ModelCatalog) -> bool {
    // ~keep 目录未收录的新/自定义模型默认放行标准图片与 PDF，仅当目录或 YAML 显式禁用时降级。
    let modalities = catalog.get(model_id).map(|entry| &entry.modalities);
    match content_type {
        "image/jpeg" | "image/png" | "image/gif" | "image/webp" => {
            modalities.is_none_or(|entry| entry.image)
        }
        "application/pdf" => modalities.is_none_or(|entry| entry.pdf),
        _ => false,
    }
}

fn anthropic_image_media_type(content_type: &str) -> Option<Base64ImageSourceMediaType> {
    match content_type {
        "image/jpeg" => Some(Base64ImageSourceMediaType::Jpeg),
        "image/png" => Some(Base64ImageSourceMediaType::Png),
        "image/gif" => Some(Base64ImageSourceMediaType::Gif),
        "image/webp" => Some(Base64ImageSourceMediaType::WebP),
        _ => None,
    }
}

fn assemble_anthropic_wire_request(
    req: &LlmRequest,
    resolved: &HashMap<String, Vec<u8>>,
    catalog: &ModelCatalog,
) -> AnthropicWireRequest {
    let (normalized_messages, immutable_prefix_len) =
        normalize_request_messages(req, ProviderDialect::AnthropicMessages);
    let provider_options =
        strip_foreign_provider_options(&req.provider_options, ProviderDialect::AnthropicMessages);
    let mut role_groups: Vec<(bool, Vec<ContentBlockParam>)> = Vec::new();
    let mut prefix_group_indices: Vec<usize> = Vec::new();
    let mut push_block = |is_user: bool, block: ContentBlockParam, is_prefix: bool| {
        if let Some((last_is_user, blocks)) = role_groups.last_mut()
            && *last_is_user == is_user
        {
            blocks.push(block);
            return;
        }
        role_groups.push((is_user, vec![block]));
        if is_prefix {
            prefix_group_indices.push(role_groups.len() - 1);
        }
    };

    for (index, msg) in normalized_messages.iter().enumerate() {
        let is_prefix = immutable_prefix_len.is_some_and(|len| index < len);
        match msg {
            ProviderMessage::User {
                content,
                attachments,
            } => {
                if attachments.is_empty() {
                    push_block(
                        true,
                        ContentBlockParam::Text(TextBlockParam::new(content)),
                        is_prefix,
                    );
                    continue;
                }
                if !content.is_empty() {
                    push_block(
                        true,
                        ContentBlockParam::Text(TextBlockParam::new(content)),
                        is_prefix,
                    );
                }
                let model_id = req.fingerprint.model_id.as_str();
                for attachment in attachments {
                    let short_hash = &attachment.blake3[..12.min(attachment.blake3.len())];
                    let allowed =
                        anthropic_modality_allows(model_id, &attachment.content_type, catalog);
                    let bytes = resolved.get(&attachment.blake3).filter(|_| allowed);
                    let image_media_type = anthropic_image_media_type(&attachment.content_type);
                    match (bytes, image_media_type) {
                        (Some(bytes), Some(media_type)) => {
                            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                            push_block(
                                true,
                                ContentBlockParam::Image(ImageBlockParam::new(
                                    ImageBlockParamSource::base64(b64, media_type),
                                )),
                                is_prefix,
                            );
                        }
                        (Some(bytes), None) if attachment.content_type == "application/pdf" => {
                            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                            push_block(
                                true,
                                ContentBlockParam::Document(DocumentBlockParam::new(
                                    DocumentBlockParamSource::base64(b64),
                                )),
                                is_prefix,
                            );
                        }
                        _ => {
                            push_block(
                                true,
                                ContentBlockParam::Text(TextBlockParam::new(format!(
                                    "[attachment omitted: {}, {}B, cas={}]",
                                    attachment.content_type, attachment.byte_len, short_hash
                                ))),
                                is_prefix,
                            );
                        }
                    }
                }
            }
            ProviderMessage::ReadOnlyHistoricalFact { label, body } => {
                push_block(
                    true,
                    ContentBlockParam::Text(TextBlockParam::new(format!(
                        "[historical_fact:{label}]\n{body}"
                    ))),
                    is_prefix,
                );
            }
            ProviderMessage::ToolResult {
                tool_call_id,
                is_error,
                content,
                ..
            } => {
                let block = ToolResultBlockParam::new(tool_call_id.as_str())
                    .content(content.clone())
                    .is_error(*is_error);
                push_block(true, ContentBlockParam::ToolResult(block), is_prefix);
            }
            ProviderMessage::Assistant {
                content,
                tool_calls,
            } => {
                if !content.is_empty() {
                    push_block(
                        false,
                        ContentBlockParam::Text(TextBlockParam::new(content)),
                        is_prefix,
                    );
                }
                for tc in tool_calls {
                    let input_val: serde_json::Value = serde_json::from_str(&tc.arguments_json)
                        .unwrap_or_else(|_| serde_json::json!({}));
                    let tu = ToolUseBlockParam::builder()
                        .id(tc.tool_call_id.as_str())
                        .name(tc.wire_name.as_str())
                        .input(input_val)
                        .build();
                    push_block(false, ContentBlockParam::ToolUse(tu), is_prefix);
                }
            }
        }
    }
    drop(push_block);

    if role_groups.is_empty() {
        role_groups.push((
            true,
            vec![ContentBlockParam::Text(TextBlockParam::new("Continue."))],
        ));
    }

    // ~keep 普通请求在倒数第二条消息打 ephemeral 断点；压缩分叉沿用原前缀的第二末组，
    // 不因追加尾部而挪动旧前缀缓存断点。
    let bp_idx = if immutable_prefix_len.is_some() {
        prefix_group_indices
            .len()
            .checked_sub(2)
            .and_then(|index| prefix_group_indices.get(index).copied())
    } else {
        role_groups.len().checked_sub(2)
    };
    if let Some(bp_idx) = bp_idx
        && let Some(last_block) = role_groups[bp_idx].1.last_mut()
    {
        apply_cache_control_to_block(last_block);
    }

    let messages: Vec<MessageParam> = role_groups
        .into_iter()
        .map(|(is_user, blocks)| {
            let content = MessageContentParam::Blocks(blocks);
            if is_user {
                MessageParam::user(content)
            } else {
                MessageParam::assistant(content)
            }
        })
        .collect();

    let max_tokens = req
        .max_output_tokens
        .map(i64::from)
        .unwrap_or(DEFAULT_ANTHROPIC_MAX_TOKENS);
    let mut params = MessageCreateParams::new(
        Model::from(req.fingerprint.model_id.as_str()),
        messages,
        max_tokens,
    );

    if !req.system_blocks.is_empty() {
        let mut sys_blocks: Vec<TextBlockParam> =
            req.system_blocks.iter().map(TextBlockParam::new).collect();
        if let Some(last) = sys_blocks.last_mut() {
            *last = last.clone().cache_control(CacheControl::ephemeral());
        }
        params = params.system(MessageCreateSystem::Blocks(sys_blocks));
    }

    let anthropic_opts = provider_options.get("anthropic");
    let native_defer_loading = anthropic_opts
        .and_then(|v| v.get("native_defer_loading"))
        .and_then(|v| v.as_bool())
        .or_else(|| {
            provider_options
                .get("native_defer_loading")
                .and_then(|v| v.as_bool())
        })
        .unwrap_or(false);

    if !req.tools.is_empty() {
        let mut any_deferred = false;
        let mut custom_tools: Vec<(Tool, bool)> = req
            .tools
            .iter()
            .map(|t| {
                let is_deferred = native_defer_loading && t.plugin_id.starts_with("mcp");
                if is_deferred {
                    any_deferred = true;
                }
                let schema = build_tool_input_schema(&t.json_schema);
                let mut tool = Tool::new(&t.wire_name, schema).description(&t.description);
                if is_deferred {
                    tool = tool.defer_loading(true);
                }
                (tool, is_deferred)
            })
            .collect();

        // ~keep cache_control 必须落在最后一个非 deferred 工具上，绝不放在 deferred 工具上打断前缀缓存。
        if let Some((tool, _)) = custom_tools
            .iter_mut()
            .rev()
            .find(|(_, deferred)| !*deferred)
        {
            *tool = tool.clone().cache_control(CacheControl::ephemeral());
        }

        let mut unions: Vec<ToolUnion> = custom_tools
            .into_iter()
            .map(|(t, _)| ToolUnion::Custom(t))
            .collect();
        if any_deferred {
            unions.push(ToolUnion::ToolSearchToolBm25_20251119(
                ToolSearchToolBm25_20251119::new(
                    ToolSearchToolBm25_20251119Type::ToolSearchToolBm25_20251119,
                ),
            ));
        }
        params = params.tools(unions);
    }

    let mut extra_fields = serde_json::Map::new();
    if let Some(compaction) = anthropic_opts.and_then(|v| v.get("compaction")) {
        extra_fields.insert("compaction".into(), compaction.clone());
    }
    let explicit_thinking = anthropic_opts.and_then(|v| v.get("thinking"));
    let explicit_output_config = anthropic_opts.and_then(|v| v.get("output_config"));
    if let Some(thinking) = explicit_thinking {
        extra_fields.insert("thinking".into(), thinking.clone());
    }
    if let Some(output_config) = explicit_output_config {
        extra_fields.insert("output_config".into(), output_config.clone());
    }
    // ~keep 通用顶层 reasoning_effort 仅在未显式指定厂商专属字段时映射为 adaptive thinking + output_config.effort。
    if let Some(level) = provider_options
        .get("reasoning_effort")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !level.eq_ignore_ascii_case("none")
    {
        if explicit_thinking.is_none() {
            extra_fields.insert("thinking".into(), serde_json::json!({ "type": "adaptive" }));
        }
        let effort_val = serde_json::Value::String(level.to_ascii_lowercase());
        match extra_fields.get_mut("output_config") {
            Some(serde_json::Value::Object(obj)) => {
                obj.entry("effort".to_owned()).or_insert(effort_val);
            }
            None => {
                extra_fields.insert(
                    "output_config".into(),
                    serde_json::json!({ "effort": effort_val }),
                );
            }
            _ => {}
        }
    }

    AnthropicWireRequest {
        params,
        extra_fields,
    }
}

fn build_tool_input_schema(schema: &serde_json::Value) -> ToolInputSchema {
    let mut input_schema = ToolInputSchema::new();
    if let Some(props) = schema.get("properties") {
        input_schema = input_schema.properties(props.clone());
    }
    if let Some(req_arr) = schema.get("required").and_then(|v| v.as_array()) {
        let req_keys: Vec<String> = req_arr
            .iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect();
        input_schema = input_schema.required(req_keys);
    }
    input_schema
}

fn apply_cache_control_to_block(block: &mut ContentBlockParam) {
    match block {
        ContentBlockParam::Text(tb) => {
            *tb = tb.clone().cache_control(CacheControl::ephemeral());
        }
        ContentBlockParam::ToolResult(tr) => {
            *tr = tr.clone().cache_control(CacheControl::ephemeral());
        }
        ContentBlockParam::ToolUse(tu) => {
            *tu = tu.clone().cache_control(CacheControl::ephemeral());
        }
        ContentBlockParam::Image(img) => {
            *img = img.clone().cache_control(CacheControl::ephemeral());
        }
        ContentBlockParam::Document(doc) => {
            *doc = doc.clone().cache_control(CacheControl::ephemeral());
        }
        _ => {}
    }
}

#[derive(Debug, Default)]
struct PendingAnthropicTool {
    id: String,
    name: String,
    args_json: String,
}

#[async_trait]
impl ModelProvider for AnthropicMessagesProvider {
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

        let cas_arc = self.cas_slot.get().cloned();
        let wire =
            build_anthropic_wire_request_with_cas(&req, cas_arc.as_deref(), &self.catalog).await;
        let call = if wire.extra_fields.is_empty() {
            self.client.messages().create_stream(wire.params)
        } else {
            let mut body = wire.to_json_value()?;
            if let Some(obj) = body.as_object_mut() {
                obj.insert("stream".into(), serde_json::Value::Bool(true));
            }
            self.client
                .messages()
                .create_stream(wire.params)
                .json_body(&body)
        };

        let mut stream = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = call => res.map_err(map_anthropic_error)?,
        };

        let mut model_id = req.fingerprint.model_id.clone();
        let mut assistant_text = String::new();
        let mut reasoning = String::new();
        let mut active_tools: BTreeMap<i64, PendingAnthropicTool> = BTreeMap::new();
        let mut usage = TokenUsage::default();
        let mut stop_reason: Option<StopReason> = None;

        loop {
            let next_ev = tokio::select! {
                _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                ev = stream.try_next() => ev,
            };
            let Some(event) = next_ev.map_err(map_anthropic_stream_error)? else {
                break;
            };
            match event {
                MessageStreamEvent::MessageStart(ev) => {
                    let m = ev.message.model.as_str();
                    if !m.is_empty() {
                        model_id = m.to_owned();
                    }
                    usage.input_tokens = ev.message.usage.input_tokens.max(0) as u64;
                    usage.output_tokens = ev.message.usage.output_tokens.max(0) as u64;
                    usage.cache_read_tokens =
                        ev.message.usage.cache_read_input_tokens.unwrap_or(0).max(0) as u64;
                    usage.cache_write_tokens = ev
                        .message
                        .usage
                        .cache_creation_input_tokens
                        .unwrap_or(0)
                        .max(0) as u64;
                }
                MessageStreamEvent::ContentBlockStart(ev) => {
                    if let ContentBlockStartEventContentBlock::ToolUse(tu) = ev.content_block {
                        active_tools.insert(
                            ev.index,
                            PendingAnthropicTool {
                                id: tu.id,
                                name: tu.name,
                                args_json: String::new(),
                            },
                        );
                    }
                }
                MessageStreamEvent::ContentBlockDelta(ev) => match ev.delta {
                    ContentBlockDelta::Text(td) => {
                        assistant_text.push_str(&td.text);
                        let _ = delta_tx.try_send(EphemeralDelta::AssistantTextDelta {
                            thread_id: ThreadId::from(""),
                            correlation_id: CorrelationId::from(""),
                            step_index: 0,
                            delta: td.text,
                        });
                    }
                    ContentBlockDelta::Thinking(th) => {
                        reasoning.push_str(&th.thinking);
                        let _ = delta_tx.try_send(EphemeralDelta::ReasoningDelta {
                            thread_id: ThreadId::from(""),
                            correlation_id: CorrelationId::from(""),
                            step_index: 0,
                            delta: th.thinking,
                        });
                    }
                    ContentBlockDelta::InputJson(ij) => {
                        if let Some(pending) = active_tools.get_mut(&ev.index) {
                            pending.args_json.push_str(&ij.partial_json);
                        }
                    }
                    _ => {}
                },
                MessageStreamEvent::MessageDelta(ev) => {
                    if let Some(sr) = ev.delta.stop_reason {
                        stop_reason = Some(sr);
                    }
                    if let Some(u) = ev.usage {
                        if u.output_tokens > 0 {
                            usage.output_tokens = u.output_tokens as u64;
                        }
                        if let Some(inp) = u.input_tokens {
                            usage.input_tokens = inp.max(0) as u64;
                        }
                        if let Some(cr) = u.cache_read_input_tokens {
                            usage.cache_read_tokens = cr.max(0) as u64;
                        }
                        if let Some(cw) = u.cache_creation_input_tokens {
                            usage.cache_write_tokens = cw.max(0) as u64;
                        }
                    }
                }
                _ => {}
            }
        }

        let tool_calls: Vec<ProviderToolCall> = active_tools
            .into_values()
            .map(|t| ProviderToolCall {
                tool_call_id: ToolCallId::from(t.id),
                wire_name: t.name,
                arguments_json: if t.args_json.is_empty() {
                    "{}".into()
                } else {
                    t.args_json
                },
            })
            .collect();

        usage.cost_micros = self.catalog.estimate_cost_micros(&model_id, &usage);

        let finish_reason = if !tool_calls.is_empty() {
            FinishReason::ToolUse
        } else {
            match stop_reason {
                Some(StopReason::EndTurn | StopReason::StopSequence) | None => FinishReason::Stop,
                Some(StopReason::ToolUse) => FinishReason::ToolUse,
                Some(StopReason::MaxTokens) => FinishReason::Length,
                Some(other) => FinishReason::Other {
                    detail: other.as_str().to_owned(),
                },
            }
        };

        Ok(LlmResponse {
            model_id,
            assistant_text,
            reasoning: (!reasoning.is_empty()).then_some(reasoning),
            tool_calls,
            usage,
            finish_reason,
        })
    }
}

fn map_anthropic_error(err: CallError) -> ProviderError {
    match err {
        CallError::Api(api) => {
            let status = api.status().as_u16();
            if status == 429 || status == 529 || status >= 500 {
                ProviderError::Transient(api.to_string())
            } else {
                ProviderError::Fatal(api.to_string())
            }
        }
        CallError::Timeout(e) => ProviderError::Transient(e.to_string()),
        CallError::Connection(e) => ProviderError::Transient(e.to_string()),
        CallError::Request(e) => ProviderError::Fatal(e.to_string()),
        other => ProviderError::Transient(other.to_string()),
    }
}

fn map_anthropic_stream_error(err: StreamError) -> ProviderError {
    ProviderError::Transient(err.to_string())
}
