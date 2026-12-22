//! 读时 Upcasting 注册表：纯函数链式 Schema 升级与未知非关键事实降级。

use std::collections::BTreeMap;
use xylitol_sdk::{Fact, FactEnvelope, StoredFact, UpcastError};

/// 纯函数 Schema 转换签名：输入旧版 JSON 载荷，返回升级后的 JSON 载荷。
pub type UpcastFn = fn(serde_json::Value) -> Result<serde_json::Value, String>;

/// 读时 Upcasting 注册表（落盘 `facts` 永不物理修改，读层按需链式升级）。
#[derive(Default)]
pub struct UpcasterRegistry {
    rules: BTreeMap<(String, u32), (u32, UpcastFn)>,
}

impl UpcasterRegistry {
    /// 创建空注册表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册一条纯函数升级规则：`(fact_type, from_version) -> (to_version, transform)`。
    pub fn register(
        &mut self,
        fact_type: impl Into<String>,
        from_version: u32,
        to_version: u32,
        func: UpcastFn,
    ) {
        self.rules
            .insert((fact_type.into(), from_version), (to_version, func));
    }

    /// 将落盘的 `StoredFact` 链式升级并解码为强类型 `FactEnvelope`。
    pub fn decode(&self, raw: StoredFact) -> Result<FactEnvelope, UpcastError> {
        let mut version = raw.schema_version;
        let mut value = raw.payload_json;
        let mut hops = 0u32;

        while let Some((next_ver, func)) = self.rules.get(&(raw.fact_type.clone(), version)) {
            if hops > 64 {
                return Err(UpcastError::TransformFailed {
                    event_type: raw.fact_type,
                    schema_version: version,
                    detail: "upcaster cycle detected".into(),
                });
            }
            value = func(value).map_err(|detail| UpcastError::TransformFailed {
                event_type: raw.fact_type.clone(),
                schema_version: version,
                detail,
            })?;
            version = *next_ver;
            hops += 1;
        }

        let payload = match serde_json::from_value::<Fact>(value.clone()) {
            Ok(fact) => fact,
            Err(err) => {
                // ~keep 标记 critical=true 的未知事实必须硬拒绝，防止旧版内核误读新关键状态。
                if value.get("critical").and_then(serde_json::Value::as_bool) == Some(true) {
                    return Err(UpcastError::UnknownCriticalFact {
                        event_type: raw.fact_type,
                        schema_version: version,
                        detail: err.to_string(),
                    });
                }
                Fact::ExtensionFact {
                    namespace: "unknown".into(),
                    ext_type: raw.fact_type.clone(),
                    critical: false,
                    cas_refs: vec![],
                    data: value,
                }
            }
        };

        Ok(FactEnvelope {
            global_seq: raw.global_seq,
            thread_id: raw.thread_id,
            thread_seq: raw.thread_seq,
            fact_id: raw.fact_id,
            fact_type: raw.fact_type,
            schema_version: version,
            causation_id: raw.causation_id,
            correlation_id: raw.correlation_id,
            idempotency_key: raw.idempotency_key,
            created_at_ms: raw.created_at_ms,
            payload,
        })
    }
}
