//! `models.dev` 轻量静态目录与微美元整数计费（全字段可选，缺失零报错）。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use thiserror::Error;
use xylitol_sdk::TokenUsage;

/// 未收录模型的保守默认有效窗口估算值（仅作防爆兜底，不强加约束）。
pub const DEFAULT_FALLBACK_CONTEXT_WINDOW: u64 = 128_000;

/// 模型输入模态能力位；未声明的模态一律按不支持降级为文本占位。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelModalities {
    #[serde(default)]
    pub image: bool,
    #[serde(default)]
    pub pdf: bool,
    #[serde(default)]
    pub audio: bool,
    #[serde(default)]
    pub video: bool,
}

/// 单条模型的轻量元数据（全部数值字段可选）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCatalogEntry {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub reasoning_levels: Vec<String>,
    #[serde(default)]
    pub input_micros_per_mtok: Option<u64>,
    #[serde(default)]
    pub output_micros_per_mtok: Option<u64>,
    #[serde(default)]
    pub cache_read_micros_per_mtok: Option<u64>,
    #[serde(default)]
    pub cache_write_micros_per_mtok: Option<u64>,
    #[serde(default)]
    pub supports_prompt_cache: bool,
    #[serde(default)]
    pub supports_defer_loading: bool,
    #[serde(default)]
    pub modalities: ModelModalities,
}

/// 目录加载错误。
#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("failed to read catalog overlay file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse catalog json: {0}")]
    Json(#[from] serde_json::Error),
}

const BUILTIN_MODELS_DEV_JSON: &str = r#"{
  "claude-opus": {
    "display_name": "Claude Opus",
    "context_window": 200000,
    "max_output_tokens": 32000,
    "reasoning_levels": ["none", "low", "medium", "high", "max"],
    "input_micros_per_mtok": 15000000,
    "output_micros_per_mtok": 75000000,
    "cache_read_micros_per_mtok": 1500000,
    "cache_write_micros_per_mtok": 18750000,
    "supports_prompt_cache": true,
    "supports_defer_loading": true,
    "modalities": { "image": true, "pdf": true, "audio": false, "video": false }
  },
  "claude-opus-4-6": {
    "display_name": "Claude Opus 4.6",
    "context_window": 200000,
    "max_output_tokens": 32000,
    "reasoning_levels": ["none", "low", "medium", "high", "max"],
    "input_micros_per_mtok": 15000000,
    "output_micros_per_mtok": 75000000,
    "cache_read_micros_per_mtok": 1500000,
    "cache_write_micros_per_mtok": 18750000,
    "supports_prompt_cache": true,
    "supports_defer_loading": true,
    "modalities": { "image": true, "pdf": true, "audio": false, "video": false }
  },
  "claude-sonnet-4-6": {
    "display_name": "Claude Sonnet 4.6",
    "context_window": 200000,
    "max_output_tokens": 16000,
    "reasoning_levels": ["none", "low", "medium", "high", "max"],
    "input_micros_per_mtok": 3000000,
    "output_micros_per_mtok": 15000000,
    "cache_read_micros_per_mtok": 300000,
    "cache_write_micros_per_mtok": 3750000,
    "supports_prompt_cache": true,
    "supports_defer_loading": true,
    "modalities": { "image": true, "pdf": true, "audio": false, "video": false }
  },
  "gpt-5.4": {
    "display_name": "GPT-5.4",
    "context_window": 272000,
    "max_output_tokens": 32768,
    "reasoning_levels": ["none", "minimal", "low", "medium", "high", "xhigh"],
    "input_micros_per_mtok": 2500000,
    "output_micros_per_mtok": 15000000,
    "cache_read_micros_per_mtok": 250000,
    "supports_prompt_cache": true,
    "supports_defer_loading": true,
    "modalities": { "image": true, "pdf": true, "audio": false, "video": false }
  },
  "gpt-5": {
    "display_name": "GPT-5",
    "context_window": 272000,
    "max_output_tokens": 32768,
    "reasoning_levels": ["minimal", "low", "medium", "high"],
    "input_micros_per_mtok": 1250000,
    "output_micros_per_mtok": 10000000,
    "cache_read_micros_per_mtok": 125000,
    "supports_prompt_cache": true,
    "supports_defer_loading": false,
    "modalities": { "image": true, "pdf": true, "audio": false, "video": false }
  },
  "gpt-4.1": {
    "display_name": "GPT-4.1",
    "context_window": 1047576,
    "max_output_tokens": 32768,
    "reasoning_levels": [],
    "input_micros_per_mtok": 2000000,
    "output_micros_per_mtok": 8000000,
    "cache_read_micros_per_mtok": 500000,
    "supports_prompt_cache": true,
    "supports_defer_loading": false,
    "modalities": { "image": true, "pdf": true, "audio": false, "video": false }
  }
}"#;

/// 轻量模型目录（编译期内嵌静态快照 + 可选外部 JSON 覆写，10 分钟可删）。
#[derive(Debug, Clone, Default)]
pub struct ModelCatalog {
    entries: BTreeMap<String, ModelCatalogEntry>,
}

impl ModelCatalog {
    /// 加载编译期内嵌的轻量 `models.dev` 快照。
    pub fn builtin() -> Self {
        let entries: BTreeMap<String, ModelCatalogEntry> =
            serde_json::from_str(BUILTIN_MODELS_DEV_JSON)
                .expect("builtin models.dev snapshot must be valid JSON");
        Self { entries }
    }

    /// 以显式注入的本地 JSON 文件覆写/扩充目录（例如 `~/.xylitol/models-dev.json`）。
    pub fn with_overlay_file(mut self, path: &Path) -> Result<Self, CatalogError> {
        let raw = std::fs::read_to_string(path)?;
        let overlay: BTreeMap<String, ModelCatalogEntry> = serde_json::from_str(&raw)?;
        for (k, v) in overlay {
            self.entries.insert(k, v);
        }
        Ok(self)
    }

    /// 显式插入或更新单条目录项。
    pub fn insert(&mut self, model_id: impl Into<String>, entry: ModelCatalogEntry) {
        self.entries.insert(model_id.into(), entry);
    }

    /// 按模型标识查找元数据（支持精确匹配与前缀归一）。
    pub fn get(&self, model_id: &str) -> Option<&ModelCatalogEntry> {
        self.entries.get(model_id).or_else(|| {
            model_id
                .rsplit_once('/')
                .and_then(|(_, suffix)| self.entries.get(suffix))
        })
    }

    /// 返回模型有效上下文窗口（配置覆写 > 目录值 > 默认保守兜底）。
    pub fn effective_window(&self, model_id: &str, override_window: Option<u64>) -> u64 {
        override_window
            .or_else(|| self.get(model_id).and_then(|e| e.context_window))
            .unwrap_or(DEFAULT_FALLBACK_CONTEXT_WINDOW)
    }

    /// 按微美元/百万令牌整数单价估算本次调用费用，杜绝浮点漂移。
    pub fn estimate_cost_micros(&self, model_id: &str, usage: &TokenUsage) -> u64 {
        let Some(entry) = self.get(model_id) else {
            return usage.cost_micros;
        };
        let scaled = |tokens: u64, rate: Option<u64>| -> u64 {
            let Some(price) = rate else { return 0 };
            ((u128::from(tokens) * u128::from(price)) / 1_000_000) as u64
        };
        scaled(usage.input_tokens, entry.input_micros_per_mtok)
            .saturating_add(scaled(usage.output_tokens, entry.output_micros_per_mtok))
            .saturating_add(scaled(
                usage.cache_read_tokens,
                entry.cache_read_micros_per_mtok,
            ))
            .saturating_add(scaled(
                usage.cache_write_tokens,
                entry.cache_write_micros_per_mtok,
            ))
    }
}
