//! `[[ContextEpoch]]` 纯函数投影器（20 行防 HTTP 400 折叠 + OT2 窗口压力守卫，10 分钟可删）。

use crate::catalog::ModelCatalog;
use crate::config::{
    GovernanceConfig, configured_context_window, configured_governance,
    configured_max_output_tokens, configured_provider_options, configured_system_preamble,
    configured_window_policy,
};
use crate::governance::apply_effort_escalation;
use async_trait::async_trait;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::*;

/// 20 行核心纯函数投影：仅保留「纪元内已提出且闭合、且 `wire_name` 仍在当前工具集」的原生工具配对，
/// 其余历史调用与孤儿调用一律折叠为只读文本历史块，确保跨模型切换永不触发上游 HTTP 400。
pub fn project_messages_lossless(
    facts: &[FactEnvelope],
    epoch: &ContextEpochProjection,
    active_tools: &BTreeSet<&str>,
    clear_before_seq: u64,
) -> Vec<ProviderMessage> {
    let in_epoch = |f: &FactEnvelope| {
        f.thread_seq >= epoch.start_seq && epoch.end_seq.is_none_or(|end| f.thread_seq <= end)
    };
    let treeshake_before = treeshake_before_seq(facts, epoch);

    let mut proposed: BTreeSet<&ToolCallId> = BTreeSet::new();
    let mut closed: BTreeSet<&ToolCallId> = BTreeSet::new();
    for f in facts.iter().filter(|f| in_epoch(f)) {
        match &f.payload {
            Fact::LlmCallCommitted { tool_calls, .. } => {
                for tc in tool_calls {
                    if active_tools.contains(tc.wire_name.as_str()) {
                        proposed.insert(&tc.tool_call_id);
                    }
                }
            }
            Fact::ToolCallCompleted {
                tool_call_id,
                wire_name,
                ..
            }
            | Fact::ToolCallAborted {
                tool_call_id,
                wire_name,
                ..
            } if active_tools.contains(wire_name.as_str()) => {
                closed.insert(tool_call_id);
            }
            _ => {}
        }
    }
    let live_ids: BTreeSet<&ToolCallId> = proposed.intersection(&closed).copied().collect();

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
            Fact::UserInputAccepted { content, .. } => out.push(ProviderMessage::User {
                content: content.text_or_preview().to_owned(),
            }),
            Fact::LlmCallCommitted {
                assistant_text,
                tool_calls,
                ..
            } => {
                let (live, folded): (Vec<_>, Vec<_>) = tool_calls
                    .iter()
                    .partition(|tc| live_ids.contains(&tc.tool_call_id));
                let mut text = assistant_text.text_or_preview().to_owned();
                for tc in folded {
                    text.push_str(&format!(
                        "\n[historical_tool_call {} args={}]",
                        tc.wire_name,
                        preview_compact(tc.arguments.text_or_preview(), 512)
                    ));
                }
                if !text.is_empty() || !live.is_empty() {
                    out.push(ProviderMessage::Assistant {
                        content: text,
                        tool_calls: live.into_iter().map(to_provider_tc).collect(),
                    });
                }
            }
            Fact::ToolCallCompleted {
                tool_call_id,
                wire_name,
                is_error,
                output,
                ..
            } => {
                let body = render_tool_body(output, f.thread_seq < clear_before_seq);
                if live_ids.contains(tool_call_id) {
                    out.push(ProviderMessage::ToolResult {
                        tool_call_id: tool_call_id.clone(),
                        wire_name: wire_name.clone(),
                        is_error: *is_error,
                        content: body,
                    });
                } else {
                    out.push(ProviderMessage::ReadOnlyHistoricalFact {
                        label: format!("historical_tool_result:{wire_name}"),
                        body,
                    });
                }
            }
            Fact::ToolCallAborted {
                tool_call_id,
                wire_name,
                reason,
                partial_output,
                ..
            } => {
                let body = format!(
                    "aborted({reason:?}): {}",
                    partial_output
                        .as_ref()
                        .map_or("", PayloadOrCas::text_or_preview)
                );
                if live_ids.contains(tool_call_id) {
                    out.push(ProviderMessage::ToolResult {
                        tool_call_id: tool_call_id.clone(),
                        wire_name: wire_name.clone(),
                        is_error: true,
                        content: body,
                    });
                } else {
                    out.push(ProviderMessage::ReadOnlyHistoricalFact {
                        label: format!("historical_tool_aborted:{wire_name}"),
                        body,
                    });
                }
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
    for s in &req.system_blocks {
        chars += s.chars().count();
    }
    for m in &req.messages {
        match m {
            ProviderMessage::User { content } => chars += content.chars().count(),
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
    (chars as u64).div_ceil(3)
}

/// 完整纯函数 `[[ContextEpoch]]` 投影器（实现 `ContextProjector`）。
pub struct EpochProjector {
    cas: Arc<dyn CasStore>,
    catalog: Arc<ModelCatalog>,
}

impl EpochProjector {
    /// 构造投影器。
    pub fn new(cas: Arc<dyn CasStore>, catalog: Arc<ModelCatalog>) -> Self {
        Self { cas, catalog }
    }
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
        };

        let governance = configured_governance(config)
            .map_err(|err| CoreError::InvalidOperation(err.to_string()))?;
        if let Some(effort) = governance.effort_escalator.as_ref() {
            apply_effort_escalation(effort, facts, &mut req.provider_options);
        }
        if governance != GovernanceConfig::default() {
            let xylitol = req
                .provider_options
                .entry("xylitol".into())
                .or_insert_with(|| serde_json::json!({}));
            if !xylitol.is_object() {
                *xylitol = serde_json::json!({});
            }
            xylitol
                .as_object_mut()
                .expect("xylitol provider options object")
                .insert(
                    "governance".into(),
                    serde_json::to_value(&governance).expect("governance serializable"),
                );
        }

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
                    });
                }
                req.messages = cleared;
            }
        }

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

/// 压缩快照的总序列化字节上限。
pub const CONTEXT_DELTA_SNAPSHOT_MAX_BYTES: usize = 8 * 1024;

/// 对单个纪元内全部 `context.delta` 按 key 执行 Treeshake，返回按 key 排序且总长不超上限的存活基线。
pub fn build_context_delta_snapshot(
    facts: &[FactEnvelope],
    epoch: &ContextEpochProjection,
) -> Vec<serde_json::Value> {
    let mut latest: BTreeMap<String, (u64, String, bool)> = BTreeMap::new();
    for fact in facts.iter().filter(|fact| {
        fact.thread_seq >= epoch.start_seq && epoch.end_seq.is_none_or(|end| fact.thread_seq <= end)
    }) {
        if let Fact::ExtensionFact {
            namespace, data, ..
        } = &fact.payload
            && namespace == "context.delta"
            && let Some(key) = context_delta_key(data)
        {
            let remove = context_delta_action(data) == "remove";
            let rendered = if remove {
                String::new()
            } else {
                render_context_delta(data)
            };
            let replace = latest
                .get(key)
                .is_none_or(|(seq, _, _)| fact.thread_seq >= *seq);
            if replace {
                latest.insert(key.to_owned(), (fact.thread_seq, rendered, remove));
            }
        }
    }

    let mut entries: Vec<serde_json::Value> = Vec::new();
    for (key, (_, rendered, remove)) in latest {
        if remove {
            continue;
        }
        let Some(fitted) = fit_snapshot_entry(&entries, &key, &rendered) else {
            continue;
        };
        entries.push(serde_json::json!({
            "key": key,
            "rendered_text": fitted,
        }));
    }
    entries
}

fn fit_snapshot_entry(entries: &[serde_json::Value], key: &str, rendered: &str) -> Option<String> {
    if snapshot_entry_fits(entries, key, rendered) {
        return Some(rendered.to_owned());
    }
    if !snapshot_entry_fits(entries, key, "") {
        return None;
    }
    let chars: Vec<char> = rendered.chars().collect();
    let mut low = 0usize;
    let mut high = chars.len();
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        let prefix: String = chars[..mid].iter().collect();
        if snapshot_entry_fits(entries, key, &prefix) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    Some(chars[..low].iter().collect())
}

fn snapshot_entry_fits(entries: &[serde_json::Value], key: &str, rendered: &str) -> bool {
    let mut candidate = entries.to_vec();
    candidate.push(serde_json::json!({
        "key": key,
        "rendered_text": rendered,
    }));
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
    summarizer: Arc<dyn ModelProvider>,
    catalog: Arc<ModelCatalog>,
}

impl DefaultWindowGuard {
    /// 构造默认窗口压力守卫。
    pub fn new(summarizer: Arc<dyn ModelProvider>, catalog: Arc<ModelCatalog>) -> Self {
        Self {
            summarizer,
            catalog,
        }
    }

    /// 评估是否触发 Stage B 摘要压缩与稀疏 `[[EpochRollup]]` 回水。
    pub async fn evaluate_and_compact(
        &self,
        thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
        config: &HarnessConfigSnapshot,
        req: &LlmRequest,
        cancel: CancellationToken,
    ) -> Result<Option<WindowCompactionPlan>, CoreError> {
        self.evaluate_and_compact_with_facts(&[], thread, epoch, config, req, cancel)
            .await
    }

    /// 携带当前纪元事实评估压缩，并把存活 `context.delta` 基线沉淀进 `next_rollup.extensions`。
    pub async fn evaluate_and_compact_with_facts(
        &self,
        facts: &[FactEnvelope],
        _thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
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
        let threshold = ((effective_window as f64) * ratio) as u64;
        let tokens_before = estimate_request_tokens(req);
        if tokens_before < threshold {
            return Ok(None);
        }

        let transcript = render_compact_transcript(req);
        let summary_req = LlmRequest {
            fingerprint: req.fingerprint.clone(),
            system_blocks: vec![
                "Summarize the conversation concisely in Markdown for seamless continuation. Preserve exact file paths, decisions, and pending work.".into(),
            ],
            messages: vec![ProviderMessage::User {
                content: transcript,
            }],
            tools: vec![],
            max_output_tokens: Some(1024),
            temperature: Some(0.0),
            provider_options: Default::default(),
        };

        let (tx, _rx) = mpsc::channel(16);
        let handoff_text = match self.summarizer.complete(summary_req, tx, cancel).await {
            Ok(resp) if !resp.assistant_text.trim().is_empty() => resp.assistant_text,
            Err(ProviderError::Cancelled) => return Err(ProviderError::Cancelled.into()),
            _ => preview_compact(&render_compact_transcript(req), 2048),
        };

        let snapshot = build_context_delta_snapshot(facts, epoch);
        let mut extensions = epoch.rollup.extensions.clone();
        if !snapshot.is_empty() {
            extensions.insert(
                CONTEXT_DELTA_SNAPSHOT_KEY.into(),
                serde_json::Value::Array(snapshot),
            );
        }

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
        let tokens_after = (handoff_text.chars().count() as u64).div_ceil(3);

        Ok(Some(WindowCompactionPlan {
            strategy: CompactionStrategy::SummaryAndRehydrate,
            handoff_text,
            next_rollup,
            tokens_before,
            tokens_after,
        }))
    }
}

fn render_compact_transcript(req: &LlmRequest) -> String {
    let mut lines = Vec::new();
    for m in &req.messages {
        match m {
            ProviderMessage::User { content } => lines.push(format!("USER: {content}")),
            ProviderMessage::Assistant { content, .. } => {
                lines.push(format!("ASSISTANT: {content}"))
            }
            ProviderMessage::ToolResult {
                wire_name, content, ..
            } => lines.push(format!(
                "TOOL({wire_name}): {}",
                preview_compact(content, 512)
            )),
            ProviderMessage::ReadOnlyHistoricalFact { label, body } => {
                lines.push(format!("FACT({label}): {}", preview_compact(body, 512)));
            }
        }
    }
    lines.join("\n")
}
