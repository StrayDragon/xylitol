//! 显式纪元交接：确定性工作区锚点采集、摘要生成与 `[[ContextEpoch]]` 原子切换辅助。

use std::process::Stdio;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_core::CoreEngine;
use xylitol_providers::{
    COMPACTION_AUDIT_CAS_KEY, COMPACTION_METADATA_KEY, CONTEXT_DELTA_SNAPSHOT_KEY, CompactionAudit,
    CompactionError, CompactionInput, CompactionPolicyConfig, CompactionTrigger,
    SUMMARY_PREVIEW_MAX_CHARS, SharedCompactionRuntime, build_context_delta_snapshot,
    compaction_metadata, estimate_facts_tokens as estimate_facts,
    estimate_text_tokens as estimate_text, extract_recent_user_turns,
    render_compacted_rehydration_context,
};
use xylitol_sdk::{
    CompactionStrategy, ContextEpochProjection, CoreError, CorrelationId, EpochRollup, Fact,
    FactEnvelope, LlmRequest, PayloadOrCas, ThreadId, TokenUsage, VerificationStatus,
};

/// Git 锚点子进程的硬超时。
const GIT_ANCHOR_TIMEOUT: Duration = Duration::from_secs(3);
/// 近期对话摘录字符上限。
const TRANSCRIPT_EXCERPT_MAX_CHARS: usize = 4_000;

/// 确定性工作区锚点（不依赖 LLM，可在无模型/缺 Key 时独立成立）。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceAnchors {
    pub branch: Option<String>,
    pub diff_stat: Option<String>,
    pub modified_files: Vec<String>,
    pub valid_verifications: Vec<String>,
    pub context_delta_snapshot: Vec<serde_json::Value>,
}

/// 显式交接产物：交接正文、新 `[[EpochRollup]]` 与令牌估算。
#[derive(Debug, Clone)]
pub struct ExplicitHandoff {
    pub handoff_text: String,
    pub next_rollup: EpochRollup,
    pub tokens_before: u64,
    pub tokens_after: u64,
    pub ratio: f64,
    pub retained_user_turns: usize,
    pub approx: bool,
    pub usage: TokenUsage,
    pub summary_text: String,
    pub summary_truncated: bool,
    pub audit: Option<CompactionAudit>,
    pub policy_id: Option<String>,
    pub policy_version: Option<String>,
    pub prefix_hash: Option<String>,
}

/// 采集确定性工作区锚点（无本纪元事实时仅继承已有快照基线）。
pub async fn collect_workspace_anchors(
    project_root: &std::path::Path,
    active_epoch: Option<&ContextEpochProjection>,
) -> WorkspaceAnchors {
    collect_workspace_anchors_with_facts(project_root, active_epoch, &[]).await
}

/// 采集工作区锚点并叠加本纪元存活 `context.delta` 基线。
pub async fn collect_workspace_anchors_with_facts(
    project_root: &std::path::Path,
    active_epoch: Option<&ContextEpochProjection>,
    epoch_facts: &[FactEnvelope],
) -> WorkspaceAnchors {
    let branch = run_git(project_root, &["rev-parse", "--abbrev-ref", "HEAD"]).await;
    let diff_stat = run_git(project_root, &["diff", "--stat"]).await;
    let modified_files = run_git(project_root, &["status", "--porcelain"])
        .await
        .map(|raw| parse_porcelain_paths(&raw))
        .unwrap_or_default();
    let valid_verifications = active_epoch
        .map(|epoch| {
            epoch
                .rollup
                .verifications
                .iter()
                .filter(|evidence| matches!(evidence.status, VerificationStatus::Valid))
                .map(|evidence| {
                    format!(
                        "[valid] {}: {}",
                        evidence.command_or_source, evidence.summary
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let context_delta_snapshot = active_epoch
        .map(|epoch| build_context_delta_snapshot(epoch_facts, epoch))
        .unwrap_or_default();
    WorkspaceAnchors {
        branch,
        diff_stat,
        modified_files,
        valid_verifications,
        context_delta_snapshot,
    }
}

async fn run_git(project_root: &std::path::Path, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-C")
        .arg(project_root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    match tokio::time::timeout(GIT_ANCHOR_TIMEOUT, command.output()).await {
        Ok(Ok(output)) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            Some(text)
        }
        _ => None,
    }
}

fn parse_porcelain_paths(raw: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in raw.lines() {
        if line.len() < 4 {
            continue;
        }
        let path = line[3..].trim();
        let path = path.rsplit(" -> ").next().unwrap_or(path);
        if !path.is_empty() {
            paths.push(path.to_owned());
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

/// 将事实窗口压成近期对话摘录（仅内联文本，CAS 外置载荷跳过）。
pub fn transcript_excerpt(facts: &[FactEnvelope], max_chars: usize) -> String {
    let mut lines = Vec::new();
    for fact in facts {
        match &fact.payload {
            Fact::UserInputAccepted { content, .. } => {
                if let Some(text) = inline_text(content) {
                    lines.push(format!("user: {}", single_line(text)));
                }
            }
            Fact::LlmCallCommitted {
                assistant_text,
                tool_calls,
                ..
            } => {
                if let Some(text) = inline_text(assistant_text) {
                    let text = single_line(text);
                    if !text.is_empty() {
                        lines.push(format!("assistant: {text}"));
                    }
                }
                if !tool_calls.is_empty() {
                    let names: Vec<&str> = tool_calls
                        .iter()
                        .map(|call| call.wire_name.as_str())
                        .collect();
                    lines.push(format!("tool_calls: {}", names.join(", ")));
                }
            }
            _ => {}
        }
    }
    let joined = lines.join("\n");
    truncate_tail(&joined, max_chars)
}

fn inline_text(payload: &PayloadOrCas) -> Option<&str> {
    match payload {
        PayloadOrCas::Inline { text } => Some(text.as_str()),
        PayloadOrCas::Cas(_) => None,
    }
}

fn single_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ").trim().to_owned()
}

fn truncate_tail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let skip = count - max_chars;
    let tail: String = text.chars().skip(skip).collect();
    format!("...{tail}")
}

/// 粗略令牌估算统一委托压缩策略模块，界面明确标注为近似值。
pub fn estimate_text_tokens(text: &str) -> u64 {
    estimate_text(text)
}

/// 估算事实窗口的令牌量（规范化 JSON 字符数 / 4）。
pub fn estimate_facts_tokens(facts: &[FactEnvelope]) -> u64 {
    estimate_facts(facts)
}

fn render_anchors(anchors: &WorkspaceAnchors) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "- git branch: {}\n",
        anchors.branch.as_deref().unwrap_or("(unavailable)")
    ));
    match &anchors.diff_stat {
        Some(stat) if !stat.is_empty() => {
            out.push_str("- git diff --stat:\n");
            for line in stat.lines() {
                out.push_str(&format!("  {line}\n"));
            }
        }
        _ => out.push_str("- git diff --stat: (clean or unavailable)\n"),
    }
    if anchors.modified_files.is_empty() {
        out.push_str("- modified files: (none)\n");
    } else {
        out.push_str("- modified files:\n");
        for path in &anchors.modified_files {
            out.push_str(&format!("  - {path}\n"));
        }
    }
    if anchors.valid_verifications.is_empty() {
        out.push_str("- valid verifications: (none)\n");
    } else {
        out.push_str("- valid verifications:\n");
        for evidence in &anchors.valid_verifications {
            out.push_str(&format!("  - {evidence}\n"));
        }
    }
    if !anchors.context_delta_snapshot.is_empty() {
        out.push_str(&format!(
            "- surviving context deltas: {}\n",
            anchors.context_delta_snapshot.len()
        ));
    }
    out
}

fn next_rollup_from_epoch(
    anchors: &WorkspaceAnchors,
    active_epoch: Option<&ContextEpochProjection>,
) -> EpochRollup {
    let mut rollup = active_epoch
        .map(|epoch| epoch.rollup.clone())
        .unwrap_or_default();
    rollup
        .verifications
        .retain(|evidence| matches!(evidence.status, VerificationStatus::Valid));
    if !anchors.context_delta_snapshot.is_empty() {
        rollup.extensions.insert(
            CONTEXT_DELTA_SNAPSHOT_KEY.into(),
            serde_json::json!(anchors.context_delta_snapshot),
        );
    }
    rollup
}

/// 自动窗口守卫、手动 `/compact` 与模型切换交接共用的摘要入口。
///
/// 摘要失败沿用当前纪元并返回可重试错误；成功后将完整交接正文、最近 3 个用户轮次与
/// 不可变工作区锚点写入 CAS，再由 `execute_explicit_handoff` 原子切换纪元。
#[allow(clippy::too_many_arguments)]
pub async fn build_compaction_handoff(
    runtime: &SharedCompactionRuntime,
    trigger: CompactionTrigger,
    prefix_request: LlmRequest,
    policy_config: &CompactionPolicyConfig,
    metadata_model_id: &str,
    active_epoch: &ContextEpochProjection,
    facts: &[FactEnvelope],
    anchors: &WorkspaceAnchors,
    instructions: Option<&str>,
    context_window_tokens: u64,
    cancel: CancellationToken,
) -> Result<ExplicitHandoff, CompactionError> {
    let source_model_id = prefix_request.fingerprint.model_id.clone();
    let plan = runtime
        .plan(
            trigger,
            &source_model_id,
            context_window_tokens,
            policy_config,
        )
        .await?;
    let recent_turns = extract_recent_user_turns(facts, active_epoch, plan.retain_user_turns);
    let mut next_rollup = next_rollup_from_epoch(anchors, Some(active_epoch));
    let next_rehydration_markdown = render_compacted_rehydration_context(&next_rollup);
    let input = CompactionInput {
        trigger,
        prefix_request,
        source_thread_id: active_epoch.thread_id.to_string(),
        source_epoch_id: active_epoch.epoch_id.to_string(),
        source_seq_start: active_epoch.start_seq,
        source_seq_end: active_epoch.end_seq.unwrap_or_else(|| {
            facts
                .iter()
                .filter(|fact| {
                    fact.thread_seq >= active_epoch.start_seq
                        && active_epoch
                            .end_seq
                            .is_none_or(|end| fact.thread_seq <= end)
                })
                .map(|fact| fact.thread_seq)
                .max()
                .unwrap_or(active_epoch.start_seq)
        }),
        instructions: instructions.map(ToOwned::to_owned),
        anchors_markdown: render_anchors(anchors),
        next_rehydration_markdown,
        recent_turns,
        context_window_tokens,
    };
    let compaction = runtime.compact(input, &plan, cancel).await?;
    let metadata = compaction_metadata(&compaction, None, metadata_model_id);
    next_rollup
        .extensions
        .insert(COMPACTION_METADATA_KEY.into(), metadata);
    let summary_truncated = compaction.summary_text.chars().count() > SUMMARY_PREVIEW_MAX_CHARS;
    Ok(ExplicitHandoff {
        handoff_text: compaction.handoff_text,
        next_rollup,
        tokens_before: compaction.tokens_before_estimate,
        tokens_after: compaction.tokens_after_estimate,
        ratio: compaction.ratio,
        retained_user_turns: compaction.retained_user_turns,
        approx: true,
        usage: compaction.usage,
        summary_text: compaction.summary_text,
        summary_truncated,
        policy_id: Some(compaction.audit.plugin_id.clone()),
        policy_version: Some(compaction.audit.plugin_version.clone()),
        prefix_hash: Some(compaction.audit.prefix_hash.clone()),
        audit: Some(compaction.audit),
    })
}

/// 分叉交接：确定性回水父线程交接正文与 `[[EpochRollup]]`。
pub fn build_fork_handoff(
    parent_thread_id: &ThreadId,
    fork_at_seq: u64,
    anchors: &WorkspaceAnchors,
    transcript_excerpt: &str,
    active_epoch: Option<&ContextEpochProjection>,
    tokens_before: u64,
) -> ExplicitHandoff {
    let mut text = String::from("# Fork Handoff\n\n");
    text.push_str(&format!(
        "Forked from thread `{parent_thread_id}` at sequence `{fork_at_seq}`.\n\n"
    ));
    text.push_str("## Recent Transcript\n");
    if transcript_excerpt.trim().is_empty() {
        text.push_str("(no transcript excerpt available)\n\n");
    } else {
        text.push_str(transcript_excerpt.trim());
        text.push_str("\n\n");
    }
    text.push_str("## Workspace Anchors\n");
    text.push_str(&render_anchors(anchors));
    let tokens_after = estimate_text_tokens(&text);
    ExplicitHandoff {
        handoff_text: text,
        next_rollup: next_rollup_from_epoch(anchors, active_epoch),
        tokens_before,
        tokens_after,
        ratio: 0.0,
        retained_user_turns: 0,
        approx: false,
        usage: TokenUsage::default(),
        summary_text: String::new(),
        summary_truncated: false,
        policy_id: None,
        policy_version: None,
        prefix_hash: None,
        audit: None,
    }
}

/// 原子终结旧纪元并以干净 `start_seq = open_seq` 开启新纪元。
pub async fn execute_explicit_handoff(
    engine: &std::sync::Arc<CoreEngine>,
    thread_id: &ThreadId,
    mut handoff: ExplicitHandoff,
) -> Result<ContextEpochProjection, CoreError> {
    if let Some(audit) = handoff.audit {
        let bytes = serde_json::to_vec(&audit).map_err(|error| {
            CoreError::InvalidOperation(format!("serialize compaction audit: {error}"))
        })?;
        let audit_ref = engine.cas().put_bytes(&bytes, "application/json").await?;
        handoff.next_rollup.extensions.insert(
            COMPACTION_AUDIT_CAS_KEY.into(),
            serde_json::json!(audit_ref.blake3),
        );
        if let Some(serde_json::Value::Object(metadata)) = handoff
            .next_rollup
            .extensions
            .get_mut(COMPACTION_METADATA_KEY)
        {
            metadata.insert("audit_cas_ref".into(), serde_json::json!(audit_ref.blake3));
        }
    }
    let correlation_id = CorrelationId::from(format!("corr_{}", Uuid::now_v7()));
    engine
        .compact_active_epoch(
            thread_id,
            &correlation_id,
            CompactionStrategy::SummaryAndRehydrate,
            &handoff.handoff_text,
            handoff.next_rollup,
            handoff.tokens_before,
            handoff.tokens_after,
        )
        .await
}

/// 将近期事实窗口压成对话摘录（自动应用字符上限）。
pub fn recent_transcript(facts: &[FactEnvelope]) -> String {
    transcript_excerpt(facts, TRANSCRIPT_EXCERPT_MAX_CHARS)
}
