//! 极简扁平 YAML 配置单解析：原生 `&anchor`/`*alias`、`like` 单跳继承、零配置 `neutral` 兜底与开放 `extensions` 透传。

use crate::catalog::ModelCatalog;
use crate::profiles_builtin::{builtin_models, builtin_profiles};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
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

/// 读取配置快照中解析出的治理套件配置（缺失时返回默认全关配置）。
pub fn configured_governance(
    config: &HarnessConfigSnapshot,
) -> Result<GovernanceConfig, ProviderConfigError> {
    match config
        .extensions
        .get(PROVIDER_EXTENSIONS_NAMESPACE)
        .and_then(|v| v.get("governance"))
    {
        Some(value) => {
            serde_json::from_value(value.clone()).map_err(|err| ProviderConfigError::InvalidField {
                field: "governance".into(),
                message: err.to_string(),
            })
        }
        None => Ok(GovernanceConfig::default()),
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
}

/// 推理档位升级策略配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EffortEscalatorConfig {
    pub base_effort: String,
    pub escalated_effort: String,
    pub consecutive_tool_errors: u32,
    pub escalate_on_hook_failure: bool,
}

impl Default for EffortEscalatorConfig {
    fn default() -> Self {
        Self {
            base_effort: "low".into(),
            escalated_effort: "high".into(),
            consecutive_tool_errors: 2,
            escalate_on_hook_failure: true,
        }
    }
}

/// 推理死循环熔断与降档补采配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReasoningBreakerConfig {
    pub enabled: bool,
    pub max_reasoning_chars_without_output: usize,
    pub max_reflection_markers: usize,
    pub repeat_window_chars: usize,
    pub repeat_threshold: usize,
    pub convergence_max_output_tokens: u32,
}

impl Default for ReasoningBreakerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_reasoning_chars_without_output: 4096,
            max_reflection_markers: 6,
            repeat_window_chars: 120,
            repeat_threshold: 3,
            convergence_max_output_tokens: 1024,
        }
    }
}

/// 只读探索配额与路径白名单配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScopedBudgetGateConfig {
    pub enabled: bool,
    pub max_readonly_calls_per_turn: usize,
    pub allowed_extra_roots: Vec<PathBuf>,
}

impl Default for ScopedBudgetGateConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_readonly_calls_per_turn: 12,
            allowed_extra_roots: Vec::new(),
        }
    }
}

/// 可选提示词编译扩展配置（默认关闭，零 RTT）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptCompilerConfig {
    pub enabled: bool,
}

/// Profile 级治理套件总开关组合。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GovernanceConfig {
    pub effort_escalator: Option<EffortEscalatorConfig>,
    pub reasoning_breaker: Option<ReasoningBreakerConfig>,
    pub scoped_budget_gate: Option<ScopedBudgetGateConfig>,
    pub prompt_compiler: Option<PromptCompilerConfig>,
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

impl Default for WindowPolicyConfig {
    fn default() -> Self {
        Self {
            clear_ratio: default_clear_ratio(),
            compact_ratio: default_compact_ratio(),
            emergency_compact_ratio: default_emergency_compact_ratio(),
            keep_recent_steps: default_keep_recent_steps(),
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
    pub governance: Option<GovernanceConfig>,
}

/// 单模型条目配置（支持单跳 `like` 继承与局部覆写）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelEntryConfig {
    #[serde(default)]
    pub like: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub provider_options: BTreeMap<String, serde_json::Value>,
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

    /// 解析指定 `model_id` 的完整生效配置；未收录模型零报错落入 `neutral` 档。
    pub fn resolve_model(
        &self,
        model_id: &str,
        catalog: &ModelCatalog,
    ) -> Result<ResolvedModelConfig, ProviderConfigError> {
        let builtin_models_map = builtin_models();
        let entry = self
            .models
            .get(model_id)
            .or_else(|| builtin_models_map.get(model_id));
        let base_entry = match entry.and_then(|e| e.like.as_deref()) {
            Some(target) => {
                if target == model_id {
                    return Err(ProviderConfigError::CyclicLike(model_id.to_owned()));
                }
                if let Some(target_entry) = self
                    .models
                    .get(target)
                    .or_else(|| builtin_models_map.get(target))
                    && target_entry.like.as_deref() == Some(model_id)
                {
                    return Err(ProviderConfigError::CyclicLike(model_id.to_owned()));
                }
                Some((
                    target,
                    self.models
                        .get(target)
                        .or_else(|| builtin_models_map.get(target)),
                ))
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
        let governance = profile.governance.clone();

        // ~keep 将 providers 策略参数与 native_defer_loading 统一写入 extensions["xylitol.providers"]，零改动 SDK 且 10 分钟可删。
        let mut extensions = self.extensions.clone();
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
        if let Some(governance) = &governance {
            provider_ext.insert(
                "governance".into(),
                serde_json::to_value(governance).expect("profile governance serializable"),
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
        let raw = match self
            .profiles
            .get(profile_name)
            .cloned()
            .or_else(|| builtin_profiles().remove(profile_name))
        {
            Some(profile) => profile,
            None if profile_name == "neutral" => ProfileConfig::default(),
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
        let target = match self
            .profiles
            .get(&target_name)
            .cloned()
            .or_else(|| builtin_profiles().remove(&target_name))
        {
            Some(profile) => profile,
            None if target_name == "neutral" => ProfileConfig::default(),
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
    ProfileConfig {
        like: None,
        context_mode: overlay.context_mode.or(base.context_mode),
        budget: overlay.budget.or(base.budget),
        system_preamble: overlay.system_preamble.or(base.system_preamble),
        window_policy: overlay.window_policy.or(base.window_policy),
        provider_options,
        tools: overlay.tools.or(base.tools),
        governance: overlay.governance.or(base.governance),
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
