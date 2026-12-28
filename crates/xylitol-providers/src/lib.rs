//! 基类模型提供方适配（OpenAI Responses + Anthropic Messages）、轻量 `models.dev` 目录、
//! 扁平开放 YAML 配置单、`[[EpochManifest]]` 确定性快照与 `[[ContextEpoch]]` 纯函数投影器。
//!
//! 本 crate 仅依赖 workspace 内的 `xylitol-sdk`，不引入存储、UI 或插件框架。

pub mod anthropic;
pub mod catalog;
pub mod compaction;
pub mod compaction_eval;
pub mod compaction_runtime;
pub mod config;
pub mod manifest;
pub mod normalize;
pub mod openai;
pub mod packages;
pub mod projector;

pub use crate::anthropic::{
    AnthropicMessagesProvider, AnthropicWireRequest, build_anthropic_wire_request,
};
pub use crate::catalog::{
    CatalogError, DEFAULT_FALLBACK_CONTEXT_WINDOW, ModelCatalog, ModelCatalogEntry, ModelModalities,
};
pub use crate::compaction::{
    COMPACTION_AUDIT_CAS_KEY, COMPACTION_CONFIG_EXTENSION_KEY, COMPACTION_METADATA_KEY,
    COMPACTION_POLICY_ID, COMPACTION_POLICY_VERSION, COMPACTION_TOOL_UNAVAILABLE_NOTE,
    COMPACTION_USER_INSTRUCTION, CompactionAudit, CompactionAuditResponse, CompactionAuditReview,
    CompactionAuditRound, CompactionError, CompactionInput, CompactionOutput, CompactionPlan,
    CompactionPlanningContext, CompactionPolicy, CompactionPolicyConfig, CompactionReview,
    CompactionToolAdvice, CompactionToolDecision, CompactionToolPolicy, CompactionTrigger,
    DEFAULT_MAX_REVIEW_RETRIES, DEFAULT_MAX_TOOL_CALLS, DEFAULT_MAX_TOOL_ROUNDS,
    DEFAULT_RETAINED_USER_TURNS, DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS,
    DEFAULT_SUMMARY_TIMEOUT_SECONDS, MAX_EPHEMERAL_TOOL_RESULT_CHARS,
    MIN_SHRINK_PROOF_BEFORE_TOKENS, MIN_SUMMARY_OUTPUT_TOKENS, PrefixForkPolicy, RetainedUserTurn,
    SUMMARY_PREVIEW_MAX_CHARS, SharedCompactionPolicy, build_compaction_tail_prompt,
    compaction_metadata, estimate_facts_tokens, estimate_text_tokens, extract_recent_user_turns,
    previous_summary_from_rollup, render_compacted_rehydration_context, render_fact_transcript,
    render_handoff, tighten_compaction_tool_policy,
};
pub use crate::compaction_eval::{
    CompactionEvalCase, CompactionEvalReply, CompactionEvalReport, CompactionEvalVariant,
    EVAL_SUMMARY, SimulatedReadOnlyToolRuntime, builtin_compaction_eval_cases,
    render_compaction_eval_markdown, run_builtin_compaction_eval, run_compaction_eval_case,
};
pub use crate::compaction_runtime::{
    CompactionRuntime, CompactionToolOutput, CompactionToolRuntime, SharedCompactionRuntime,
    SharedCompactionToolRuntime, compaction_prefix_hash, default_policy, default_policy_id,
    shared_compaction_runtime,
};
pub use crate::config::{
    DEFAULT_ANTHROPIC_MODEL, DEFAULT_OPENAI_MODEL, FRONTIER_MINIMAL_PROFILE_NAME, ModelEntryConfig,
    NEUTRAL_PROFILE_ALIAS, PROVIDER_EXTENSIONS_NAMESPACE, ProfileConfig, ProfileToolsConfig,
    ProviderConfigError, ProviderDialect, ProviderEndpointConfig, ProvidersConfigFile,
    ResolvedModelConfig, ToolCopyOverride, UNIVERSAL_PROFILE_NAME, WindowPolicyConfig,
    apply_reasoning_effort_override, builtin_profile, builtin_profiles, configured_context_window,
    configured_max_output_tokens, configured_profile_tools, configured_provider_options,
    configured_reasoning_effort, configured_system_preamble, configured_window_policy,
    infer_provider_for_model, native_defer_loading_enabled,
};
pub use crate::manifest::{
    canonical_json_bytes, canonicalize_json_value, compute_tool_schema_digest, detect_epoch_drift,
    materialize_epoch_manifest,
};
pub use crate::normalize::{
    normalize_messages_for_dialect, normalize_messages_for_dialect_with_prefix,
    normalize_request_messages, strip_foreign_provider_options,
};
pub use crate::openai::{OpenAiResponsesProvider, build_create_response};
pub use crate::packages::{
    MODEL_PACKAGE_SCHEMA_VERSION, ModelPluginPackage, PackageError, apply_packages,
    discover_model_packages, package_tools_dirs,
};
pub use crate::projector::{
    COMPACTION_STREAK_KEY, CONTEXT_DELTA_SNAPSHOT_KEY, CONTEXT_DELTA_SNAPSHOT_MAX_BYTES,
    DefaultWindowGuard, EpochProjector, WindowCompactionPlan, build_context_delta_snapshot,
    estimate_request_tokens, has_provider_native_compaction, project_messages_lossless,
};

use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::{
    CasStore, EphemeralDelta, LlmRequest, LlmResponse, ModelProvider, ProviderError,
};

/// Provider 后端可用性：缺 Key 时仅记录原因，不阻断宿主启动。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProviderAvailability {
    Ready,
    MissingApiKey { env_var: String },
}

impl ProviderAvailability {
    /// 后端是否可直接调用。
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }
}

/// 为不可用 Provider 生成可复制的一行配置指引；可用时返回 `None`。
pub fn unavailable_provider_hint(
    provider_name: &str,
    availability: &ProviderAvailability,
) -> Option<String> {
    match availability {
        ProviderAvailability::Ready => None,
        ProviderAvailability::MissingApiKey { env_var } => Some(format!(
            "provider {provider_name} is unavailable: missing {env_var}; run: export {env_var}=<your-key> or set providers.{provider_name}.api_key in ~/.xylitol/config.yaml"
        )),
    }
}

/// 极薄动态模型路由器：按 `req.fingerprint.model_id` 分发至对应基类 Provider，切模型无需重建内核。
pub struct ProviderRouter {
    backends: BTreeMap<String, Arc<dyn ModelProvider>>,
    backend_dialects: BTreeMap<String, ProviderDialect>,
    model_routes: BTreeMap<String, String>,
    default_provider: String,
    availability: BTreeMap<String, ProviderAvailability>,
}

impl ProviderRouter {
    /// 直接以已装配的后端映射与路由表构造 `ProviderRouter`。
    pub fn new(
        backends: BTreeMap<String, Arc<dyn ModelProvider>>,
        model_routes: BTreeMap<String, String>,
        default_provider: impl Into<String>,
    ) -> Self {
        let availability = backends
            .keys()
            .map(|name| (name.clone(), ProviderAvailability::Ready))
            .collect();
        Self {
            backends,
            backend_dialects: BTreeMap::new(),
            model_routes,
            default_provider: default_provider.into(),
            availability,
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
        let router = Self::from_config_lenient(cfg, catalog, env_lookup)?;
        for (name, availability) in &router.availability {
            if let ProviderAvailability::MissingApiKey { env_var } = availability {
                return Err(ProviderConfigError::MissingApiKey(
                    name.clone(),
                    env_var.clone(),
                ));
            }
        }
        Ok(router)
    }

    /// 宽松构造：缺 Key 的 Provider 记录在 `availability()` 中并跳过后端装配。
    pub fn from_config_lenient<F>(
        cfg: &ProvidersConfigFile,
        catalog: Arc<ModelCatalog>,
        env_lookup: F,
    ) -> Result<Self, ProviderConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        Self::from_config_lenient_with_cas_slot(cfg, catalog, env_lookup, Arc::new(OnceLock::new()))
    }

    /// 宽松构造并共享调用方 CAS 槽位：宿主装配完成后再延迟填充真实 `CasStore`。
    pub fn from_config_lenient_with_cas_slot<F>(
        cfg: &ProvidersConfigFile,
        catalog: Arc<ModelCatalog>,
        env_lookup: F,
        cas_slot: Arc<OnceLock<Arc<dyn CasStore>>>,
    ) -> Result<Self, ProviderConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let effective_catalog = effective_catalog_for_router(cfg, &catalog);
        let mut backends: BTreeMap<String, Arc<dyn ModelProvider>> = BTreeMap::new();
        let mut backend_dialects: BTreeMap<String, ProviderDialect> = BTreeMap::new();
        let mut availability: BTreeMap<String, ProviderAvailability> = BTreeMap::new();
        for (name, ep) in &cfg.providers {
            // ~keep 预览只依赖方言且不触网，缺 Key 的后端也登记方言供只读预览。
            backend_dialects.insert(name.clone(), ep.dialect);
            let api_key = match (&ep.api_key, &ep.api_key_env) {
                (Some(direct), _) => direct.clone(),
                (None, Some(env_name)) => {
                    let Some(key) = env_lookup(env_name).filter(|key| !key.trim().is_empty())
                    else {
                        availability.insert(
                            name.clone(),
                            ProviderAvailability::MissingApiKey {
                                env_var: env_name.clone(),
                            },
                        );
                        continue;
                    };
                    key
                }
                (None, None) => String::new(),
            };
            let provider: Arc<dyn ModelProvider> = match ep.dialect {
                ProviderDialect::OpenAiResponses => {
                    let base = ep
                        .base_url
                        .clone()
                        .unwrap_or_else(|| "https://api.openai.com/v1".into());
                    Arc::new(
                        OpenAiResponsesProvider::new(
                            name.clone(),
                            base,
                            api_key,
                            Arc::clone(&effective_catalog),
                        )
                        .with_cas_slot(Arc::clone(&cas_slot)),
                    )
                }
                ProviderDialect::AnthropicMessages => {
                    let base = ep
                        .base_url
                        .clone()
                        .unwrap_or_else(|| "https://api.anthropic.com".into());
                    Arc::new(
                        AnthropicMessagesProvider::new(
                            name.clone(),
                            base,
                            api_key,
                            Arc::clone(&effective_catalog),
                        )?
                        .with_cas_slot(Arc::clone(&cas_slot)),
                    )
                }
            };
            backends.insert(name.clone(), provider);
            availability.insert(name.clone(), ProviderAvailability::Ready);
        }

        Ok(Self {
            backends,
            backend_dialects,
            model_routes: cfg.model_routes(),
            default_provider: cfg.default_provider.clone(),
            availability,
        })
    }

    /// 返回各 Provider 的可用性（含缺 Key 原因）。
    pub fn availability(&self) -> &BTreeMap<String, ProviderAvailability> {
        &self.availability
    }

    /// 解析目标模型将路由到的 Provider 名称。
    pub fn resolve_backend_name(&self, model_id: &str) -> &str {
        self.model_routes
            .get(model_id)
            .map(String::as_str)
            .unwrap_or(self.default_provider.as_str())
    }

    /// 纯函数线协议预览：按目标模型的方言构造可序列化请求载荷；未登记方言返回 `None`。
    pub fn preview_wire_request(&self, req: &LlmRequest) -> Option<serde_json::Value> {
        let target = self.resolve_backend_name(&req.fingerprint.model_id);
        match self.backend_dialects.get(target)? {
            ProviderDialect::OpenAiResponses => {
                serde_json::to_value(build_create_response(req)).ok()
            }
            ProviderDialect::AnthropicMessages => {
                build_anthropic_wire_request(req).to_json_value().ok()
            }
        }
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
        let backend = self.backends.get(target).ok_or_else(|| match self.availability.get(target) {
            Some(availability @ ProviderAvailability::MissingApiKey { .. }) => ProviderError::Fatal(
                unavailable_provider_hint(target, availability).unwrap_or_else(|| {
                    format!("provider `{target}` is unavailable")
                }),
            ),
            _ => ProviderError::Fatal(format!(
                "no provider backend registered for `{target}` (model `{}`); configure providers.{target} in ~/.xylitol/config.yaml",
                req.fingerprint.model_id
            )),
        })?;
        backend.complete(req, delta_tx, cancel).await
    }
}

fn effective_catalog_for_router(
    cfg: &ProvidersConfigFile,
    base: &Arc<ModelCatalog>,
) -> Arc<ModelCatalog> {
    let mut merged = (**base).clone();
    let mut changed = false;
    for (model_id, entry) in &cfg.models {
        let like_target = entry.like.as_deref();
        let has_override = entry.modalities.is_some()
            || like_target.is_some_and(|target| {
                cfg.models
                    .get(target)
                    .and_then(|like_entry| like_entry.modalities.as_ref())
                    .is_some()
                    || base.get(target).is_some()
            });
        if !has_override {
            continue;
        }
        let mut catalog_entry = base
            .get(model_id)
            .or_else(|| like_target.and_then(|target| base.get(target)))
            .cloned()
            .unwrap_or_default();
        catalog_entry.modalities = cfg.resolve_model_modalities(model_id, base);
        merged.insert(model_id.clone(), catalog_entry);
        changed = true;
    }
    if changed {
        Arc::new(merged)
    } else {
        Arc::clone(base)
    }
}

#[cfg(test)]
mod telemetry_preview_tests {
    use super::*;
    use xylitol_sdk::{CachePrefixFingerprint, EpochManifest, ProviderMessage};

    const PREVIEW_YAML: &str = r#"
schema_version: 1
default_provider: openai_test
default_model: openai_model

providers:
  openai_test:
    dialect: openai_responses
    base_url: "http://127.0.0.1:1"
    api_key: "sk-test"
  anthropic_test:
    dialect: anthropic_messages
    base_url: "http://127.0.0.1:1"
    api_key: "sk-test"

models:
  openai_model:
    provider: openai_test
  anthropic_model:
    provider: anthropic_test
"#;

    fn sample_request(model_id: &str) -> LlmRequest {
        LlmRequest {
            fingerprint: CachePrefixFingerprint {
                model_id: model_id.into(),
                manifest: EpochManifest {
                    harness_config_hash: "harness".into(),
                    tool_manifest_hash: "tools".into(),
                },
            },
            system_blocks: vec!["system".into()],
            messages: vec![ProviderMessage::User {
                content: "hello".into(),
                attachments: vec![],
            }],
            tools: vec![],
            max_output_tokens: Some(64),
            temperature: None,
            provider_options: BTreeMap::new(),
            immutable_prefix_messages: None,
        }
    }

    #[test]
    fn preview_wire_request_uses_registered_provider_dialect() {
        let cfg = ProvidersConfigFile::from_yaml_str(PREVIEW_YAML).expect("yaml");
        let router =
            ProviderRouter::from_config_lenient(&cfg, Arc::new(ModelCatalog::builtin()), |_| None)
                .expect("router");

        let openai = router
            .preview_wire_request(&sample_request("openai_model"))
            .expect("openai preview");
        assert_eq!(openai["model"], "openai_model");

        let anthropic = router
            .preview_wire_request(&sample_request("anthropic_model"))
            .expect("anthropic preview");
        assert_eq!(anthropic["model"], "anthropic_model");
        assert!(anthropic["messages"].is_array());

        let empty = ProviderRouter::new(BTreeMap::new(), BTreeMap::new(), "unregistered");
        assert!(
            empty
                .preview_wire_request(&sample_request("whatever"))
                .is_none()
        );
    }
}
