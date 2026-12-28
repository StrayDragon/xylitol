//! `[[ContextEpoch]]` 纯函数投影器（原生工具消息投影 + OT2 窗口压力守卫，10 分钟可删）。

use crate::catalog::ModelCatalog;
use crate::compaction::{
    CompactionAudit, CompactionError, CompactionInput, CompactionPolicyConfig, CompactionTrigger,
    DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS, extract_recent_user_turns, render_fact_transcript,
};
use crate::compaction_runtime::{CompactionRuntime, SharedCompactionRuntime};
use crate::config::{
    configured_context_window, configured_max_output_tokens, configured_provider_options,
    configured_system_preamble, configured_window_policy,
};
use crate::manifest::canonical_json_bytes;
use async_trait::async_trait;
use std::collections::HashMap;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use xylitol_sdk::*;

/// 纯函数投影：纪元内工具调用、结果与中止全部保留为原生结构化消息，绝不折叠成伪工具文本块。
pub fn project_messages_lossless(
    facts: &[FactEnvelope],
    epoch: &ContextEpochProjection,
    _active_tools: &BTreeSet<&str>,
    clear_before_seq: u64,
) -> Vec<ProviderMessage> {
    let in_epoch = |f: &FactEnvelope| {
        f.thread_seq >= epoch.start_seq && epoch.end_seq.is_none_or(|end| f.thread_seq <= end)
    };
    let treeshake_before = treeshake_before_seq(facts, epoch);

    let mut history_last_by_key: BTreeMap<String, u64> = BTreeMap::new();
    for f in facts.iter().filter(|f| in_epoch(f)) {
        if f.thread_seq >= treeshake_before {
            continue;
        }
        if let Fact::ExtensionFact {
            namespace, data, ..
        } = &f.payload
            && namespace == "context.delta"
            && let Some(key) = context_delta_key(data)
        {
            history_last_by_key.insert(key.to_owned(), f.thread_seq);
        }
    }

    let mut out = Vec::new();
    for f in facts.iter().filter(|f| in_epoch(f)) {
        match &f.payload {
            Fact::UserInputAccepted {
                content,
                attachments,
                ..
            } => out.push(ProviderMessage::User {
                content: content.text_or_preview().to_owned(),
                attachments: attachments.clone(),
            }),
            Fact::LlmCallCommitted {
                assistant_text,
                tool_calls,
                ..
            } => {
                let text = assistant_text.text_or_preview().to_owned();
                let calls: Vec<ProviderToolCall> = tool_calls.iter().map(to_provider_tc).collect();
                if !text.is_empty() || !calls.is_empty() {
                    out.push(ProviderMessage::Assistant {
                        content: text,
                        tool_calls: calls,
                    });
                }
            }
            Fact::ToolCallPlanned {
                tool_call_id,
                wire_name,
                arguments,
                ..
            } => append_native_tool_call(
                &mut out,
                ProviderToolCall {
                    tool_call_id: tool_call_id.clone(),
                    wire_name: wire_name.clone(),
                    arguments_json: arguments.text_or_preview().to_owned(),
                },
            ),
            Fact::ToolCallCompleted {
                tool_call_id,
                wire_name,
                is_error,
                output,
                ..
            } => {
                let body = render_tool_body(output, f.thread_seq < clear_before_seq);
                out.push(ProviderMessage::ToolResult {
                    tool_call_id: tool_call_id.clone(),
                    wire_name: wire_name.clone(),
                    is_error: *is_error,
                    content: body,
                });
            }
            Fact::ToolCallAborted {
                tool_call_id,
                wire_name,
                reason,
                partial_output,
                ..
            } => {
                out.push(ProviderMessage::ToolResult {
                    tool_call_id: tool_call_id.clone(),
                    wire_name: wire_name.clone(),
                    is_error: true,
                    content: render_abort_body(reason, partial_output.as_ref()),
                });
            }
            Fact::ProjectRewound {
                to_checkpoint_id,
                invalidated_verification_ids,
                ..
            } => out.push(ProviderMessage::ReadOnlyHistoricalFact {
                label: "project_rewound".into(),
                body: format!(
                    "rewound to {to_checkpoint_id}; invalidated={invalidated_verification_ids:?}"
                ),
            }),
            Fact::ExtensionFact {
                namespace,
                ext_type,
                data,
                ..
            } if namespace == "hook" => out.push(ProviderMessage::ReadOnlyHistoricalFact {
                label: format!("hook:{ext_type}"),
                body: data.to_string(),
            }),
            Fact::ExtensionFact {
                namespace,
                ext_type,
                data,
                ..
            } if namespace == "context.delta" => {
                if f.thread_seq < treeshake_before
                    && let Some(key) = context_delta_key(data)
                {
                    if history_last_by_key.get(key) != Some(&f.thread_seq) {
                        continue;
                    }
                    if context_delta_action(data) == "remove" {
                        continue;
                    }
                }
                out.push(ProviderMessage::ReadOnlyHistoricalFact {
                    label: format!("context.delta:{ext_type}"),
                    body: render_context_delta(data),
                });
            }
            _ => {}
        }
    }
    out
}

fn append_native_tool_call(out: &mut Vec<ProviderMessage>, call: ProviderToolCall) {
    if let Some(ProviderMessage::Assistant { tool_calls, .. }) = out.last_mut() {
        if tool_calls
            .iter()
            .any(|existing| existing.tool_call_id == call.tool_call_id)
        {
            return;
        }
        tool_calls.push(call);
        return;
    }
    out.push(ProviderMessage::Assistant {
        content: String::new(),
        tool_calls: vec![call],
    });
}

fn render_abort_body(reason: &AbortReason, partial_output: Option<&PayloadOrCas>) -> String {
    let reason_text = serde_json::to_value(reason)
        .ok()
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| format!("{reason:?}"));
    match partial_output {
        Some(partial) => format!(
            "tool execution aborted: {reason_text}\npartial output: {}",
            partial.text_or_preview()
        ),
        None => format!("tool execution aborted: {reason_text}"),
    }
}

fn treeshake_before_seq(facts: &[FactEnvelope], epoch: &ContextEpochProjection) -> u64 {
    facts
        .iter()
        .find_map(|f| match &f.payload {
            Fact::ContextEpochOpened { epoch_id, .. } if epoch_id == &epoch.epoch_id => {
                Some(f.thread_seq)
            }
            _ => None,
        })
        .unwrap_or(epoch.start_seq)
}

fn context_delta_key(data: &serde_json::Value) -> Option<&str> {
    data.get("key")
        .and_then(|v| v.as_str())
        .filter(|key| !key.is_empty())
}

fn context_delta_action(data: &serde_json::Value) -> &str {
    data.get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("update")
}

fn render_context_delta(data: &serde_json::Value) -> String {
    data.get("rendered_text")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| data.to_string())
}

fn to_provider_tc(tc: &PlannedToolProposal) -> ProviderToolCall {
    ProviderToolCall {
        tool_call_id: tc.tool_call_id.clone(),
        wire_name: tc.wire_name.clone(),
        arguments_json: tc.arguments.text_or_preview().to_owned(),
    }
}

fn preview_compact(text: &str, max_bytes: usize) -> String {
    let (head, truncated) = utf8_preview(text.as_bytes(), max_bytes);
    if truncated {
        format!("{head}...")
    } else {
        head
    }
}

fn render_tool_body(output: &PayloadOrCas, clear_large: bool) -> String {
    if !clear_large {
        return output.text_or_preview().to_owned();
    }
    match output {
        PayloadOrCas::Cas(cas) => {
            let hash_prefix = &cas.blake3[..cas.blake3.len().min(12)];
            format!(
                "[cleared tool output, cas={hash_prefix}, {}B]",
                cas.byte_len
            )
        }
        PayloadOrCas::Inline { text } if text.len() > 1024 => {
            format!("[cleared inline tool output, {}B]", text.len())
        }
        PayloadOrCas::Inline { text } => text.clone(),
    }
}

/// 基于字符数/3 的轻量保守令牌估算（零重型分词器依赖）。
pub fn estimate_request_tokens(req: &LlmRequest) -> u64 {
    let mut chars: usize = 0;
    let mut attachment_tokens: u64 = 0;
    for s in &req.system_blocks {
        chars += s.chars().count();
    }
    for m in &req.messages {
        match m {
            ProviderMessage::User {
                content,
                attachments,
            } => {
                chars += content.chars().count();
                // ~keep 按 MIME 前缀做保守令牌估算，零 CAS 读取。
                for attachment in attachments {
                    attachment_tokens += if attachment.content_type.starts_with("image/") {
                        1_000
                    } else if attachment.content_type == "application/pdf" {
                        2_000
                    } else {
                        500
                    };
                }
            }
            ProviderMessage::Assistant {
                content,
                tool_calls,
            } => {
                chars += content.chars().count();
                for tc in tool_calls {
                    chars += tc.wire_name.len() + tc.arguments_json.chars().count();
                }
            }
            ProviderMessage::ToolResult { content, .. } => chars += content.chars().count(),
            ProviderMessage::ReadOnlyHistoricalFact { label, body } => {
                chars += label.len() + body.chars().count();
            }
        }
    }
    for t in &req.tools {
        chars += t.wire_name.len() + t.description.chars().count();
    }
    (chars as u64).div_ceil(3) + attachment_tokens
}

#[derive(Debug, Clone)]
struct EpochPrefixAnchor {
    static_prefix_hash: [u8; 32],
    message_hashes: Vec<[u8; 32]>,
}

/// 完整纯函数 `[[ContextEpoch]]` 投影器（实现 `ContextProjector`）。
pub struct EpochProjector {
    cas: Arc<dyn CasStore>,
    catalog: Arc<ModelCatalog>,
    anchors: Mutex<HashMap<EpochId, EpochPrefixAnchor>>,
    drift_warnings: AtomicU64,
}

impl EpochProjector {
    /// 构造投影器。
    pub fn new(cas: Arc<dyn CasStore>, catalog: Arc<ModelCatalog>) -> Self {
        Self {
            cas,
            catalog,
            anchors: Mutex::new(HashMap::new()),
            drift_warnings: AtomicU64::new(0),
        }
    }

    /// 读取同纪元前缀漂移告警累计次数，供单测与观测断言。
    pub fn drift_warning_count(&self) -> u64 {
        self.drift_warnings.load(Ordering::Relaxed)
    }

    fn check_prefix_anchor(&self, epoch: &ContextEpochProjection, req: &LlmRequest) {
        let static_prefix_hash = static_prefix_hash(&req.system_blocks, &req.tools);
        let message_hashes = anchored_message_hashes(&req.messages);
        let mut anchors = self
            .anchors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(anchor) = anchors.get_mut(&epoch.epoch_id) else {
            anchors.insert(
                epoch.epoch_id.clone(),
                EpochPrefixAnchor {
                    static_prefix_hash,
                    message_hashes,
                },
            );
            return;
        };
        if anchor.static_prefix_hash != static_prefix_hash {
            self.drift_warnings.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                epoch_id = %epoch.epoch_id,
                model_id = %epoch.model_id,
                drift_kind = "static_prefix",
                "epoch prefix drift: system/tools static prefix changed"
            );
        }
        if message_prefix_drifted(&anchor.message_hashes, &message_hashes) {
            self.drift_warnings.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(
                epoch_id = %epoch.epoch_id,
                model_id = %epoch.model_id,
                drift_kind = "message_prefix",
                "epoch prefix drift: anchored message prefix changed"
            );
        } else if message_hashes.len() > anchor.message_hashes.len() {
            // ~keep 纯追加的历史消息纳入新前缀锚点，后续步骤继续校验其内容不被改写。
            anchor.message_hashes = message_hashes;
        }
    }
}

fn static_prefix_hash(system_blocks: &[String], tools: &[ToolDescriptor]) -> [u8; 32] {
    let payload = serde_json::json!({
        "system_blocks": system_blocks,
        "tools": tools,
    });
    *blake3::hash(&canonical_json_bytes(&payload)).as_bytes()
}

fn anchored_message_hashes(messages: &[ProviderMessage]) -> Vec<[u8; 32]> {
    messages
        .iter()
        // ~keep 尾部瞬态 [meter] 每步变化，不纳入不可变前缀锚点。
        .filter(|message| {
            !matches!(
                message,
                ProviderMessage::ReadOnlyHistoricalFact { label, .. } if label == "meter"
            )
        })
        .map(|message| {
            let bytes = serde_json::to_vec(message).unwrap_or_default();
            *blake3::hash(&bytes).as_bytes()
        })
        .collect()
}

fn message_prefix_drifted(anchored: &[[u8; 32]], current: &[[u8; 32]]) -> bool {
    current.len() < anchored.len()
        || anchored
            .iter()
            .zip(current.iter())
            .any(|(left, right)| left != right)
}

#[async_trait]
impl ContextProjector for EpochProjector {
    async fn project(
        &self,
        _thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
        facts: &[FactEnvelope],
        config: &HarnessConfigSnapshot,
        manifest: &ToolManifestSnapshot,
        meter: &ResourceMeter,
    ) -> Result<LlmRequest, CoreError> {
        let active_tools: BTreeSet<&str> = manifest
            .tools
            .iter()
            .map(|t| t.wire_name.as_str())
            .collect();

        let mut system_blocks = Vec::new();
        if let Some(preamble) = configured_system_preamble(config) {
            system_blocks.push(preamble);
        }

        // ~keep 从 CAS 回水压缩交接正文，并仅纳入稀疏有效 Rollup（严格排除 ProjectRewound 失效验证）。
        let mut rehydrate_parts = Vec::new();
        if let Some(hash) = &epoch.handoff_cas_hash
            && let Some(bytes) = self.cas.get_bytes(hash).await?
        {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if !text.trim().is_empty() {
                rehydrate_parts.push(format!("## Compacted Handoff\n{text}"));
            }
        }
        if let Some(snapshot) = epoch.rollup.extensions.get(CONTEXT_DELTA_SNAPSHOT_KEY) {
            let rendered = render_context_delta_snapshot(snapshot);
            if !rendered.trim().is_empty() {
                rehydrate_parts.push(format!("## Restored Environment Context\n{rendered}"));
            }
        }
        if !epoch.rollup.goal.is_empty() {
            rehydrate_parts.push(format!("Goal: {}", epoch.rollup.goal));
        }
        let valid_verifications: Vec<String> = epoch
            .rollup
            .verifications
            .iter()
            .filter(|v| matches!(v.status, VerificationStatus::Valid))
            .map(|v| format!("[valid] {}: {}", v.command_or_source, v.summary))
            .collect();
        if !valid_verifications.is_empty() {
            rehydrate_parts.push(valid_verifications.join("\n"));
        }
        if !rehydrate_parts.is_empty() {
            system_blocks.push(rehydrate_parts.join("\n\n"));
        }

        let policy = configured_window_policy(config);
        let effective_window = self
            .catalog
            .effective_window(&epoch.model_id, configured_context_window(config));

        let mut messages = project_messages_lossless(facts, epoch, &active_tools, 0);
        // ~keep 若紧随压缩后尚未有新用户输入，补一条轻量续跑提示以满足上游非空 messages 约束。
        if messages.is_empty() && epoch.handoff_cas_hash.is_some() {
            messages.push(ProviderMessage::User {
                content: "Continue based on the compacted context handoff above.".into(),
                attachments: vec![],
            });
        }

        // ~keep 动态 [meter] 必须追加在消息流尾部而非 system_blocks，避免每步破坏 Prompt Cache 前缀。
        if config.context_mode == ContextEvolutionMode::Frontier && policy.expose_meter {
            let cost_usd = (meter.total_cost_micros as f64) / 1_000_000.0;
            let limit = meter.context_window_limit.unwrap_or(effective_window);
            messages.push(ProviderMessage::ReadOnlyHistoricalFact {
                label: "meter".into(),
                body: format!(
                    "[meter] ctx={}/{} cost=${:.4} elapsed={}s",
                    meter.active_context_tokens_est,
                    limit,
                    cost_usd,
                    meter.elapsed_ms / 1000
                ),
            });
        }

        let mut req = LlmRequest {
            fingerprint: CachePrefixFingerprint {
                model_id: epoch.model_id.clone(),
                manifest: epoch.manifest.clone(),
            },
            system_blocks,
            messages,
            tools: manifest.tools.clone(),
            max_output_tokens: configured_max_output_tokens(config).or_else(|| {
                self.catalog
                    .get(&epoch.model_id)
                    .and_then(|e| e.max_output_tokens)
            }),
            temperature: None,
            provider_options: configured_provider_options(config),
            immutable_prefix_messages: None,
        };

        // ~keep Stage A 廉价大输出清理（0 LLM 调用）：仅在 Guided/Neutral 超出 clear_ratio 时收缩旧工具输出。
        if config.context_mode != ContextEvolutionMode::Frontier {
            let est = estimate_request_tokens(&req);
            let clear_threshold = ((effective_window as f64) * policy.clear_ratio) as u64;
            if est >= clear_threshold
                && let Some(cutoff) =
                    compute_clear_cutoff_seq(facts, epoch, policy.keep_recent_steps)
            {
                let mut cleared = project_messages_lossless(facts, epoch, &active_tools, cutoff);
                if cleared.is_empty() && epoch.handoff_cas_hash.is_some() {
                    cleared.push(ProviderMessage::User {
                        content: "Continue based on the compacted context handoff above.".into(),
                        attachments: vec![],
                    });
                }
                req.messages = cleared;
            }
        }

        self.check_prefix_anchor(epoch, &req);
        Ok(req)
    }
}

fn compute_clear_cutoff_seq(
    facts: &[FactEnvelope],
    epoch: &ContextEpochProjection,
    keep_recent_steps: usize,
) -> Option<u64> {
    let step_seqs: Vec<u64> = facts
        .iter()
        .filter(|f| {
            f.thread_seq >= epoch.start_seq && matches!(f.payload, Fact::StepStarted { .. })
        })
        .map(|f| f.thread_seq)
        .collect();
    if step_seqs.len() <= keep_recent_steps {
        return None;
    }
    let idx = step_seqs.len() - keep_recent_steps;
    Some(step_seqs[idx])
}

/// OT2 窗口压缩提案（纯 SDK 数据，10 分钟可删）。
#[derive(Debug, Clone)]
pub struct WindowCompactionPlan {
    pub strategy: CompactionStrategy,
    pub handoff_text: String,
    pub next_rollup: EpochRollup,
    pub tokens_before: u64,
    pub tokens_after: u64,
    /// 压缩审计正文；组合根写入 CAS 后把引用放入 `next_rollup.extensions`。
    pub compaction_audit: Option<CompactionAudit>,
}

/// 检查当前请求是否配置了 Provider 原生服务端 compaction（若开启则跳过本地摘要）。
pub fn has_provider_native_compaction(req: &LlmRequest) -> bool {
    req.provider_options.values().any(|v| {
        v.get("compaction")
            .and_then(|c| c.get("enabled").and_then(|b| b.as_bool()).or(Some(true)))
            .unwrap_or(false)
    })
}

/// 压缩回水时持久化活跃 `context.delta` 基线的扩展键。
pub const CONTEXT_DELTA_SNAPSHOT_KEY: &str = "context.delta.snapshot";

/// `[[EpochRollup]]` 中记录连续压缩次数与最近用户输入序号的扩展键。
pub const COMPACTION_STREAK_KEY: &str = "xylitol.compaction_streak";

/// 压缩快照的总序列化字节上限。
pub const CONTEXT_DELTA_SNAPSHOT_MAX_BYTES: usize = 8 * 1024;

/// 对单个纪元内全部 `context.delta` 按 key 执行 Treeshake，返回按 key 排序且总长不超上限的存活基线。
pub fn build_context_delta_snapshot(
    facts: &[FactEnvelope],
    epoch: &ContextEpochProjection,
) -> Vec<serde_json::Value> {
    #[derive(Clone)]
    struct SnapshotValue {
        rendered: String,
        content_hash: String,
        meta: Option<serde_json::Value>,
    }

    let mut latest: BTreeMap<String, SnapshotValue> = BTreeMap::new();
    // ~keep 压缩后的新纪元快照是历史活跃基线；先继承它，再叠加本纪元增量，避免重复压缩丢失未变化的基线。
    if let Some(entries) = epoch
        .rollup
        .extensions
        .get(CONTEXT_DELTA_SNAPSHOT_KEY)
        .and_then(|value| value.as_array())
    {
        for entry in entries {
            let Some(key) = entry.get("key").and_then(|value| value.as_str()) else {
                continue;
            };
            latest.insert(
                key.to_owned(),
                SnapshotValue {
                    rendered: entry
                        .get("rendered_text")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    content_hash: entry
                        .get("content_hash")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    meta: entry.get("meta").cloned(),
                },
            );
        }
    }

    let mut ordered: Vec<&FactEnvelope> = facts
        .iter()
        .filter(|fact| {
            fact.thread_seq >= epoch.start_seq
                && epoch.end_seq.is_none_or(|end| fact.thread_seq <= end)
        })
        .collect();
    ordered.sort_by_key(|fact| fact.thread_seq);
    for fact in ordered {
        if let Fact::ExtensionFact {
            namespace, data, ..
        } = &fact.payload
            && namespace == "context.delta"
            && let Some(key) = context_delta_key(data)
        {
            if context_delta_action(data) == "remove" {
                latest.remove(key);
            } else {
                latest.insert(
                    key.to_owned(),
                    SnapshotValue {
                        rendered: render_context_delta(data),
                        content_hash: data
                            .get("content_hash")
                            .and_then(|value| value.as_str())
                            .unwrap_or_default()
                            .to_owned(),
                        meta: data.get("meta").cloned(),
                    },
                );
            }
        }
    }

    let mut entries: Vec<serde_json::Value> = Vec::new();
    for (key, value) in latest {
        let Some((fitted, meta)) = fit_snapshot_entry(
            &entries,
            &key,
            &value.rendered,
            &value.content_hash,
            value.meta.as_ref(),
        ) else {
            continue;
        };
        entries.push(snapshot_entry(
            &key,
            &fitted,
            &value.content_hash,
            meta.as_ref(),
        ));
    }
    entries
}

fn snapshot_entry(
    key: &str,
    rendered: &str,
    content_hash: &str,
    meta: Option<&serde_json::Value>,
) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    object.insert("key".into(), serde_json::Value::String(key.to_owned()));
    object.insert(
        "rendered_text".into(),
        serde_json::Value::String(rendered.to_owned()),
    );
    if !content_hash.is_empty() {
        object.insert(
            "content_hash".into(),
            serde_json::Value::String(content_hash.to_owned()),
        );
    }
    if let Some(meta) = meta {
        object.insert("meta".into(), meta.clone());
    }
    serde_json::Value::Object(object)
}

fn fit_snapshot_entry(
    entries: &[serde_json::Value],
    key: &str,
    rendered: &str,
    content_hash: &str,
    meta: Option<&serde_json::Value>,
) -> Option<(String, Option<serde_json::Value>)> {
    if snapshot_entry_fits(entries, key, rendered, content_hash, meta) {
        return Some((rendered.to_owned(), meta.cloned()));
    }
    let active_meta = if snapshot_entry_fits(entries, key, "", content_hash, meta) {
        meta.cloned()
    } else if snapshot_entry_fits(entries, key, "", content_hash, None) {
        None
    } else {
        return None;
    };
    let chars: Vec<char> = rendered.chars().collect();
    let mut low = 0usize;
    let mut high = chars.len();
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        let prefix: String = chars[..mid].iter().collect();
        if snapshot_entry_fits(entries, key, &prefix, content_hash, active_meta.as_ref()) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    Some((chars[..low].iter().collect(), active_meta))
}

fn snapshot_entry_fits(
    entries: &[serde_json::Value],
    key: &str,
    rendered: &str,
    content_hash: &str,
    meta: Option<&serde_json::Value>,
) -> bool {
    let mut candidate = entries.to_vec();
    candidate.push(snapshot_entry(key, rendered, content_hash, meta));
    serde_json::to_vec(&candidate)
        .map(|bytes| bytes.len() <= CONTEXT_DELTA_SNAPSHOT_MAX_BYTES)
        .unwrap_or(false)
}

fn render_context_delta_snapshot(snapshot: &serde_json::Value) -> String {
    let Some(entries) = snapshot.as_array() else {
        return String::new();
    };
    let mut parts = Vec::new();
    for entry in entries {
        let Some(key) = entry.get("key").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(rendered) = entry.get("rendered_text").and_then(|v| v.as_str()) else {
            continue;
        };
        parts.push(format!("[context.delta:{key}]\n{rendered}"));
    }
    parts.join("\n\n")
}
/// OT2 可插拔窗口压力守卫（`Frontier` 仅守 90–95% 防爆底线，`Guided`/`Neutral` 在阈值触发极简摘要回水）。
pub struct DefaultWindowGuard {
    catalog: Arc<ModelCatalog>,
    compaction_runtime: SharedCompactionRuntime,
}

impl DefaultWindowGuard {
    /// 构造默认窗口压力守卫。
    pub fn new(summarizer: Arc<dyn ModelProvider>, catalog: Arc<ModelCatalog>) -> Self {
        Self::with_runtime(Arc::new(CompactionRuntime::new(summarizer)), catalog)
    }

    /// 使用宿主共享的压缩执行器构造窗口守卫。
    pub fn with_runtime(
        compaction_runtime: SharedCompactionRuntime,
        catalog: Arc<ModelCatalog>,
    ) -> Self {
        Self {
            catalog,
            compaction_runtime,
        }
    }

    /// 评估是否触发 Stage B 摘要压缩与稀疏 `[[EpochRollup]]` 回水。
    pub async fn evaluate_and_compact(
        &self,
        _thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
        facts: &[FactEnvelope],
        config: &HarnessConfigSnapshot,
        req: &LlmRequest,
        cancel: CancellationToken,
    ) -> Result<Option<WindowCompactionPlan>, CoreError> {
        if has_provider_native_compaction(req) {
            return Ok(None);
        }
        let policy = configured_window_policy(config);
        let effective_window = self
            .catalog
            .effective_window(&epoch.model_id, configured_context_window(config));
        let ratio = match config.context_mode {
            ContextEvolutionMode::Frontier => policy.emergency_compact_ratio,
            ContextEvolutionMode::Guided | ContextEvolutionMode::Neutral => policy.compact_ratio,
        };
        let ratio_threshold = ((effective_window as f64) * ratio) as u64;
        // ~keep 触发阈值同时为当前模型输出预留空间，避免压缩后仍无法完成下一步回复。
        let configured_output = configured_max_output_tokens(config)
            .unwrap_or(DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS) as u64;
        let reserved_output = configured_output.min(effective_window / 2);
        let output_headroom_threshold = effective_window.saturating_sub(reserved_output);
        let threshold = ratio_threshold.min(output_headroom_threshold);
        let tokens_before = estimate_request_tokens(req);
        if tokens_before < threshold {
            return Ok(None);
        }

        let latest_user_seq = facts
            .iter()
            .filter(|fact| {
                fact.thread_seq >= epoch.start_seq
                    && epoch.end_seq.is_none_or(|end| fact.thread_seq <= end)
            })
            .filter_map(|fact| {
                matches!(fact.payload, Fact::UserInputAccepted { .. }).then_some(fact.thread_seq)
            })
            .max()
            .unwrap_or(0);
        let (previous_count, previous_last_user_seq) =
            read_compaction_streak(&epoch.rollup.extensions);
        let has_new_user_input = latest_user_seq > previous_last_user_seq;
        let mut streak_count = if has_new_user_input {
            0
        } else {
            previous_count
        };
        if !has_new_user_input {
            streak_count = streak_count.saturating_add(1);
            if streak_count >= policy.max_consecutive_compactions {
                tracing::warn!(
                    epoch_id = %epoch.epoch_id,
                    model_id = %epoch.model_id,
                    streak = streak_count,
                    max = policy.max_consecutive_compactions,
                    "compaction streak cap reached without new user input"
                );
                return Ok(None);
            }
        }

        let policy_config = CompactionPolicyConfig::from_snapshot(config);
        let plan = self
            .compaction_runtime
            .plan(
                CompactionTrigger::AutoWindow,
                &req.fingerprint.model_id,
                effective_window,
                &policy_config,
            )
            .await
            .map_err(CompactionError::to_core_error)?;
        let transcript = render_fact_transcript(facts, epoch);
        let recent_turns = extract_recent_user_turns(facts, epoch, plan.retain_user_turns);
        let mut anchors = render_compaction_anchors(epoch, req);
        if !anchors.is_empty() {
            anchors.push('\n');
        }
        if transcript.trim().is_empty() && recent_turns.is_empty() && anchors.trim().is_empty() {
            return Ok(None);
        }
        let compaction_input = CompactionInput {
            trigger: CompactionTrigger::AutoWindow,
            prefix_request: req.clone(),
            source_thread_id: epoch.thread_id.to_string(),
            source_epoch_id: epoch.epoch_id.to_string(),
            source_seq_start: epoch.start_seq,
            source_seq_end: epoch.end_seq.unwrap_or_else(|| {
                facts
                    .iter()
                    .filter(|fact| {
                        fact.thread_seq >= epoch.start_seq
                            && epoch.end_seq.is_none_or(|end| fact.thread_seq <= end)
                    })
                    .map(|fact| fact.thread_seq)
                    .max()
                    .unwrap_or(epoch.start_seq)
            }),
            instructions: None,
            anchors_markdown: anchors,
            recent_turns,
            context_window_tokens: effective_window,
        };
        let compaction = self
            .compaction_runtime
            .compact(compaction_input, &plan, cancel)
            .await
            .map_err(CompactionError::to_core_error)?;
        let handoff_text = compaction.handoff_text.clone();

        let snapshot = build_context_delta_snapshot(facts, epoch);
        let mut extensions = epoch.rollup.extensions.clone();
        if snapshot.is_empty() {
            extensions.remove(CONTEXT_DELTA_SNAPSHOT_KEY);
        } else {
            extensions.insert(
                CONTEXT_DELTA_SNAPSHOT_KEY.into(),
                serde_json::Value::Array(snapshot),
            );
        }
        let tokens_after = compaction.tokens_after_estimate;
        if has_new_user_input && tokens_after >= threshold.saturating_mul(85) / 100 {
            // ~keep 压缩后仍逼近阈值时同样计入连续压缩，阻断「压缩 → 重读 → 再爆窗」自诱循环。
            streak_count = streak_count.saturating_add(1);
            if streak_count >= policy.max_consecutive_compactions {
                tracing::warn!(
                    epoch_id = %epoch.epoch_id,
                    model_id = %epoch.model_id,
                    streak = streak_count,
                    max = policy.max_consecutive_compactions,
                    "compaction streak cap reached after insufficient reduction"
                );
                return Ok(None);
            }
        }
        extensions.insert(
            COMPACTION_STREAK_KEY.into(),
            serde_json::json!({
                "count": streak_count,
                "last_user_seq": latest_user_seq.max(previous_last_user_seq),
            }),
        );
        extensions.insert(
            crate::compaction::COMPACTION_METADATA_KEY.into(),
            crate::compaction::compaction_metadata(&compaction, None, &req.fingerprint.model_id),
        );

        // ~keep 稀疏继承 Rollup：只保留 goal、仍为 Valid 的验证证据与扩展段，绝不造重型工作记忆提取器。
        let next_rollup = EpochRollup {
            goal: epoch.rollup.goal.clone(),
            verifications: epoch
                .rollup
                .verifications
                .iter()
                .filter(|v| matches!(v.status, VerificationStatus::Valid))
                .cloned()
                .collect(),
            extensions,
            ..Default::default()
        };

        Ok(Some(WindowCompactionPlan {
            strategy: CompactionStrategy::SummaryAndRehydrate,
            handoff_text,
            next_rollup,
            tokens_before: compaction.tokens_before_estimate,
            tokens_after: compaction.tokens_after_estimate,
            compaction_audit: Some(compaction.audit),
        }))
    }
}

fn render_compaction_anchors(epoch: &ContextEpochProjection, req: &LlmRequest) -> String {
    let mut parts = Vec::new();
    if !epoch.rollup.goal.is_empty() {
        parts.push(format!("- Goal: {}", epoch.rollup.goal));
    }
    for verification in &epoch.rollup.verifications {
        if matches!(verification.status, VerificationStatus::Valid) {
            parts.push(format!(
                "- Valid verification [{}]: {}",
                verification.command_or_source, verification.summary
            ));
        }
    }
    if let Some(snapshot) = epoch.rollup.extensions.get(CONTEXT_DELTA_SNAPSHOT_KEY) {
        let rendered = render_context_delta_snapshot(snapshot);
        if !rendered.trim().is_empty() {
            parts.push(format!("- Surviving context deltas:\n{rendered}"));
        }
    }
    if parts.is_empty() {
        // ~keep 保留请求中的系统块作为工作区上下文线索，但不把工具清单当作事实摘要。
        for block in &req.system_blocks {
            if !block.trim().is_empty() {
                parts.push(format!(
                    "- Request system context:\n{}",
                    preview_compact(block, 1024)
                ));
            }
        }
    }
    parts.join("\n")
}

fn read_compaction_streak(extensions: &BTreeMap<String, serde_json::Value>) -> (u32, u64) {
    let Some(value) = extensions.get(COMPACTION_STREAK_KEY) else {
        return (0, 0);
    };
    let count = value
        .get("count")
        .and_then(|value| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0);
    let last_user_seq = value
        .get("last_user_seq")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    (count, last_user_seq)
}
