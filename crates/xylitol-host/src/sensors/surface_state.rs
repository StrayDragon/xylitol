//! UI Surface 账本传感器：消费 `ui.surface` 扩展事实并产出可 Treeshake 的 `surface:<id>` 增量。

use crate::assembly::HostError;
use crate::sensors::envelope::{
    CONTEXT_DELTA_NAMESPACE, ContextDeltaEnvelope, ContextSensor, DeltaAction, SensorContext,
    snapshot_entries_with_prefix,
};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Mutex;
use xylitol_sdk::{Fact, ThreadId, utf8_preview};

/// Surface 状态渲染大小上限配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceStateConfig {
    pub max_bytes: usize,
}

impl Default for SurfaceStateConfig {
    fn default() -> Self {
        Self {
            max_bytes: 2 * 1024,
        }
    }
}

/// 纯账本驱动的 Surface 状态传感器。
#[derive(Debug)]
pub struct SurfaceStateSensor {
    config: SurfaceStateConfig,
    cursors: Mutex<HashMap<ThreadId, u64>>,
}

impl Default for SurfaceStateSensor {
    fn default() -> Self {
        Self::with_config(SurfaceStateConfig::default())
    }
}

impl SurfaceStateSensor {
    /// 构造默认 Surface 传感器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 以显式配置构造 Surface 传感器。
    pub fn with_config(config: SurfaceStateConfig) -> Self {
        Self {
            config,
            cursors: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl ContextSensor for SurfaceStateSensor {
    fn id(&self) -> &str {
        "surface_state"
    }

    async fn sample(
        &self,
        ctx: &SensorContext<'_>,
    ) -> Result<Vec<ContextDeltaEnvelope>, HostError> {
        let thread_id = ctx.thread.thread_id.clone();
        let slice_max_seq = ctx
            .epoch_facts
            .iter()
            .map(|fact| fact.thread_seq)
            .max()
            .unwrap_or(0);
        let mut last_hash = surface_last_hashes(ctx.epoch_facts, ctx.active_epoch);
        let mut envelopes = Vec::new();
        let stored_cursor = {
            let cursors = self.cursors.lock().expect("surface_state cursors poisoned");
            cursors.get(&thread_id).copied().unwrap_or(0)
        };
        let stored_cursor = if slice_max_seq < stored_cursor {
            0
        } else {
            stored_cursor
        };
        let persisted_cursor = ctx
            .epoch_facts
            .iter()
            .filter(|fact| {
                matches!(
                    &fact.payload,
                    Fact::ExtensionFact {
                        namespace,
                        ext_type,
                        ..
                    } if namespace == CONTEXT_DELTA_NAMESPACE && ext_type == "surface_state"
                )
            })
            .map(|fact| fact.thread_seq)
            .max()
            .unwrap_or(0);
        let mut max_seen_seq = stored_cursor.max(persisted_cursor);

        for fact in ctx.epoch_facts {
            if fact.thread_seq <= max_seen_seq {
                continue;
            }
            max_seen_seq = max_seen_seq.max(fact.thread_seq);
            let Fact::ExtensionFact {
                namespace,
                ext_type,
                data,
                ..
            } = &fact.payload
            else {
                continue;
            };
            if namespace != "ui.surface" {
                continue;
            }
            if !matches!(
                ext_type.as_str(),
                "surface.present" | "upsert" | "patch" | "close"
            ) {
                continue;
            }
            let Some(surface_id) = data
                .get("surface_id")
                .and_then(|v| v.as_str())
                .or_else(|| data.get("id").and_then(|v| v.as_str()))
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            let key = format!("surface:{surface_id}");
            if ext_type == "close" {
                let rendered_text = format!("Surface '{surface_id}' was closed.");
                let content_hash = blake3::hash(rendered_text.as_bytes()).to_hex().to_string();
                last_hash.remove(surface_id);
                envelopes.push(ContextDeltaEnvelope {
                    key,
                    action: DeltaAction::Remove,
                    content_hash,
                    rendered_text,
                    meta: Some(serde_json::json!({
                        "surface_id": surface_id,
                    })),
                });
                continue;
            }
            let state_text = data
                .get("state_text")
                .and_then(|v| v.as_str())
                .or_else(|| data.get("state").and_then(|v| v.as_str()))
                .unwrap_or_default();
            if state_text.is_empty() {
                continue;
            }
            let state_hash = blake3::hash(state_text.as_bytes()).to_hex().to_string();
            if last_hash.get(surface_id) == Some(&state_hash) {
                continue;
            }
            let action = if last_hash.contains_key(surface_id) {
                DeltaAction::Supersede
            } else {
                DeltaAction::Update
            };
            let (excerpt, truncated) = utf8_preview(state_text.as_bytes(), self.config.max_bytes);
            let rendered_text = if truncated {
                format!(
                    "Surface '{surface_id}' (truncated at {} bytes):\n{excerpt}\n... [truncated]",
                    self.config.max_bytes
                )
            } else {
                format!("Surface '{surface_id}':\n{excerpt}")
            };
            last_hash.insert(surface_id.to_owned(), state_hash.clone());
            envelopes.push(ContextDeltaEnvelope {
                key,
                action,
                content_hash: state_hash,
                rendered_text,
                meta: Some(serde_json::json!({
                    "surface_id": surface_id,
                    "source_ext_type": ext_type,
                })),
            });
        }

        self.cursors
            .lock()
            .expect("surface_state cursors poisoned")
            .insert(thread_id, max_seen_seq);
        Ok(envelopes)
    }
}

fn surface_last_hashes(
    facts: &[xylitol_sdk::FactEnvelope],
    active_epoch: Option<&xylitol_sdk::ContextEpochProjection>,
) -> HashMap<String, String> {
    let mut hashes = HashMap::new();
    for entry in snapshot_entries_with_prefix(active_epoch, "surface:") {
        if let (Some(surface_id), Some(hash)) = (
            entry
                .get("key")
                .and_then(|v| v.as_str())
                .and_then(|key| key.strip_prefix("surface:")),
            entry.get("content_hash").and_then(|v| v.as_str()),
        ) {
            hashes.insert(surface_id.to_owned(), hash.to_owned());
        }
    }
    for fact in facts {
        let Fact::ExtensionFact {
            namespace, data, ..
        } = &fact.payload
        else {
            continue;
        };
        if namespace != CONTEXT_DELTA_NAMESPACE {
            continue;
        }
        let Some(surface_id) = data
            .get("key")
            .and_then(|v| v.as_str())
            .and_then(|key| key.strip_prefix("surface:"))
        else {
            continue;
        };
        if data.get("action").and_then(|v| v.as_str()) == Some("remove") {
            hashes.remove(surface_id);
        } else if let Some(hash) = data.get("content_hash").and_then(|v| v.as_str()) {
            hashes.insert(surface_id.to_owned(), hash.to_owned());
        }
    }
    hashes
}
