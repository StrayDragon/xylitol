//! 内置轻量推理模型 Profile 模板：固化草稿链思考、反思熔断、输出压缩、硬探索围栏与复杂度自路由规则。

use crate::config::{
    EffortEscalatorConfig, GovernanceConfig, ModelEntryConfig, ProfileConfig, ProfileToolsConfig,
    PromptCompilerConfig, ReasoningBreakerConfig, ScopedBudgetGateConfig,
};
use std::collections::BTreeMap;
use xylitol_sdk::ContextEvolutionMode;

/// 内置轻量推理 Profile 名称，供模型配置通过 `like` 单跳继承。
pub const BUILTIN_K32_FLASH_PROFILE: &str = "k32_flash_base";

/// 内置轻量推理模型的系统前置规则（5 条精简规则）。
pub fn builtin_k32_flash_preamble() -> String {
    [
        "You are a lightweight coding agent. Follow these operating rules:",
        "1. Draft-chain reasoning: think in short checkable steps and carry forward only conclusions, not full transcripts.",
        "2. Reflection cap: revise a plan at most once; after two failed attempts change approach or report the blocker.",
        "3. Output compression: never quote raw logs or large tool output; report only actionable facts, exact paths, and outcomes.",
        "4. Hard exploration fence: stay inside the project root, never follow paths outside it, and ask before external side effects.",
        "5. Complexity self-routing: prefer direct simple actions; break the task down or request a stronger model only when clearly required.",
    ]
    .join("\n")
}

/// 内置轻量推理 Profile 的工具选装：默认六个基础读写探索工具，并显式排除插件挂载元工具。
pub fn builtin_k32_flash_tools() -> ProfileToolsConfig {
    ProfileToolsConfig {
        include: vec![
            "bash".into(),
            "read".into(),
            "edit".into(),
            "write".into(),
            "glob".into(),
            "grep".into(),
        ],
        exclude: vec!["plugin_mount".into()],
        wire_map: BTreeMap::new(),
    }
}

/// 内置轻量推理 Profile 的默认治理参数。
pub fn builtin_k32_flash_governance() -> GovernanceConfig {
    GovernanceConfig {
        effort_escalator: Some(EffortEscalatorConfig::default()),
        reasoning_breaker: Some(ReasoningBreakerConfig::default()),
        scoped_budget_gate: Some(ScopedBudgetGateConfig::default()),
        prompt_compiler: Some(PromptCompilerConfig::default()),
    }
}

/// 返回全部内置 Profile 模板的独立副本。
pub fn builtin_profiles() -> BTreeMap<String, ProfileConfig> {
    let mut profiles = BTreeMap::new();
    profiles.insert(
        BUILTIN_K32_FLASH_PROFILE.to_owned(),
        ProfileConfig {
            like: None,
            context_mode: Some(ContextEvolutionMode::Guided),
            budget: None,
            system_preamble: Some(builtin_k32_flash_preamble()),
            window_policy: None,
            provider_options: BTreeMap::new(),
            tools: Some(builtin_k32_flash_tools()),
            governance: Some(builtin_k32_flash_governance()),
        },
    );
    profiles
}

/// 返回内置模型模板的独立副本，供用户模型以 `like: k32_flash_base` 继承。
pub fn builtin_models() -> BTreeMap<String, ModelEntryConfig> {
    let mut models = BTreeMap::new();
    models.insert(
        BUILTIN_K32_FLASH_PROFILE.to_owned(),
        ModelEntryConfig {
            profile: Some(BUILTIN_K32_FLASH_PROFILE.to_owned()),
            ..Default::default()
        },
    );
    models
}
