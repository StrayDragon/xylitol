//! 基类模型提供方适配（OpenAI Responses + Anthropic Messages）、轻量 `models.dev` 目录、
//! 扁平开放 YAML 配置单、`[[EpochManifest]]` 确定性快照与 `[[ContextEpoch]]` 纯函数投影器。
//!
//! 本 crate 仅依赖 workspace 内的 `xylitol-sdk`，不引入存储、UI 或插件框架。

pub mod anthropic;
pub mod catalog;
pub mod config;
pub mod governance;
pub mod manifest;
pub mod openai;
pub mod profiles_builtin;
pub mod projector;

pub use crate::anthropic::{
    AnthropicMessagesProvider, AnthropicWireRequest, build_anthropic_wire_request,
};
pub use crate::catalog::{
    CatalogError, DEFAULT_FALLBACK_CONTEXT_WINDOW, ModelCatalog, ModelCatalogEntry,
};
pub use crate::config::{
    EffortEscalatorConfig, GovernanceConfig, ModelEntryConfig, PROVIDER_EXTENSIONS_NAMESPACE,
    ProfileConfig, ProfileToolsConfig, PromptCompilerConfig, ProviderConfigError, ProviderDialect,
    ProviderEndpointConfig, ProvidersConfigFile, ReasoningBreakerConfig, ResolvedModelConfig,
    ScopedBudgetGateConfig, WindowPolicyConfig, configured_context_window, configured_governance,
    configured_max_output_tokens, configured_profile_tools, configured_provider_options,
    configured_system_preamble, configured_window_policy, native_defer_loading_enabled,
};
pub use crate::governance::{
    CONVERGENCE_INSTRUCTION_LABEL, CompiledPrompt, PromptCompiler, ReasoningBreakerProvider,
    apply_effort_escalation,
};
pub use crate::manifest::{
    canonical_json_bytes, canonicalize_json_value, compute_tool_schema_digest, detect_epoch_drift,
    materialize_epoch_manifest,
};
pub use crate::openai::{OpenAiResponsesProvider, build_create_response};
pub use crate::profiles_builtin::{
    BUILTIN_K32_FLASH_PROFILE, builtin_k32_flash_governance, builtin_k32_flash_preamble,
    builtin_k32_flash_tools, builtin_models, builtin_profiles,
};
pub use crate::projector::{
    CONTEXT_DELTA_SNAPSHOT_KEY, CONTEXT_DELTA_SNAPSHOT_MAX_BYTES, DefaultWindowGuard,
    EpochProjector, WindowCompactionPlan, build_context_delta_snapshot, estimate_request_tokens,
    has_provider_native_compaction, project_messages_lossless,
};

use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::{EphemeralDelta, LlmRequest, LlmResponse, ModelProvider, ProviderError};

/// 极薄动态模型路由器：按 `req.fingerprint.model_id` 分发至对应基类 Provider，切模型无需重建内核。
pub struct ProviderRouter {
    backends: BTreeMap<String, Arc<dyn ModelProvider>>,
    model_routes: BTreeMap<String, String>,
    default_provider: String,
}

impl ProviderRouter {
    /// 直接以已装配的后端映射与路由表构造 `ProviderRouter`。
    pub fn new(
        backends: BTreeMap<String, Arc<dyn ModelProvider>>,
        model_routes: BTreeMap<String, String>,
        default_provider: impl Into<String>,
    ) -> Self {
        Self {
            backends,
            model_routes,
            default_provider: default_provider.into(),
        }
    }

    /// 从 YAML 配置单与可选环境变量查询函数构造完整 `ProviderRouter`。
    pub fn from_config<F>(
        cfg: &ProvidersConfigFile,
        catalog: Arc<ModelCatalog>,
        env_lookup: F,
    ) -> Result<Self, ProviderConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut backends: BTreeMap<String, Arc<dyn ModelProvider>> = BTreeMap::new();
        for (name, ep) in &cfg.providers {
            let api_key = match (&ep.api_key, &ep.api_key_env) {
                (Some(direct), _) => direct.clone(),
                (None, Some(env_name)) => env_lookup(env_name).ok_or_else(|| {
                    ProviderConfigError::MissingApiKey(name.clone(), env_name.clone())
                })?,
                (None, None) => String::new(),
            };
            let provider: Arc<dyn ModelProvider> = match ep.dialect {
                ProviderDialect::OpenAiResponses => {
                    let base = ep
                        .base_url
                        .clone()
                        .unwrap_or_else(|| "https://api.openai.com/v1".into());
                    Arc::new(OpenAiResponsesProvider::new(
                        name.clone(),
                        base,
                        api_key,
                        Arc::clone(&catalog),
                    ))
                }
                ProviderDialect::AnthropicMessages => {
                    let base = ep
                        .base_url
                        .clone()
                        .unwrap_or_else(|| "https://api.anthropic.com".into());
                    Arc::new(AnthropicMessagesProvider::new(
                        name.clone(),
                        base,
                        api_key,
                        Arc::clone(&catalog),
                    )?)
                }
            };
            backends.insert(name.clone(), provider);
        }

        Ok(Self {
            backends,
            model_routes: cfg.model_routes(),
            default_provider: cfg.default_provider.clone(),
        })
    }

    /// 解析目标模型将路由到的 Provider 名称。
    pub fn resolve_backend_name(&self, model_id: &str) -> &str {
        self.model_routes
            .get(model_id)
            .map(String::as_str)
            .unwrap_or(self.default_provider.as_str())
    }
}

#[async_trait]
impl ModelProvider for ProviderRouter {
    fn provider_id(&self) -> &str {
        "provider_router"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        let target = self.resolve_backend_name(&req.fingerprint.model_id);
        let backend = self.backends.get(target).ok_or_else(|| {
            ProviderError::Fatal(format!(
                "no provider backend registered for `{target}` (model `{}`)",
                req.fingerprint.model_id
            ))
        })?;
        backend.complete(req, delta_tx, cancel).await
    }
}
