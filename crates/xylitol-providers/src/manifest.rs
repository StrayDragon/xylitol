//! `[[EpochManifest]]` 不可变快照、规范化 JSON 序列化与跨纪元漂移检测。

use serde::Serialize;
use std::collections::BTreeMap;
use xylitol_sdk::{
    CasStore, ContextEpochProjection, EpochManifest, EpochOpenReason, HarnessConfigSnapshot,
    StorageError, ToolDescriptor, ToolManifestSnapshot,
};

/// 递归按键名字典序规范化 JSON 对象，确保即使启用 `serde_json/preserve_order` 仍输出完全一致字节流。
pub fn canonicalize_json_value(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut sorted: BTreeMap<&String, serde_json::Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, canonicalize_json_value(v));
            }
            let mut out = serde_json::Map::new();
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(canonicalize_json_value).collect())
        }
        other => other.clone(),
    }
}

/// 将任意可序列化值编码为键序确定的规范化 JSON 字节序列。
pub fn canonical_json_bytes<T: Serialize>(value: &T) -> Vec<u8> {
    let val = serde_json::to_value(value).expect("serializable value to json");
    serde_json::to_vec(&canonicalize_json_value(&val)).expect("canonical json to vec")
}

/// 计算单个工具的规范化 `schema_digest`（描述正文 + 排序后的 JSON Schema）。
pub fn compute_tool_schema_digest(description: &str, json_schema: &serde_json::Value) -> String {
    let payload = serde_json::json!({
        "description": description,
        "json_schema": json_schema,
    });
    blake3::hash(&canonical_json_bytes(&payload))
        .to_hex()
        .to_string()
}

/// 将生效配置单与规范化工具清单原子写入 CAS，生成不可变 `[[EpochManifest]]`。
pub async fn materialize_epoch_manifest(
    cas: &dyn CasStore,
    config: &HarnessConfigSnapshot,
    tools: Vec<ToolDescriptor>,
) -> Result<(EpochManifest, ToolManifestSnapshot), StorageError> {
    let snap = ToolManifestSnapshot::canonical(1, tools);
    let cfg_ref = cas
        .put_bytes(&canonical_json_bytes(config), "application/json")
        .await?;
    let tool_ref = cas
        .put_bytes(&canonical_json_bytes(&snap), "application/json")
        .await?;
    Ok((
        EpochManifest {
            harness_config_hash: cfg_ref.blake3,
            tool_manifest_hash: tool_ref.blake3,
        },
        snap,
    ))
}

/// 对比当前活跃 `[[ContextEpoch]]` 与新配置/工具清单，返回是否需要开启新纪元及原因。
pub fn detect_epoch_drift(
    active: &ContextEpochProjection,
    model_id: &str,
    next_manifest: &EpochManifest,
) -> Option<EpochOpenReason> {
    if active.model_id != model_id
        || active.manifest.harness_config_hash != next_manifest.harness_config_hash
    {
        return Some(EpochOpenReason::ModelOrConfigSwitch);
    }
    if active.manifest.tool_manifest_hash != next_manifest.tool_manifest_hash {
        return Some(EpochOpenReason::ToolManifestChanged);
    }
    None
}
