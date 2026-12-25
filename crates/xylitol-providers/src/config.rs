//! 极简扁平 YAML 配置单解析：原生 `&anchor`/`*alias`、`like` 单跳继承、零配置 `neutral` 兜底与开放 `extensions` 透传。

use crate::catalog::{ModelCatalog, ModelModalities};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;
use xylitol_sdk::{BudgetPolicy, ContextEvolutionMode, HarnessConfigSnapshot, HookSpec};

/// `HarnessConfigSnapshot.extensions` 中供 `xylitol-providers` 与专题 04 `xylitol-mcp` 共享的标准命名空间键。
pub const PROVIDER_EXTENSIONS_NAMESPACE: &str = "xylitol.providers";

/// 读取配置快照中已解析的 `native_defer_loading` 布尔开关（供专题 04 `xylitol-mcp` 零耦合读取）。
pub fn native_defer_loading_enabled(config: &HarnessConfigSnapshot) -> bool {
    config
        .extensions
        .get(PROVIDER_EXTENSIONS_NAMESPACE)
        .and_then(|v| v.get("native_defer_loading"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// 读取配置快照中解析出的可选上下文窗口大小。
pub fn configured_context_window(config: &HarnessConfigSnapshot) -> Option<u64> {
    config
        .extensions
        .get(PROVIDER_EXTENSIONS_NAMESPACE)
        .and_then(|v| v.get("context_window"))
        .and_then(|v| v.as_u64())
}

/// 读取配置快照中解析出的窗口压力策略。
pub fn configured_window_policy(config: &HarnessConfigSnapshot) -> WindowPolicyConfig {
    config
        .extensions
        .get(PROVIDER_EXTENSIONS_NAMESPACE)
        .and_then(|v| v.get("window_policy"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// 读取配置快照中解析出的可选前置系统提示词。
pub fn configured_system_preamble(config: &HarnessConfigSnapshot) -> Option<String> {
    config
        .extensions
        .get(PROVIDER_EXTENSIONS_NAMESPACE)
        .and_then(|v| v.get("system_preamble"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// 读取配置快照中解析出的 `provider_options`。
pub fn configured_provider_options(
    config: &HarnessConfigSnapshot,
) -> BTreeMap<String, serde_json::Value> {
    config
        .extensions
        .get(PROVIDER_EXTENSIONS_NAMESPACE)
        .and_then(|v| v.get("provider_options"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// 读取配置快照中解析出的 `max_output_tokens`。
pub fn configured_max_output_tokens(config: &HarnessConfigSnapshot) -> Option<u32> {
    config
        .extensions
        .get(PROVIDER_EXTENSIONS_NAMESPACE)
        .and_then(|v| v.get("max_output_tokens"))
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok())
}

/// 读取配置快照中生效的思考强度档位（顶层通用键优先，其次回退厂商专属配置）。
pub fn configured_reasoning_effort(config: &HarnessConfigSnapshot) -> Option<String> {
    let options = configured_provider_options(config);
    let non_empty = |v: &serde_json::Value| {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    };
    if let Some(level) = options.get("reasoning_effort").and_then(non_empty) {
        return Some(level);
    }
    if let Some(openai) = options.get("openai")
        && let Some(level) = openai
            .get("reasoning")
            .and_then(|r| r.get("effort"))
            .or_else(|| openai.get("reasoning_effort"))
            .and_then(non_empty)
    {
        return Some(level);
    }
    if let Some(anthropic) = options.get("anthropic") {
        if anthropic
            .get("thinking")
            .and_then(|t| t.get("type"))
            .and_then(|v| v.as_str())
            .is_some_and(|t| t.eq_ignore_ascii_case("disabled"))
        {
            return Some("none".to_owned());
        }
        if let Some(level) = anthropic
            .get("output_config")
            .and_then(|c| c.get("effort"))
            .and_then(non_empty)
        {
            return Some(level);
        }
    }
    None
}

/// 将用户选中的思考强度写入 `extensions["xylitol.providers"].provider_options["reasoning_effort"]`，
/// 同时清除会与顶层键冲突的旧厂商专属思考字段。
pub fn apply_reasoning_effort_override(snapshot: &mut HarnessConfigSnapshot, effort: Option<&str>) {
    let Some(level) = effort.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let mut provider_options = configured_provider_options(snapshot);
    provider_options.insert(
        "reasoning_effort".to_owned(),
        serde_json::Value::String(level.to_owned()),
    );
    if let Some(serde_json::Value::Object(openai)) = provider_options.get_mut("openai") {
        openai.remove("reasoning_effort");
        if let Some(serde_json::Value::Object(reasoning)) = openai.get_mut("reasoning") {
            reasoning.remove("effort");
            if reasoning.is_empty() {
                openai.remove("reasoning");
            }
        }
    }
    if let Some(serde_json::Value::Object(anthropic)) = provider_options.get_mut("anthropic") {
        anthropic.remove("thinking");
        if let Some(serde_json::Value::Object(out_cfg)) = anthropic.get_mut("output_config") {
            out_cfg.remove("effort");
            if out_cfg.is_empty() {
                anthropic.remove("output_config");
            }
        }
    }
    let entry = snapshot
        .extensions
        .entry(PROVIDER_EXTENSIONS_NAMESPACE.to_owned())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if !entry.is_object() {
        *entry = serde_json::Value::Object(serde_json::Map::new());
    }
    if let Some(obj) = entry.as_object_mut() {
        obj.insert(
            "provider_options".to_owned(),
            serde_json::to_value(&provider_options).expect("provider_options serializable"),
        );
    }
}

/// 读取配置快照中解析出的 Profile 工具选装配置（缺失时返回空配置）。
pub fn configured_profile_tools(
    config: &HarnessConfigSnapshot,
) -> Result<ProfileToolsConfig, ProviderConfigError> {
    match config
        .extensions
        .get(PROVIDER_EXTENSIONS_NAMESPACE)
        .and_then(|v| v.get("tools"))
    {
        Some(value) => {
            serde_json::from_value(value.clone()).map_err(|err| ProviderConfigError::InvalidField {
                field: "tools".into(),
                message: err.to_string(),
            })
        }
        None => Ok(ProfileToolsConfig::default()),
    }
}

/// 配置单解析错误。
#[derive(Debug, Error)]
pub enum ProviderConfigError {
    #[error("yaml parse error: {0}")]
    Yaml(#[from] serde_yaml_ng::Error),
    #[error("cyclic `like` inheritance detected for model `{0}`")]
    CyclicLike(String),
    #[error("unknown profile `{0}` referenced by model `{1}`")]
    UnknownProfile(String, String),
    #[error("unsupported multi-hop `like` inheritance for profile `{0}`")]
    LikeChain(String),
    #[error("invalid provider configuration field `{field}`: {message}")]
    InvalidField { field: String, message: String },
    #[error("provider endpoint `{0}` not configured")]
    MissingProvider(String),
    #[error("missing api key for provider `{0}` (env `{1}`)")]
    MissingApiKey(String, String),
    #[error("provider init error: {0}")]
    ProviderInit(String),
}

/// 基类 API 协议族。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderDialect {
    #[serde(rename = "openai_responses")]
    OpenAiResponses,
    #[serde(rename = "anthropic_messages")]
    AnthropicMessages,
}

/// 单个基类 Provider 端点配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderEndpointConfig {
    pub dialect: ProviderDialect,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub api_key_env: Option<String>,
}

/// OT2 窗口压力策略配置（10 分钟可删）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowPolicyConfig {
    #[serde(default = "default_clear_ratio")]
    pub clear_ratio: f64,
    #[serde(default = "default_compact_ratio")]
    pub compact_ratio: f64,
    #[serde(default = "default_emergency_compact_ratio")]
    pub emergency_compact_ratio: f64,
    #[serde(default = "default_keep_recent_steps")]
    pub keep_recent_steps: usize,
    #[serde(default = "default_max_consecutive_compactions")]
    pub max_consecutive_compactions: u32,
    #[serde(default)]
    pub expose_meter: bool,
}

/// Profile 工具选装配置：按线协议名包含/排除并映射到底层插件版本。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileToolsConfig {
    /// 允许暴露给模型的干净线协议工具名。
    pub include: Vec<String>,
    /// 显式排除的工具名，优先级高于 `include`。
    pub exclude: Vec<String>,
    /// `wire_name -> plugin_id@version|latest` 映射。
    pub wire_map: BTreeMap<String, String>,
    /// `wire_name -> 纯文案覆写` 映射，严禁修改工具 Schema 结构。
    pub overrides: BTreeMap<String, ToolCopyOverride>,
}

/// 受控工具文案覆写：仅允许替换/追加描述与更新既有参数描述。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolCopyOverride {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub description_append: Option<String>,
    #[serde(default)]
    pub param_descriptions: BTreeMap<String, String>,
}

/// 内置默认预设名（`neutral` 作为同义别名保留）。
pub const UNIVERSAL_PROFILE_NAME: &str = "universal";
/// 内置默认预设的同义别名。
pub const NEUTRAL_PROFILE_ALIAS: &str = "neutral";
/// 内置极简前沿预设名。
pub const FRONTIER_MINIMAL_PROFILE_NAME: &str = "frontier-minimal";
/// 零配置默认 Anthropic 模型。
pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-sonnet-4-6";
/// 零配置默认 OpenAI 模型。
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-5.4";

fn universal_profile() -> ProfileConfig {
    ProfileConfig {
        context_mode: Some(ContextEvolutionMode::Neutral),
        window_policy: Some(WindowPolicyConfig::default()),
        ..ProfileConfig::default()
    }
}

fn frontier_minimal_profile() -> ProfileConfig {
    ProfileConfig {
        context_mode: Some(ContextEvolutionMode::Frontier),
        window_policy: Some(WindowPolicyConfig {
            expose_meter: true,
            emergency_compact_ratio: 0.92,
            ..WindowPolicyConfig::default()
        }),
        ..ProfileConfig::default()
    }
}

/// 返回内置通用/极简预设（零模型版本特定调参矩阵）。
pub fn builtin_profiles() -> BTreeMap<String, ProfileConfig> {
    let mut profiles = BTreeMap::new();
    profiles.insert(UNIVERSAL_PROFILE_NAME.to_owned(), universal_profile());
    profiles.insert(
        FRONTIER_MINIMAL_PROFILE_NAME.to_owned(),
        frontier_minimal_profile(),
    );
    profiles
}

/// 解析内置预设名；`neutral` 作为 `universal` 的同义别名。
pub fn builtin_profile(profile_name: &str) -> Option<ProfileConfig> {
    match profile_name {
        UNIVERSAL_PROFILE_NAME | NEUTRAL_PROFILE_ALIAS => Some(universal_profile()),
        FRONTIER_MINIMAL_PROFILE_NAME => Some(frontier_minimal_profile()),
        _ => None,
    }
}

/// 按模型名前缀推断零配置默认 Provider（`claude-*` → anthropic，`gpt-*`/`o*` → openai）。
pub fn infer_provider_for_model(model_id: &str) -> &'static str {
    let trimmed = model_id.trim();
    let normalized = trimmed
        .rsplit_once('/')
        .map(|(_, suffix)| suffix)
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    if normalized.starts_with("claude-") {
        "anthropic"
    } else if normalized.starts_with("gpt-") || normalized.starts_with('o') {
        "openai"
    } else {
        "anthropic"
    }
}

fn default_clear_ratio() -> f64 {
    0.72
}

fn default_compact_ratio() -> f64 {
    0.82
}

fn default_emergency_compact_ratio() -> f64 {
    0.92
}

fn default_keep_recent_steps() -> usize {
    4
}

fn default_max_consecutive_compactions() -> u32 {
    3
}

impl Default for WindowPolicyConfig {
    fn default() -> Self {
        Self {
            clear_ratio: default_clear_ratio(),
            compact_ratio: default_compact_ratio(),
            emergency_compact_ratio: default_emergency_compact_ratio(),
            keep_recent_steps: default_keep_recent_steps(),
            max_consecutive_compactions: default_max_consecutive_compactions(),
            expose_meter: false,
        }
    }
}

/// Profile 配置档定义（`neutral` / `frontier` / `guided` 或自定义档）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfileConfig {
    #[serde(default)]
    pub like: Option<String>,
    #[serde(default)]
    pub context_mode: Option<ContextEvolutionMode>,
    #[serde(default)]
    pub budget: Option<BudgetPolicy>,
    #[serde(default)]
    pub system_preamble: Option<String>,
    #[serde(default)]
    pub window_policy: Option<WindowPolicyConfig>,
    #[serde(default)]
    pub provider_options: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub tools: Option<ProfileToolsConfig>,
    #[serde(default)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

/// 单模型条目配置（支持单跳 `like` 继承与局部覆写）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelEntryConfig {
    #[serde(default)]
    pub like: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub reasoning_levels: Option<Vec<String>>,
    #[serde(default)]
    pub provider_options: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    pub modalities: Option<ModelModalities>,
}

/// 顶层扁平 YAML 配置单结构。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProvidersConfigFile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub default_provider: String,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderEndpointConfig>,
    #[serde(default)]
    pub profiles: BTreeMap<String, ProfileConfig>,
    #[serde(default)]
    pub models: BTreeMap<String, ModelEntryConfig>,
    #[serde(default)]
    pub hooks: Vec<HookSpec>,
    #[serde(default)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

fn default_schema_version() -> u32 {
    1
}

/// 解析后的单模型生效配置及规范化 `HarnessConfigSnapshot`。
#[derive(Debug, Clone)]
pub struct ResolvedModelConfig {
    pub model_id: String,
    pub provider_name: String,
    pub profile_name: String,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u32>,
    pub native_defer_loading: bool,
    pub window_policy: WindowPolicyConfig,
    pub system_preamble: String,
    pub provider_options: BTreeMap<String, serde_json::Value>,
    pub snapshot: HarnessConfigSnapshot,
}

impl ProvidersConfigFile {
    /// 从 YAML 文本解析配置单（支持原生 `&anchor`/`*alias`，未知顶层辅助锚点键自动忽略）。
    pub fn from_yaml_str(raw: &str) -> Result<Self, ProviderConfigError> {
        let cfg: Self = serde_yaml_ng::from_str(raw)?;
        Ok(cfg)
    }

    /// 构造内置零配置默认单：声明 anthropic/openai 两端点并按环境 Key 与显式模型选择默认模型。
    pub fn zero_config_default<F>(env_lookup: F, model_override: Option<&str>) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut providers = BTreeMap::new();
        providers.insert(
            "anthropic".to_owned(),
            ProviderEndpointConfig {
                dialect: ProviderDialect::AnthropicMessages,
                base_url: None,
                api_key: None,
                api_key_env: Some("ANTHROPIC_API_KEY".to_owned()),
            },
        );
        providers.insert(
            "openai".to_owned(),
            ProviderEndpointConfig {
                dialect: ProviderDialect::OpenAiResponses,
                base_url: None,
                api_key: None,
                api_key_env: Some("OPENAI_API_KEY".to_owned()),
            },
        );

        let mut models = BTreeMap::new();
        models.insert(
            DEFAULT_ANTHROPIC_MODEL.to_owned(),
            ModelEntryConfig {
                provider: Some("anthropic".to_owned()),
                profile: Some(UNIVERSAL_PROFILE_NAME.to_owned()),
                ..ModelEntryConfig::default()
            },
        );
        models.insert(
            DEFAULT_OPENAI_MODEL.to_owned(),
            ModelEntryConfig {
                provider: Some("openai".to_owned()),
                profile: Some(UNIVERSAL_PROFILE_NAME.to_owned()),
                ..ModelEntryConfig::default()
            },
        );

        let has_key = |name: &str| env_lookup(name).is_some_and(|key| !key.trim().is_empty());
        let (default_model, default_provider) = match model_override
            .map(str::trim)
            .filter(|model| !model.is_empty())
        {
            Some(model) => {
                let provider = infer_provider_for_model(model);
                models
                    .entry(model.to_owned())
                    .or_insert_with(|| ModelEntryConfig {
                        provider: Some(provider.to_owned()),
                        profile: Some(UNIVERSAL_PROFILE_NAME.to_owned()),
                        ..ModelEntryConfig::default()
                    });
                (model.to_owned(), provider.to_owned())
            }
            None if has_key("ANTHROPIC_API_KEY") => {
                (DEFAULT_ANTHROPIC_MODEL.to_owned(), "anthropic".to_owned())
            }
            None if has_key("OPENAI_API_KEY") => {
                (DEFAULT_OPENAI_MODEL.to_owned(), "openai".to_owned())
            }
            None => (DEFAULT_ANTHROPIC_MODEL.to_owned(), "anthropic".to_owned()),
        };

        Self {
            schema_version: 1,
            default_provider,
            default_model: Some(default_model),
            providers,
            profiles: builtin_profiles(),
            models,
            hooks: Vec::new(),
            extensions: BTreeMap::new(),
        }
    }

    /// 以更高优先级配置层覆盖当前配置单：容器按 key 覆盖、hooks 追加、extensions 深合并。
    pub fn merge_layer(&mut self, overlay: &ProvidersConfigFile) {
        if overlay.schema_version != 0 {
            self.schema_version = overlay.schema_version;
        }
        if !overlay.default_provider.is_empty() {
            self.default_provider = overlay.default_provider.clone();
        }
        if overlay.default_model.is_some() {
            self.default_model = overlay.default_model.clone();
        }
        for (name, endpoint) in &overlay.providers {
            self.providers.insert(name.clone(), endpoint.clone());
        }
        for (name, profile) in &overlay.profiles {
            self.profiles.insert(name.clone(), profile.clone());
        }
        for (model_id, model) in &overlay.models {
            self.models.insert(model_id.clone(), model.clone());
        }
        self.hooks.extend(overlay.hooks.clone());
        merge_json_maps(&mut self.extensions, &overlay.extensions);
    }

    /// 解析模型输入模态能力位：YAML 显式覆写 > `like` 目标覆写 > 内置目录（含 `like` 回退） > 默认全部关闭。
    pub fn resolve_model_modalities(
        &self,
        model_id: &str,
        catalog: &ModelCatalog,
    ) -> ModelModalities {
        let mut like_target: Option<&str> = None;
        if let Some(entry) = self.models.get(model_id) {
            if let Some(modalities) = &entry.modalities {
                return modalities.clone();
            }
            if let Some(target) = entry.like.as_deref() {
                like_target = Some(target);
                if let Some(like_modalities) = self
                    .models
                    .get(target)
                    .and_then(|like_entry| like_entry.modalities.as_ref())
                {
                    return like_modalities.clone();
                }
            }
        }
        catalog
            .get(model_id)
            .or_else(|| like_target.and_then(|target| catalog.get(target)))
            .map(|entry| entry.modalities.clone())
            .unwrap_or_default()
    }

    /// 解析模型展示名：YAML 显式覆写 > `like` 目标覆写 > 内置目录（含 `like` 回退）。
    pub fn resolve_model_display_name(
        &self,
        model_id: &str,
        catalog: &ModelCatalog,
    ) -> Option<String> {
        let normalize = |opt: Option<&String>| {
            opt.map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        };
        let mut like_target: Option<&str> = None;
        if let Some(entry) = self.models.get(model_id) {
            if let Some(name) = normalize(entry.display_name.as_ref()) {
                return Some(name);
            }
            if let Some(target) = entry.like.as_deref() {
                like_target = Some(target);
                if let Some(name) = self
                    .models
                    .get(target)
                    .and_then(|like_entry| normalize(like_entry.display_name.as_ref()))
                {
                    return Some(name);
                }
            }
        }
        catalog
            .get(model_id)
            .and_then(|entry| normalize(entry.display_name.as_ref()))
            .or_else(|| {
                like_target
                    .and_then(|target| catalog.get(target))
                    .and_then(|entry| normalize(entry.display_name.as_ref()))
            })
    }

    /// 解析模型支持的思考强度档位列表：YAML 显式覆写 > `like` 目标覆写 > 内置目录（含 `like` 回退） > 空列表。
    pub fn resolve_model_reasoning_levels(
        &self,
        model_id: &str,
        catalog: &ModelCatalog,
    ) -> Vec<String> {
        let mut like_target: Option<&str> = None;
        if let Some(entry) = self.models.get(model_id) {
            if let Some(levels) = &entry.reasoning_levels {
                return levels.clone();
            }
            if let Some(target) = entry.like.as_deref() {
                like_target = Some(target);
                if let Some(levels) = self
                    .models
                    .get(target)
                    .and_then(|like_entry| like_entry.reasoning_levels.as_ref())
                {
                    return levels.clone();
                }
            }
        }
        catalog
            .get(model_id)
            .or_else(|| like_target.and_then(|target| catalog.get(target)))
            .map(|entry| entry.reasoning_levels.clone())
            .unwrap_or_default()
    }

    /// 解析指定 `model_id` 的完整生效配置；未收录模型零报错落入 `neutral` 档。
    pub fn resolve_model(
        &self,
        model_id: &str,
        catalog: &ModelCatalog,
    ) -> Result<ResolvedModelConfig, ProviderConfigError> {
        let entry = self.models.get(model_id);
        let base_entry = match entry.and_then(|e| e.like.as_deref()) {
            Some(target) => {
                if target == model_id {
                    return Err(ProviderConfigError::CyclicLike(model_id.to_owned()));
                }
                if let Some(target_entry) = self.models.get(target)
                    && target_entry.like.as_deref() == Some(model_id)
                {
                    return Err(ProviderConfigError::CyclicLike(model_id.to_owned()));
                }
                Some((target, self.models.get(target)))
            }
            None => None,
        };

        let like_target_id = base_entry.map(|(t, _)| t);
        let like_entry = base_entry.and_then(|(_, opt)| opt);

        let profile_name = entry
            .and_then(|e| e.profile.clone())
            .or_else(|| like_entry.and_then(|e| e.profile.clone()))
            .unwrap_or_else(|| "neutral".to_owned());

        let profile = self.resolve_profile(&profile_name, model_id)?;
        let mut extensions = self.extensions.clone();
        merge_json_maps(&mut extensions, &profile.extensions);

        let provider_name = entry
            .and_then(|e| e.provider.clone())
            .or_else(|| like_entry.and_then(|e| e.provider.clone()))
            .unwrap_or_else(|| self.default_provider.clone());

        let catalog_entry = catalog
            .get(model_id)
            .or_else(|| like_target_id.and_then(|t| catalog.get(t)));

        let context_window = entry
            .and_then(|e| e.context_window)
            .or_else(|| like_entry.and_then(|e| e.context_window))
            .or_else(|| catalog_entry.and_then(|c| c.context_window));

        let max_output_tokens = entry
            .and_then(|e| e.max_output_tokens)
            .or_else(|| like_entry.and_then(|e| e.max_output_tokens))
            .or_else(|| catalog_entry.and_then(|c| c.max_output_tokens));

        let mut provider_options = profile.provider_options.clone();
        if let Some(le) = like_entry {
            merge_json_maps(&mut provider_options, &le.provider_options);
        }
        if let Some(e) = entry {
            merge_json_maps(&mut provider_options, &e.provider_options);
        }

        let native_defer_loading = extract_native_defer_loading(&provider_options);
        let context_mode = profile
            .context_mode
            .unwrap_or(ContextEvolutionMode::Neutral);
        let budget = profile.budget.unwrap_or_default();
        let window_policy = profile.window_policy.unwrap_or_default();
        let system_preamble = profile.system_preamble.unwrap_or_default();
        let tools = profile.tools.clone();

        // ~keep 将 providers 策略参数与 native_defer_loading 统一写入 extensions["xylitol.providers"]，零改动 SDK 且 10 分钟可删。
        let mut provider_ext = serde_json::Map::new();
        provider_ext.insert(
            "native_defer_loading".into(),
            serde_json::Value::Bool(native_defer_loading),
        );
        if let Some(win) = context_window {
            provider_ext.insert("context_window".into(), serde_json::json!(win));
        }
        if let Some(max_out) = max_output_tokens {
            provider_ext.insert("max_output_tokens".into(), serde_json::json!(max_out));
        }
        provider_ext.insert(
            "window_policy".into(),
            serde_json::to_value(&window_policy).expect("window_policy serializable"),
        );
        if !system_preamble.is_empty() {
            provider_ext.insert(
                "system_preamble".into(),
                serde_json::Value::String(system_preamble.clone()),
            );
        }
        if !provider_options.is_empty() {
            provider_ext.insert(
                "provider_options".into(),
                serde_json::to_value(&provider_options).expect("provider_options serializable"),
            );
        }
        if let Some(tools) = &tools {
            provider_ext.insert(
                "tools".into(),
                serde_json::to_value(tools).expect("profile tools serializable"),
            );
        }
        extensions.insert(
            PROVIDER_EXTENSIONS_NAMESPACE.into(),
            serde_json::Value::Object(provider_ext),
        );

        let snapshot = HarnessConfigSnapshot {
            schema_version: self.schema_version,
            profile_name: profile_name.clone(),
            model_id: model_id.to_owned(),
            context_mode,
            budget,
            hooks: self.hooks.clone(),
            extensions,
        };

        Ok(ResolvedModelConfig {
            model_id: model_id.to_owned(),
            provider_name,
            profile_name,
            context_window,
            max_output_tokens,
            native_defer_loading,
            window_policy,
            system_preamble,
            provider_options,
            snapshot,
        })
    }

    /// 导出显式声明的 `model_id -> provider_name` 路由表，供 `ProviderRouter` 使用。
    pub fn model_routes(&self) -> BTreeMap<String, String> {
        let mut routes = BTreeMap::new();
        for (model_id, entry) in &self.models {
            if let Some(provider) = &entry.provider {
                routes.insert(model_id.clone(), provider.clone());
            } else if let Some(like_id) = &entry.like
                && let Some(target) = self.models.get(like_id)
                && let Some(provider) = &target.provider
            {
                routes.insert(model_id.clone(), provider.clone());
            }
        }
        routes
    }

    fn resolve_profile(
        &self,
        profile_name: &str,
        model_id: &str,
    ) -> Result<ProfileConfig, ProviderConfigError> {
        let raw = match self.profiles.get(profile_name).cloned() {
            Some(profile) => profile,
            None if builtin_profile(profile_name).is_some() => {
                builtin_profile(profile_name).expect("checked builtin profile")
            }
            None => {
                return Err(ProviderConfigError::UnknownProfile(
                    profile_name.to_owned(),
                    model_id.to_owned(),
                ));
            }
        };
        let Some(target_name) = raw.like.clone() else {
            return Ok(raw);
        };
        if target_name == profile_name {
            return Err(ProviderConfigError::CyclicLike(model_id.to_owned()));
        }
        let target = match self.profiles.get(&target_name).cloned() {
            Some(profile) => profile,
            None if builtin_profile(&target_name).is_some() => {
                builtin_profile(&target_name).expect("checked builtin profile")
            }
            None => {
                return Err(ProviderConfigError::UnknownProfile(
                    target_name,
                    model_id.to_owned(),
                ));
            }
        };
        if target.like.is_some() {
            return Err(ProviderConfigError::LikeChain(profile_name.to_owned()));
        }
        Ok(merge_profile(target, raw))
    }
}

fn merge_profile(base: ProfileConfig, overlay: ProfileConfig) -> ProfileConfig {
    let mut provider_options = base.provider_options;
    merge_json_maps(&mut provider_options, &overlay.provider_options);
    let mut extensions = base.extensions;
    merge_json_maps(&mut extensions, &overlay.extensions);
    ProfileConfig {
        like: None,
        context_mode: overlay.context_mode.or(base.context_mode),
        budget: overlay.budget.or(base.budget),
        system_preamble: overlay.system_preamble.or(base.system_preamble),
        window_policy: overlay.window_policy.or(base.window_policy),
        provider_options,
        tools: overlay.tools.or(base.tools),
        extensions,
    }
}

fn merge_json_maps(
    target: &mut BTreeMap<String, serde_json::Value>,
    overlay: &BTreeMap<String, serde_json::Value>,
) {
    for (k, v) in overlay {
        match (target.get_mut(k), v) {
            (Some(serde_json::Value::Object(dst)), serde_json::Value::Object(src)) => {
                for (sk, sv) in src {
                    dst.insert(sk.clone(), sv.clone());
                }
            }
            _ => {
                target.insert(k.clone(), v.clone());
            }
        }
    }
}

fn extract_native_defer_loading(provider_options: &BTreeMap<String, serde_json::Value>) -> bool {
    if let Some(flag) = provider_options
        .get("native_defer_loading")
        .and_then(|v| v.as_bool())
    {
        return flag;
    }
    provider_options
        .values()
        .find_map(|v| v.get("native_defer_loading").and_then(|b| b.as_bool()))
        .unwrap_or(false)
}
