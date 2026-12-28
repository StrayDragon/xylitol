//! 纯函数线协议归一化：确定性 `tool_call_id` 重映射、结构化工具配对修复与异厂商思考字段剥离。

use crate::config::ProviderDialect;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use xylitol_sdk::{CasRef, LlmRequest, ProviderMessage, ProviderToolCall, ToolCallId};

/// 中断后缺失闭合结果时补写的结构化错误正文。
const MISSING_TOOL_RESULT_CONTENT: &str = "tool execution did not complete";
const MAX_OPENAI_TOOL_CALL_ID_LEN: usize = 40;
const MAX_ANTHROPIC_TOOL_CALL_ID_LEN: usize = 64;

/// 按目标方言归一化消息序列，避免跨厂商 ID 非法、角色断裂与孤儿工具结果触发上游 HTTP 400。
pub fn normalize_messages_for_dialect(
    messages: &[ProviderMessage],
    dialect: ProviderDialect,
) -> Vec<ProviderMessage> {
    normalize_messages_for_dialect_with_prefix(messages, dialect, None)
}

/// 按声明的不可变前缀边界归一化：前缀与尾部各自处理同角色合并、孤儿配对与 ID 重映射，
/// 保证压缩分叉的旧前缀线协议字节不变，尾部指令只追加在新的原生消息块中。
pub fn normalize_messages_for_dialect_with_prefix(
    messages: &[ProviderMessage],
    dialect: ProviderDialect,
    immutable_prefix_messages: Option<usize>,
) -> Vec<ProviderMessage> {
    let Some(prefix_len) =
        immutable_prefix_messages.filter(|len| *len > 0 && *len < messages.len())
    else {
        return normalize_segment(messages, dialect);
    };
    let mut out = normalize_segment(&messages[..prefix_len], dialect);
    out.extend(normalize_segment(&messages[prefix_len..], dialect));
    out
}

/// 供方言 wire 构造器使用的请求级归一化；返回值同时给出归一化后的不可变前缀消息数。
pub fn normalize_request_messages(
    req: &LlmRequest,
    dialect: ProviderDialect,
) -> (Vec<ProviderMessage>, Option<usize>) {
    let Some(prefix_len) = req
        .immutable_prefix_messages
        .filter(|len| *len > 0 && *len < req.messages.len())
    else {
        return (normalize_segment(&req.messages, dialect), None);
    };
    let mut prefix = normalize_segment(&req.messages[..prefix_len], dialect);
    let suffix = normalize_segment(&req.messages[prefix_len..], dialect);
    let normalized_prefix_len = prefix.len();
    prefix.extend(suffix);
    (prefix, Some(normalized_prefix_len))
}

fn normalize_segment(
    messages: &[ProviderMessage],
    dialect: ProviderDialect,
) -> Vec<ProviderMessage> {
    let mut id_map: HashMap<String, ToolCallId> = HashMap::new();
    let mut pending: Vec<PendingToolCall> = Vec::new();
    let mut deferred_facts: Vec<ProviderMessage> = Vec::new();
    let mut out: Vec<ProviderMessage> = Vec::new();

    for message in messages {
        match message {
            ProviderMessage::ToolResult {
                tool_call_id,
                wire_name,
                is_error,
                content,
            } => {
                let mapped_id = map_tool_call_id(tool_call_id, dialect, &mut id_map);
                // ~keep 无前置 Assistant 工具调用的孤儿结果直接丢弃，防止上游拒绝悬空引用。
                let Some(slot) = pending
                    .iter_mut()
                    .find(|call| call.id == mapped_id && call.result.is_none())
                else {
                    continue;
                };
                slot.result = Some(ProviderMessage::ToolResult {
                    tool_call_id: mapped_id,
                    wire_name: wire_name.clone(),
                    is_error: *is_error,
                    content: content.clone(),
                });
            }
            ProviderMessage::ReadOnlyHistoricalFact { label, body } => {
                let fact = ProviderMessage::ReadOnlyHistoricalFact {
                    label: label.clone(),
                    body: body.clone(),
                };
                if pending.is_empty() {
                    finalize_pending(&mut out, &mut pending);
                    out.append(&mut deferred_facts);
                    out.push(fact);
                } else {
                    // ~keep 工具结果进行中穿插的历史事实延后到闭合结果之后，避免打断原生工具配对。
                    deferred_facts.push(fact);
                }
            }
            other => {
                finalize_pending(&mut out, &mut pending);
                out.append(&mut deferred_facts);
                match other {
                    ProviderMessage::User {
                        content,
                        attachments,
                    } => push_user(&mut out, content.clone(), attachments.clone()),
                    ProviderMessage::Assistant {
                        content,
                        tool_calls,
                    } => {
                        let mapped_calls: Vec<ProviderToolCall> = tool_calls
                            .iter()
                            .map(|call| ProviderToolCall {
                                tool_call_id: map_tool_call_id(
                                    &call.tool_call_id,
                                    dialect,
                                    &mut id_map,
                                ),
                                wire_name: call.wire_name.clone(),
                                arguments_json: call.arguments_json.clone(),
                            })
                            .collect();
                        if mapped_calls.is_empty() {
                            push_assistant_text(&mut out, content.clone());
                        } else {
                            pending = mapped_calls
                                .iter()
                                .map(|call| PendingToolCall {
                                    id: call.tool_call_id.clone(),
                                    wire_name: call.wire_name.clone(),
                                    result: None,
                                })
                                .collect();
                            out.push(ProviderMessage::Assistant {
                                content: content.clone(),
                                tool_calls: mapped_calls,
                            });
                        }
                    }
                    ProviderMessage::ReadOnlyHistoricalFact { .. } => unreachable!(),
                    ProviderMessage::ToolResult { .. } => unreachable!(),
                }
            }
        }
    }
    finalize_pending(&mut out, &mut pending);
    out.append(&mut deferred_facts);
    out
}

/// 移除目标方言无法理解的异厂商选项命名空间，阻断加密思考签名与不透明推理字段跨厂商透传。
pub fn strip_foreign_provider_options(
    options: &BTreeMap<String, Value>,
    dialect: ProviderDialect,
) -> BTreeMap<String, Value> {
    let mut stripped = options.clone();
    let foreign = match dialect {
        ProviderDialect::OpenAiResponses => "anthropic",
        ProviderDialect::AnthropicMessages => "openai",
    };
    stripped.remove(foreign);
    stripped
}

struct PendingToolCall {
    id: ToolCallId,
    wire_name: String,
    result: Option<ProviderMessage>,
}

fn finalize_pending(out: &mut Vec<ProviderMessage>, pending: &mut Vec<PendingToolCall>) {
    for call in pending.drain(..) {
        out.push(call.result.unwrap_or_else(|| ProviderMessage::ToolResult {
            tool_call_id: call.id,
            wire_name: call.wire_name,
            is_error: true,
            content: MISSING_TOOL_RESULT_CONTENT.into(),
        }));
    }
}

fn push_user(out: &mut Vec<ProviderMessage>, content: String, attachments: Vec<CasRef>) {
    if let Some(ProviderMessage::User {
        content: existing,
        attachments: existing_attachments,
    }) = out.last_mut()
    {
        merge_text(existing, &content);
        existing_attachments.extend(attachments);
        return;
    }
    out.push(ProviderMessage::User {
        content,
        attachments,
    });
}

fn push_assistant_text(out: &mut Vec<ProviderMessage>, content: String) {
    if let Some(ProviderMessage::Assistant {
        content: existing,
        tool_calls,
    }) = out.last_mut()
        && tool_calls.is_empty()
    {
        merge_text(existing, &content);
        return;
    }
    if content.is_empty() {
        return;
    }
    out.push(ProviderMessage::Assistant {
        content,
        tool_calls: Vec::new(),
    });
}

fn merge_text(existing: &mut String, addition: &str) {
    if addition.is_empty() {
        return;
    }
    if existing.is_empty() {
        *existing = addition.to_owned();
    } else {
        existing.push_str("\n\n");
        existing.push_str(addition);
    }
}

fn map_tool_call_id(
    raw: &ToolCallId,
    dialect: ProviderDialect,
    cache: &mut HashMap<String, ToolCallId>,
) -> ToolCallId {
    let raw_str = raw.as_str();
    if let Some(mapped) = cache.get(raw_str) {
        return mapped.clone();
    }
    let mapped = if is_valid_tool_call_id(raw_str, dialect) {
        // ~keep 已合规 ID 原样保留，保证同方言重放零缓存前缀扰动。
        raw.clone()
    } else {
        let digest = blake3::hash(raw_str.as_bytes()).to_hex();
        ToolCallId::from(format!("tc_{}", &digest.as_str()[..16]))
    };
    cache.insert(raw_str.to_owned(), mapped.clone());
    mapped
}

fn is_valid_tool_call_id(id: &str, dialect: ProviderDialect) -> bool {
    if id.is_empty() {
        return false;
    }
    match dialect {
        ProviderDialect::OpenAiResponses => id.len() <= MAX_OPENAI_TOOL_CALL_ID_LEN,
        ProviderDialect::AnthropicMessages => {
            id.len() <= MAX_ANTHROPIC_TOOL_CALL_ID_LEN
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        }
    }
}
