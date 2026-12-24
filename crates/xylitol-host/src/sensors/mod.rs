//! Host 侧环境感知传感器套件与统一拉取运行器。

pub mod envelope;
pub mod file_drift;
pub mod git_state;
pub mod mcp_sensor;
pub mod rules_delta;
pub mod skill_index;
pub mod surface_state;
pub mod time_context;

pub use envelope::{
    CONTEXT_DELTA_NAMESPACE, ContextDeltaEnvelope, ContextSensor, DeltaAction, SensorContext,
    SensorStage,
};
pub use file_drift::{FileDriftConfig, FileDriftSensor};
pub use git_state::GitStateSensor;
pub use mcp_sensor::McpContextSensor;
pub use rules_delta::{RulesDeltaConfig, RulesDeltaSensor};
pub use skill_index::{
    SKILL_INDEX_EXT_TYPE, SKILL_INDEX_KEY, SKILL_INDEX_MAX_BYTES, SKILL_TRIGGER_EXT_TYPE,
    SkillIndexSensor,
};
pub use surface_state::{SurfaceStateConfig, SurfaceStateSensor};
pub use time_context::{TimeContextConfig, TimeContextSensor};

use crate::assembly::HostError;
use crate::plugin_mount::{PluginCapabilityKind, PluginMountManager};
use std::sync::{Arc, RwLock};
use tracing::warn;
use uuid::Uuid;
use xylitol_core::CoreEngine;
use xylitol_sdk::{
    AppendFactCommand, CURRENT_FACT_SCHEMA_VERSION, CasRef, CorrelationId, Fact, FactId,
};

/// 统一驱动已注册传感器采样并把增量落盘为 `context.delta` 扩展事实。
pub struct ContextSensorRunner {
    sensors: RwLock<Vec<Arc<dyn ContextSensor>>>,
    plugin_mount: Option<Arc<PluginMountManager>>,
}

impl ContextSensorRunner {
    /// 构造传感器运行器。
    pub fn new(
        sensors: Vec<Arc<dyn ContextSensor>>,
        plugin_mount: Option<Arc<PluginMountManager>>,
    ) -> Self {
        Self {
            sensors: RwLock::new(sensors),
            plugin_mount,
        }
    }

    /// 注册一个传感器实例（同一 `id` 重复注册时后注册覆盖先前实例）。
    pub fn register_sensor(&self, sensor: Arc<dyn ContextSensor>) {
        let mut sensors = self.sensors.write().expect("sensors lock poisoned");
        if let Some(existing) = sensors
            .iter_mut()
            .find(|existing| existing.id() == sensor.id())
        {
            *existing = sensor;
        } else {
            sensors.push(sensor);
        }
    }

    /// 返回当前已注册传感器的只读快照。
    pub fn registered(&self) -> Vec<Arc<dyn ContextSensor>> {
        self.sensors.read().expect("sensors lock poisoned").clone()
    }

    /// 在 TurnPrepare 边界采样全部启用传感器并落盘增量事实。
    pub async fn sample_turn_prepare(
        &self,
        ctx: &SensorContext<'_>,
        engine: &CoreEngine,
    ) -> Result<(), HostError> {
        let sensors = self.registered();
        let correlation_id = CorrelationId::from(format!("corr_{}", Uuid::now_v7()));
        let mut head_seq = match engine.store().get_thread(&ctx.thread.thread_id).await {
            Ok(Some(thread)) => thread.head_thread_seq,
            Ok(None) => {
                warn!(
                    thread_id = %ctx.thread.thread_id,
                    "context sensor runner: thread disappeared before sampling"
                );
                return Ok(());
            }
            Err(err) => {
                warn!(
                    thread_id = %ctx.thread.thread_id,
                    error = %err,
                    "context sensor runner: failed to load thread"
                );
                return Ok(());
            }
        };

        for sensor in sensors {
            if sensor.stage() != SensorStage::TurnPrepare {
                continue;
            }
            if let Some(manager) = &self.plugin_mount
                && manager.has_plugin(sensor.id(), PluginCapabilityKind::Sensor)
                && !manager.is_plugin_enabled(
                    &ctx.thread.thread_id,
                    ctx.effective_project_root,
                    sensor.id(),
                    PluginCapabilityKind::Sensor,
                )
            {
                continue;
            }
            let envelopes = match sensor.sample(ctx).await {
                Ok(envelopes) => envelopes,
                Err(err) => {
                    warn!(
                        sensor = sensor.id(),
                        error = %err,
                        "context sensor failed; skipping"
                    );
                    continue;
                }
            };
            for envelope in envelopes {
                // ~keep 单个传感器可产出多种扩展类型（如目录索引与触发指引），由信封 meta.ext_type 覆盖默认 id。
                let ext_type = envelope
                    .meta
                    .as_ref()
                    .and_then(|meta| meta.get("ext_type"))
                    .and_then(|value| value.as_str())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| sensor.id().to_owned());
                let cas_refs = envelope_cas_refs(&envelope);
                let data = match serde_json::to_value(&envelope) {
                    Ok(data) => data,
                    Err(err) => {
                        warn!(
                            sensor = sensor.id(),
                            error = %err,
                            "context sensor serialization failed; skipping"
                        );
                        continue;
                    }
                };
                let command = AppendFactCommand {
                    thread_id: ctx.thread.thread_id.clone(),
                    expected_thread_seq: head_seq,
                    fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                    schema_version: CURRENT_FACT_SCHEMA_VERSION,
                    causation_id: None,
                    correlation_id: correlation_id.clone(),
                    idempotency_key: None,
                    created_at_ms: ctx.clock.now_ms(),
                    payload: Fact::ExtensionFact {
                        namespace: CONTEXT_DELTA_NAMESPACE.into(),
                        ext_type,
                        critical: false,
                        cas_refs,
                        data,
                    },
                };
                match engine.commit_fact(command).await {
                    Ok(receipt) => {
                        head_seq = receipt.envelope.thread_seq;
                    }
                    Err(err) => {
                        warn!(
                            sensor = sensor.id(),
                            error = %err,
                            "context sensor failed to append context.delta; skipping"
                        );
                        continue;
                    }
                }
            }
        }
        Ok(())
    }
}

fn envelope_cas_refs(envelope: &ContextDeltaEnvelope) -> Vec<CasRef> {
    let Some(content_cas) = envelope
        .meta
        .as_ref()
        .and_then(|meta| meta.get("content_cas"))
    else {
        return Vec::new();
    };
    let Some(blake3) = content_cas.get("blake3").and_then(|value| value.as_str()) else {
        return Vec::new();
    };
    vec![CasRef {
        blake3: blake3.to_owned(),
        byte_len: content_cas
            .get("byte_len")
            .and_then(|value| value.as_u64())
            .unwrap_or(0),
        preview: String::new(),
        content_type: "application/octet-stream".into(),
        truncated: false,
    }]
}
