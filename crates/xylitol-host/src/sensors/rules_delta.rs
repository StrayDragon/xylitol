//! 规则文件增量传感器：两级 stat → blake3 追踪 AGENTS.md 等声明式规则路径。

use crate::assembly::HostError;
use crate::sensors::envelope::{
    ContextDeltaEnvelope, ContextSensor, DeltaAction, SensorContext, previous_context_delta,
};
use async_trait::async_trait;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use xylitol_sdk::{ThreadId, utf8_preview};

/// 规则文件追踪配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesDeltaConfig {
    pub paths: Vec<PathBuf>,
    pub max_bytes: usize,
}

impl Default for RulesDeltaConfig {
    fn default() -> Self {
        Self {
            paths: vec![PathBuf::from("AGENTS.md")],
            max_bytes: 2 * 1024,
        }
    }
}

#[derive(Debug, Clone)]
struct RuleFileState {
    stat_mtime_ns: i128,
    stat_len: u64,
    content_hash: String,
}

/// 规则文件变更与删除传感器。
#[derive(Debug)]
pub struct RulesDeltaSensor {
    config: RulesDeltaConfig,
    states: Mutex<HashMap<ThreadId, BTreeMap<PathBuf, RuleFileState>>>,
}

impl Default for RulesDeltaSensor {
    fn default() -> Self {
        Self::with_config(RulesDeltaConfig::default())
    }
}

impl RulesDeltaSensor {
    /// 构造默认规则传感器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 以显式配置构造规则传感器。
    pub fn with_config(config: RulesDeltaConfig) -> Self {
        Self {
            config,
            states: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl ContextSensor for RulesDeltaSensor {
    fn id(&self) -> &str {
        "rules_delta"
    }

    async fn sample(
        &self,
        ctx: &SensorContext<'_>,
    ) -> Result<Vec<ContextDeltaEnvelope>, HostError> {
        let mut all_states = self.states.lock().expect("rules_delta states poisoned");
        let thread_states = all_states.entry(ctx.thread.thread_id.clone()).or_default();
        let mut envelopes = Vec::new();

        for rel_path in &self.config.paths {
            let rel_str = rel_path.to_string_lossy().replace('\\', "/");
            let key = format!("rules:{rel_str}");
            let full_path = ctx.effective_project_root.join(rel_path);
            let previous = previous_context_delta(ctx.epoch_facts, ctx.active_epoch, &key);
            let prior_active = previous
                .as_ref()
                .is_some_and(|data| data.get("action").and_then(|v| v.as_str()) != Some("remove"));
            let previous_hash = previous
                .as_ref()
                .and_then(|data| data.get("content_hash"))
                .and_then(|v| v.as_str());

            let metadata = fs::metadata(&full_path).ok().filter(|meta| meta.is_file());
            if let Some(metadata) = metadata {
                let stat_len = metadata.len();
                let stat_mtime_ns = metadata
                    .modified()
                    .ok()
                    .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                    .map(|duration| duration.as_nanos() as i128)
                    .unwrap_or(0);
                let state = thread_states.get(rel_path).cloned();
                if let Some(state) = &state
                    && state.stat_len == stat_len
                    && state.stat_mtime_ns == stat_mtime_ns
                {
                    continue;
                }
                let Ok(bytes) = fs::read(&full_path) else {
                    continue;
                };
                let content_hash = blake3::hash(&bytes).to_hex().to_string();
                if let Some(state) = &state
                    && state.content_hash == content_hash
                {
                    if let Some(existing) = thread_states.get_mut(rel_path) {
                        existing.stat_len = stat_len;
                        existing.stat_mtime_ns = stat_mtime_ns;
                    }
                    continue;
                }
                if state.is_none() && prior_active && previous_hash == Some(content_hash.as_str()) {
                    thread_states.insert(
                        rel_path.clone(),
                        RuleFileState {
                            stat_mtime_ns,
                            stat_len,
                            content_hash,
                        },
                    );
                    continue;
                }
                let action = if state.is_some() || prior_active {
                    DeltaAction::Supersede
                } else {
                    DeltaAction::Update
                };
                let (excerpt, truncated) = utf8_preview(&bytes, self.config.max_bytes);
                let rendered_text = if truncated {
                    format!(
                        "Instructions from '{rel_str}' (truncated at {} bytes):\n{excerpt}\n... [truncated]",
                        self.config.max_bytes
                    )
                } else {
                    format!("Instructions from '{rel_str}':\n{excerpt}")
                };
                thread_states.insert(
                    rel_path.clone(),
                    RuleFileState {
                        stat_mtime_ns,
                        stat_len,
                        content_hash: content_hash.clone(),
                    },
                );
                envelopes.push(ContextDeltaEnvelope {
                    key,
                    action,
                    content_hash,
                    rendered_text,
                    meta: Some(serde_json::json!({
                        "path": rel_str,
                    })),
                });
            } else {
                let was_active = thread_states.remove(rel_path).is_some() || prior_active;
                if !was_active {
                    continue;
                }
                let rendered_text =
                    format!("Earlier instructions from '{rel_str}' no longer apply.");
                let content_hash = blake3::hash(rendered_text.as_bytes()).to_hex().to_string();
                envelopes.push(ContextDeltaEnvelope {
                    key,
                    action: DeltaAction::Remove,
                    content_hash,
                    rendered_text,
                    meta: Some(serde_json::json!({
                        "path": rel_str,
                    })),
                });
            }
        }

        Ok(envelopes)
    }
}
