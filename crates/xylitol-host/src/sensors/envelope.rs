//! `ContextSensor` 公共信封、采样上下文与拉取 trait。

use crate::assembly::HostError;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use xylitol_core::Clock;
use xylitol_sdk::{
    CasStore, ContextEpochProjection, Fact, FactEnvelope, HarnessConfigSnapshot, ThreadProjection,
};

/// `context.delta` 扩展事实命名空间。
pub const CONTEXT_DELTA_NAMESPACE: &str = "context.delta";

/// 环境增量对上下文基线的动作语义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeltaAction {
    Update,
    Supersede,
    Remove,
}

/// 统一 `context.delta` 信封：投影器按 `key` 执行 Treeshake，按 `content_hash` 幂等去重。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextDeltaEnvelope {
    pub key: String,
    pub action: DeltaAction,
    pub content_hash: String,
    pub rendered_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<serde_json::Value>,
}

/// 传感器采样阶段（当前全部走 TurnPrepare）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorStage {
    TurnPrepare,
    StepPrepare,
}

/// 传感器单次采样的只读上下文。
pub struct SensorContext<'a> {
    pub thread: &'a ThreadProjection,
    pub active_epoch: Option<&'a ContextEpochProjection>,
    pub effective_project_root: &'a Path,
    pub epoch_facts: &'a [FactEnvelope],
    pub user_input: &'a str,
    pub cas: &'a Arc<dyn CasStore>,
    pub clock: &'a Arc<dyn Clock>,
    pub config: &'a HarnessConfigSnapshot,
}

/// Host 侧外部环境增量传感器端口（仅只读采样，不持有后台 watcher）。
#[async_trait]
pub trait ContextSensor: Send + Sync {
    fn id(&self) -> &str;

    fn stage(&self) -> SensorStage {
        SensorStage::TurnPrepare
    }

    async fn sample(&self, ctx: &SensorContext<'_>)
    -> Result<Vec<ContextDeltaEnvelope>, HostError>;
}

pub(crate) fn context_delta_data<'a>(
    facts: &'a [FactEnvelope],
    key: &str,
) -> Option<&'a serde_json::Value> {
    facts.iter().rev().find_map(|fact| match &fact.payload {
        Fact::ExtensionFact {
            namespace, data, ..
        } if namespace == CONTEXT_DELTA_NAMESPACE
            && data.get("key").and_then(|v| v.as_str()) == Some(key) =>
        {
            Some(data)
        }
        _ => None,
    })
}

pub(crate) fn context_delta_action(data: &serde_json::Value) -> Option<&str> {
    data.get("action").and_then(|v| v.as_str())
}

pub(crate) fn last_context_delta<'a>(
    facts: &'a [FactEnvelope],
    key: &str,
) -> Option<(&'a serde_json::Value, i64)> {
    facts.iter().rev().find_map(|fact| match &fact.payload {
        Fact::ExtensionFact {
            namespace, data, ..
        } if namespace == CONTEXT_DELTA_NAMESPACE
            && data.get("key").and_then(|v| v.as_str()) == Some(key) =>
        {
            Some((data, fact.created_at_ms))
        }
        _ => None,
    })
}
