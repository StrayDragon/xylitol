//! 文件漂移传感器：追踪当前纪元碰过的文件，两级 stat → blake3 短路并产出最小 unified diff。

use crate::assembly::HostError;
use crate::sensors::envelope::{
    ContextDeltaEnvelope, ContextSensor, DeltaAction, SensorContext, previous_context_delta,
    snapshot_entries_with_prefix,
};
use async_trait::async_trait;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use xylitol_sdk::{CasRef, Fact, FactEnvelope, ThreadId, ToolCallId, utf8_preview};

/// 文件漂移传感器阈值配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDriftConfig {
    pub max_read_bytes: usize,
    pub max_diff_bytes: usize,
    pub max_turn_bytes: usize,
}

impl Default for FileDriftConfig {
    fn default() -> Self {
        Self {
            max_read_bytes: 4 * 1024 * 1024,
            max_diff_bytes: 2 * 1024,
            max_turn_bytes: 8 * 1024,
        }
    }
}

#[derive(Debug, Clone)]
struct TrackedFile {
    baseline_cas_ref: Option<CasRef>,
    baseline_bytes: Option<Vec<u8>>,
    stat_mtime_ns: i128,
    stat_len: u64,
    content_hash: String,
    initialized: bool,
}

impl TrackedFile {
    fn uninitialized() -> Self {
        Self {
            baseline_cas_ref: None,
            baseline_bytes: None,
            stat_mtime_ns: 0,
            stat_len: 0,
            content_hash: String::new(),
            initialized: false,
        }
    }
}

/// 文件漂移传感器（只做按需只读采样，零后台 FS watcher）。
#[derive(Debug)]
pub struct FileDriftSensor {
    config: FileDriftConfig,
    touched: Mutex<HashMap<ThreadId, BTreeMap<PathBuf, TrackedFile>>>,
}

impl Default for FileDriftSensor {
    fn default() -> Self {
        Self::with_config(FileDriftConfig::default())
    }
}

impl FileDriftSensor {
    /// 构造默认阈值文件漂移传感器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 以显式配置构造文件漂移传感器。
    pub fn with_config(config: FileDriftConfig) -> Self {
        Self {
            config,
            touched: Mutex::new(HashMap::new()),
        }
    }

    /// 供未来工具层在读写后直接喂入文件基线，下一轮采样即可检测外部漂移。
    #[allow(clippy::too_many_arguments)]
    pub fn record_touched_file(
        &self,
        thread_id: &ThreadId,
        rel_path: PathBuf,
        baseline_cas_ref: Option<CasRef>,
        stat_mtime_ns: i128,
        stat_len: u64,
        content_hash: String,
    ) {
        let mut all = self.touched.lock().expect("file_drift touched poisoned");
        all.entry(thread_id.clone()).or_default().insert(
            rel_path,
            TrackedFile {
                baseline_cas_ref,
                baseline_bytes: None,
                stat_mtime_ns,
                stat_len,
                content_hash,
                initialized: true,
            },
        );
    }
}

#[async_trait]
impl ContextSensor for FileDriftSensor {
    fn id(&self) -> &str {
        "file_drift"
    }

    async fn sample(
        &self,
        ctx: &SensorContext<'_>,
    ) -> Result<Vec<ContextDeltaEnvelope>, HostError> {
        let fact_paths = collect_touched_paths(ctx.epoch_facts, ctx.effective_project_root);
        let persisted_paths = collect_persisted_file_paths(ctx.epoch_facts, ctx.active_epoch);
        let entries = {
            let mut all = self.touched.lock().expect("file_drift touched poisoned");
            let thread_map = all.entry(ctx.thread.thread_id.clone()).or_default();
            for path in fact_paths.iter().chain(persisted_paths.iter()) {
                thread_map
                    .entry(path.clone())
                    .or_insert_with(TrackedFile::uninitialized);
            }
            thread_map
                .iter()
                .map(|(path, state)| (path.clone(), state.clone()))
                .collect::<Vec<_>>()
        };

        let mut used_turn_bytes = 0usize;
        let mut envelopes = Vec::new();
        let mut updates: Vec<(PathBuf, Option<TrackedFile>)> = Vec::new();
        for (rel_path, mut state) in entries {
            let rel_str = rel_path.to_string_lossy().replace('\\', "/");
            let key = format!("file:{rel_str}");
            let full_path = ctx.effective_project_root.join(&rel_path);
            let previous = previous_context_delta(ctx.epoch_facts, ctx.active_epoch, &key);
            let prior_removed = previous
                .as_ref()
                .is_some_and(|data| data.get("action").and_then(|v| v.as_str()) == Some("remove"));
            let prior_active = previous.is_some() && !prior_removed;
            let metadata = match fs::metadata(&full_path) {
                Ok(metadata) => metadata,
                Err(_) => {
                    if !state.initialized && !prior_active {
                        updates.push((rel_path, None));
                        continue;
                    }
                    let rendered = format!("File '{rel_str}' was deleted externally.");
                    let summary = format!("File '{rel_str}' deleted (turn budget truncated).");
                    let Some(rendered) = fit_turn_budget(
                        &mut used_turn_bytes,
                        rendered,
                        summary,
                        self.config.max_turn_bytes,
                    ) else {
                        continue;
                    };
                    let content_hash = blake3::hash(rendered.as_bytes()).to_hex().to_string();
                    envelopes.push(ContextDeltaEnvelope {
                        key,
                        action: DeltaAction::Remove,
                        content_hash,
                        rendered_text: rendered,
                        meta: Some(serde_json::json!({
                            "path": rel_str,
                        })),
                    });
                    updates.push((rel_path, None));
                    continue;
                }
            };
            let stat_len = metadata.len();
            let stat_mtime_ns = metadata
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos() as i128)
                .unwrap_or(0);
            if state.initialized
                && state.stat_len == stat_len
                && state.stat_mtime_ns == stat_mtime_ns
            {
                continue;
            }

            let oversized = stat_len > self.config.max_read_bytes as u64;
            let (bytes, content_hash) = if oversized {
                let mut file = match fs::File::open(&full_path) {
                    Ok(file) => file,
                    Err(_) => continue,
                };
                let mut prefix = Vec::new();
                if file
                    .by_ref()
                    .take(self.config.max_read_bytes as u64)
                    .read_to_end(&mut prefix)
                    .is_err()
                {
                    continue;
                }
                let mut hasher = blake3::Hasher::new();
                hasher.update(&prefix);
                hasher.update(&stat_len.to_le_bytes());
                (None, hasher.finalize().to_hex().to_string())
            } else {
                let bytes = match fs::read(&full_path) {
                    Ok(bytes) => bytes,
                    Err(_) => continue,
                };
                let hash = blake3::hash(&bytes).to_hex().to_string();
                (Some(bytes), hash)
            };

            if !state.initialized {
                let previous_active_hash = previous
                    .as_ref()
                    .filter(|_| prior_active)
                    .and_then(|data| data.get("content_hash"))
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned);
                if let Some(previous_hash) = previous_active_hash {
                    if previous_hash == content_hash {
                        state.initialized = true;
                        state.baseline_cas_ref = None;
                        state.baseline_bytes = bytes;
                        state.stat_mtime_ns = stat_mtime_ns;
                        state.stat_len = stat_len;
                        state.content_hash = content_hash;
                        updates.push((rel_path, Some(state)));
                        continue;
                    }
                    let action = DeltaAction::Supersede;
                    if oversized {
                        let rendered = format!(
                            "File '{rel_str}' changed ({stat_len} bytes exceeds the {}-byte read limit; diff omitted).",
                            self.config.max_read_bytes
                        );
                        let summary =
                            format!("File '{rel_str}' changed (oversized, turn budget truncated).");
                        let Some(rendered) = fit_turn_budget(
                            &mut used_turn_bytes,
                            rendered,
                            summary,
                            self.config.max_turn_bytes,
                        ) else {
                            continue;
                        };
                        envelopes.push(ContextDeltaEnvelope {
                            key,
                            action,
                            content_hash: content_hash.clone(),
                            rendered_text: rendered,
                            meta: Some(serde_json::json!({
                                "path": rel_str,
                                "oversized": true,
                                "restored_from_ledger": true,
                            })),
                        });
                        state.initialized = true;
                        state.baseline_cas_ref = None;
                        state.baseline_bytes = None;
                        state.stat_mtime_ns = stat_mtime_ns;
                        state.stat_len = stat_len;
                        state.content_hash = content_hash;
                        updates.push((rel_path, Some(state)));
                        continue;
                    }
                    let current_bytes = bytes.expect("non-oversized path reads full bytes");
                    let baseline_bytes = if previous_hash.is_empty() {
                        None
                    } else {
                        ctx.cas.get_bytes(&previous_hash).await?
                    };
                    let (candidate, budget_summary) = if let Some(baseline_bytes) = &baseline_bytes
                    {
                        let (diff, added, removed) =
                            unified_diff(&rel_str, baseline_bytes, &current_bytes);
                        if diff.len() > self.config.max_diff_bytes {
                            (
                                format!(
                                    "+{added}/-{removed} lines changed (diff truncated; re-read '{rel_str}' if needed)"
                                ),
                                format!(
                                    "+{added}/-{removed} lines changed in '{rel_str}' (diff omitted due to turn budget)"
                                ),
                            )
                        } else {
                            (
                                diff,
                                format!(
                                    "+{added}/-{removed} lines changed in '{rel_str}' (diff omitted due to turn budget)"
                                ),
                            )
                        }
                    } else {
                        let rendered = format!(
                            "File '{rel_str}' changed while the host was offline (previous hash {}); re-read '{rel_str}' if needed.",
                            &previous_hash[..previous_hash.len().min(12)]
                        );
                        (rendered.clone(), rendered)
                    };
                    let Some(rendered) = fit_turn_budget(
                        &mut used_turn_bytes,
                        candidate,
                        budget_summary,
                        self.config.max_turn_bytes,
                    ) else {
                        continue;
                    };
                    let content_ref = ctx
                        .cas
                        .put_bytes(&current_bytes, "application/octet-stream")
                        .await?;
                    envelopes.push(ContextDeltaEnvelope {
                        key,
                        action,
                        content_hash: content_hash.clone(),
                        rendered_text: rendered,
                        meta: Some(serde_json::json!({
                            "path": rel_str,
                            "restored_from_ledger": true,
                            "content_cas": {
                                "blake3": content_ref.blake3,
                                "byte_len": content_ref.byte_len,
                            },
                        })),
                    });
                    state.initialized = true;
                    state.baseline_cas_ref = None;
                    state.baseline_bytes = Some(current_bytes);
                    state.stat_mtime_ns = stat_mtime_ns;
                    state.stat_len = stat_len;
                    state.content_hash = content_hash;
                    updates.push((rel_path, Some(state)));
                    continue;
                }
                if prior_removed {
                    if oversized {
                        let rendered = format!(
                            "File '{rel_str}' reappeared externally ({stat_len} bytes exceeds the {}-byte read limit; diff omitted).",
                            self.config.max_read_bytes
                        );
                        let summary = format!(
                            "File '{rel_str}' reappeared externally (oversized, turn budget truncated)."
                        );
                        let Some(rendered) = fit_turn_budget(
                            &mut used_turn_bytes,
                            rendered,
                            summary,
                            self.config.max_turn_bytes,
                        ) else {
                            continue;
                        };
                        envelopes.push(ContextDeltaEnvelope {
                            key,
                            action: DeltaAction::Update,
                            content_hash: content_hash.clone(),
                            rendered_text: rendered,
                            meta: Some(serde_json::json!({
                                "path": rel_str,
                                "oversized": true,
                                "reappeared": true,
                            })),
                        });
                        state.initialized = true;
                        state.baseline_cas_ref = None;
                        state.baseline_bytes = None;
                        state.stat_mtime_ns = stat_mtime_ns;
                        state.stat_len = stat_len;
                        state.content_hash = content_hash;
                        updates.push((rel_path, Some(state)));
                        continue;
                    }
                    let current_bytes = bytes.expect("non-oversized path reads full bytes");
                    let (diff, added, removed) = unified_diff(&rel_str, &[], &current_bytes);
                    let (candidate, diff_truncated) = if diff.is_empty() {
                        (
                            format!("File '{rel_str}' reappeared externally (empty file)."),
                            false,
                        )
                    } else if diff.len() > self.config.max_diff_bytes {
                        (
                            format!(
                                "File '{rel_str}' reappeared externally (+{added}/-{removed} lines; diff truncated; re-read '{rel_str}' if needed)"
                            ),
                            true,
                        )
                    } else {
                        (
                            format!("File '{rel_str}' reappeared externally:\n{diff}"),
                            false,
                        )
                    };
                    let budget_summary = format!(
                        "File '{rel_str}' reappeared externally (+{added}/-{removed} lines; diff omitted due to turn budget)"
                    );
                    let Some(rendered) = fit_turn_budget(
                        &mut used_turn_bytes,
                        candidate,
                        budget_summary,
                        self.config.max_turn_bytes,
                    ) else {
                        continue;
                    };
                    let content_ref = ctx
                        .cas
                        .put_bytes(&current_bytes, "application/octet-stream")
                        .await?;
                    envelopes.push(ContextDeltaEnvelope {
                        key,
                        action: DeltaAction::Update,
                        content_hash: content_hash.clone(),
                        rendered_text: rendered,
                        meta: Some(serde_json::json!({
                            "path": rel_str,
                            "reappeared": true,
                            "added_lines": added,
                            "removed_lines": removed,
                            "diff_truncated": diff_truncated,
                            "content_cas": {
                                "blake3": content_ref.blake3,
                                "byte_len": content_ref.byte_len,
                            },
                        })),
                    });
                    state.initialized = true;
                    state.baseline_cas_ref = None;
                    state.baseline_bytes = Some(current_bytes);
                    state.stat_mtime_ns = stat_mtime_ns;
                    state.stat_len = stat_len;
                    state.content_hash = content_hash;
                    updates.push((rel_path, Some(state)));
                    continue;
                }
                state.initialized = true;
                state.baseline_cas_ref = None;
                state.baseline_bytes = bytes;
                state.stat_mtime_ns = stat_mtime_ns;
                state.stat_len = stat_len;
                state.content_hash = content_hash;
                updates.push((rel_path, Some(state)));
                continue;
            }
            if state.content_hash == content_hash {
                state.stat_mtime_ns = stat_mtime_ns;
                state.stat_len = stat_len;
                updates.push((rel_path, Some(state)));
                continue;
            }

            let action = if prior_active {
                DeltaAction::Supersede
            } else {
                DeltaAction::Update
            };
            if oversized {
                let rendered = format!(
                    "File '{rel_str}' changed ({stat_len} bytes exceeds the {}-byte read limit; diff omitted).",
                    self.config.max_read_bytes
                );
                let summary =
                    format!("File '{rel_str}' changed (oversized, turn budget truncated).");
                let Some(rendered) = fit_turn_budget(
                    &mut used_turn_bytes,
                    rendered,
                    summary,
                    self.config.max_turn_bytes,
                ) else {
                    continue;
                };
                envelopes.push(ContextDeltaEnvelope {
                    key,
                    action,
                    content_hash: content_hash.clone(),
                    rendered_text: rendered,
                    meta: Some(serde_json::json!({
                        "path": rel_str,
                        "oversized": true,
                    })),
                });
                state.baseline_cas_ref = None;
                state.baseline_bytes = None;
                state.stat_mtime_ns = stat_mtime_ns;
                state.stat_len = stat_len;
                state.content_hash = content_hash;
                updates.push((rel_path, Some(state)));
                continue;
            }

            let current_bytes = bytes.expect("non-oversized path reads full bytes");
            let baseline_bytes = if let Some(baseline) = &state.baseline_bytes {
                baseline.clone()
            } else if let Some(cas) = &state.baseline_cas_ref {
                ctx.cas.get_bytes(&cas.blake3).await?.unwrap_or_default()
            } else {
                Vec::new()
            };
            let (diff, added, removed) = unified_diff(&rel_str, &baseline_bytes, &current_bytes);
            let (candidate, diff_truncated) = if diff.len() > self.config.max_diff_bytes {
                (
                    format!(
                        "+{added}/-{removed} lines changed (diff truncated; re-read '{rel_str}' if needed)"
                    ),
                    true,
                )
            } else {
                (diff, false)
            };
            let budget_summary = format!(
                "+{added}/-{removed} lines changed in '{rel_str}' (diff omitted due to turn budget)"
            );
            let Some(rendered) = fit_turn_budget(
                &mut used_turn_bytes,
                candidate,
                budget_summary,
                self.config.max_turn_bytes,
            ) else {
                continue;
            };
            let content_ref = ctx
                .cas
                .put_bytes(&current_bytes, "application/octet-stream")
                .await?;
            envelopes.push(ContextDeltaEnvelope {
                key,
                action,
                content_hash: content_hash.clone(),
                rendered_text: rendered,
                meta: Some(serde_json::json!({
                    "path": rel_str,
                    "added_lines": added,
                    "removed_lines": removed,
                    "diff_truncated": diff_truncated,
                    "content_cas": {
                        "blake3": content_ref.blake3,
                        "byte_len": content_ref.byte_len,
                    },
                })),
            });
            state.baseline_cas_ref = None;
            state.baseline_bytes = Some(current_bytes);
            state.stat_mtime_ns = stat_mtime_ns;
            state.stat_len = stat_len;
            state.content_hash = content_hash;
            updates.push((rel_path, Some(state)));
        }

        if !updates.is_empty() {
            let mut all = self.touched.lock().expect("file_drift touched poisoned");
            if let Some(thread_map) = all.get_mut(&ctx.thread.thread_id) {
                for (path, next) in updates {
                    match next {
                        Some(state) => {
                            thread_map.insert(path, state);
                        }
                        None => {
                            thread_map.remove(&path);
                        }
                    }
                }
            }
        }

        Ok(envelopes)
    }
}

fn fit_turn_budget(
    used: &mut usize,
    candidate: String,
    summary: String,
    max_total: usize,
) -> Option<String> {
    let remaining = max_total.saturating_sub(*used);
    if candidate.len() <= remaining {
        *used += candidate.len();
        return Some(candidate);
    }
    if summary.len() <= remaining {
        *used += summary.len();
        return Some(summary);
    }
    if remaining > 0 {
        let (truncated, _) = utf8_preview(summary.as_bytes(), remaining);
        if !truncated.is_empty() {
            *used = max_total;
            return Some(truncated);
        }
    }
    None
}

fn collect_touched_paths(facts: &[FactEnvelope], root: &Path) -> BTreeSet<PathBuf> {
    let mut planned: HashMap<ToolCallId, (String, serde_json::Value)> = HashMap::new();
    let mut paths = BTreeSet::new();
    for fact in facts {
        match &fact.payload {
            Fact::ToolCallPlanned {
                tool_call_id,
                wire_name,
                arguments,
                ..
            } => {
                let parsed = serde_json::from_str::<serde_json::Value>(arguments.text_or_preview())
                    .unwrap_or(serde_json::Value::Null);
                planned.insert(tool_call_id.clone(), (wire_name.clone(), parsed));
            }
            Fact::ToolCallCompleted {
                tool_call_id,
                wire_name,
                ..
            } => {
                let planned_entry = planned.get(tool_call_id);
                let effective_wire = if wire_name.is_empty() {
                    planned_entry.map(|(wire, _)| wire.as_str()).unwrap_or("")
                } else {
                    wire_name.as_str()
                };
                if !is_drift_tool(effective_wire) {
                    continue;
                }
                let Some((_, value)) = planned_entry else {
                    continue;
                };
                for raw in extract_paths(value) {
                    if let Some(rel) = normalize_rel(root, &raw) {
                        paths.insert(rel);
                    }
                }
            }
            _ => {}
        }
    }
    paths
}

fn collect_persisted_file_paths(
    facts: &[FactEnvelope],
    active_epoch: Option<&xylitol_sdk::ContextEpochProjection>,
) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();
    for fact in facts {
        if let Fact::ExtensionFact {
            namespace, data, ..
        } = &fact.payload
            && namespace == "context.delta"
            && let Some(rel) = data
                .get("key")
                .and_then(|v| v.as_str())
                .and_then(|key| key.strip_prefix("file:"))
        {
            paths.insert(PathBuf::from(rel));
        }
    }
    for entry in snapshot_entries_with_prefix(active_epoch, "file:") {
        if let Some(rel) = entry
            .get("key")
            .and_then(|v| v.as_str())
            .and_then(|key| key.strip_prefix("file:"))
        {
            paths.insert(PathBuf::from(rel));
        }
    }
    paths
}

fn is_drift_tool(wire_name: &str) -> bool {
    matches!(wire_name, "read" | "edit" | "write") || wire_name.starts_with("fs.")
}

fn extract_paths(value: &serde_json::Value) -> Vec<String> {
    fn collect(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) => out.push(text.clone()),
            serde_json::Value::Array(items) => {
                for item in items {
                    if let serde_json::Value::String(text) = item {
                        out.push(text.clone());
                    }
                }
            }
            _ => {}
        }
    }

    fn walk(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    if matches!(key.as_str(), "path" | "file_path" | "target" | "paths") {
                        collect(child, out);
                    }
                    walk(child, out);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    walk(item, out);
                }
            }
            _ => {}
        }
    }

    let mut paths = Vec::new();
    walk(value, &mut paths);
    paths
}

fn normalize_rel(root: &Path, raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    let relative = if path.is_absolute() {
        path.strip_prefix(root).ok()?.to_path_buf()
    } else {
        path.to_path_buf()
    };
    lexical_relative(&relative)
}

fn lexical_relative(path: &Path) -> Option<PathBuf> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.iter().collect())
    }
}

enum DiffOp<'a> {
    Equal(&'a str),
    Remove(&'a str),
    Add(&'a str),
}

fn unified_diff(path: &str, old_bytes: &[u8], new_bytes: &[u8]) -> (String, usize, usize) {
    if old_bytes == new_bytes {
        return (String::new(), 0, 0);
    }
    let old_text = String::from_utf8_lossy(old_bytes);
    let new_text = String::from_utf8_lossy(new_bytes);
    let old_lines: Vec<&str> = old_text.lines().collect();
    let new_lines: Vec<&str> = new_text.lines().collect();
    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < old_lines.len() - prefix
        && suffix < new_lines.len() - prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_mid = &old_lines[prefix..old_lines.len() - suffix];
    let new_mid = &new_lines[prefix..new_lines.len() - suffix];
    let (ops, added, removed) = diff_ops(old_mid, new_mid);
    if added == 0 && removed == 0 {
        return (String::new(), 0, 0);
    }
    let context = 3usize;
    let before = prefix.min(context);
    let after = suffix.min(context);
    let old_count = before + old_mid.len() + after;
    let new_count = before + new_mid.len() + after;
    let mut old_start = prefix - before + 1;
    let mut new_start = prefix - before + 1;
    if old_count == 0 {
        old_start = 0;
    }
    if new_count == 0 {
        new_start = 0;
    }
    let mut out = format!(
        "--- a/{path}\n+++ b/{path}\n@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
    );
    for line in &old_lines[prefix - before..prefix] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    for op in ops {
        match op {
            DiffOp::Equal(line) => {
                out.push(' ');
                out.push_str(line);
            }
            DiffOp::Remove(line) => {
                out.push('-');
                out.push_str(line);
            }
            DiffOp::Add(line) => {
                out.push('+');
                out.push_str(line);
            }
        }
        out.push('\n');
    }
    let after_start = old_lines.len() - suffix;
    for line in &old_lines[after_start..after_start + after] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    (out, added, removed)
}

fn diff_ops<'a>(old: &[&'a str], new: &[&'a str]) -> (Vec<DiffOp<'a>>, usize, usize) {
    if !old.is_empty() && !new.is_empty() && old.len().saturating_mul(new.len()) <= 1_000_000 {
        let rows = old.len();
        let cols = new.len();
        let mut dp = vec![vec![0u32; cols + 1]; rows + 1];
        for i in (0..rows).rev() {
            for j in (0..cols).rev() {
                dp[i][j] = if old[i] == new[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }
        let mut ops = Vec::new();
        let (mut added, mut removed) = (0usize, 0usize);
        let (mut i, mut j) = (0usize, 0usize);
        while i < rows && j < cols {
            if old[i] == new[j] {
                ops.push(DiffOp::Equal(old[i]));
                i += 1;
                j += 1;
            } else if dp[i + 1][j] >= dp[i][j + 1] {
                ops.push(DiffOp::Remove(old[i]));
                removed += 1;
                i += 1;
            } else {
                ops.push(DiffOp::Add(new[j]));
                added += 1;
                j += 1;
            }
        }
        while i < rows {
            ops.push(DiffOp::Remove(old[i]));
            removed += 1;
            i += 1;
        }
        while j < cols {
            ops.push(DiffOp::Add(new[j]));
            added += 1;
            j += 1;
        }
        return (ops, added, removed);
    }
    let mut ops = Vec::new();
    for line in old {
        ops.push(DiffOp::Remove(line));
    }
    for line in new {
        ops.push(DiffOp::Add(line));
    }
    (ops, new.len(), old.len())
}
