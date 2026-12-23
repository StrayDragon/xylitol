//! 轻量推理模型治理套件：按 Profile 开关启用的升档、熔断与可选提示词编译扩展。

use crate::config::EffortEscalatorConfig;
use std::collections::BTreeMap;
use xylitol_sdk::{Fact, FactEnvelope};

/// 纯函数推理档位路由：扫描当前轮次尾部失败，输出升档后的 `provider_options` 并返回是否升档。
pub fn apply_effort_escalation(
    cfg: &EffortEscalatorConfig,
    facts: &[FactEnvelope],
    provider_options: &mut BTreeMap<String, serde_json::Value>,
) -> bool {
    let Some(turn_start) = facts
        .iter()
        .rposition(|fact| matches!(fact.payload, Fact::UserInputAccepted { .. }))
    else {
        set_effort(provider_options, &cfg.base_effort);
        return false;
    };
    let current_turn = &facts[turn_start..];
    let hook_failed = cfg.escalate_on_hook_failure
        && current_turn.iter().any(|fact| {
            matches!(
                &fact.payload,
                Fact::ExtensionFact {
                    namespace,
                    data,
                    ..
                } if namespace == "hook"
                    && data.get("succeeded").and_then(|v| v.as_bool()) == Some(false)
            )
        });
    let consecutive_errors = tail_consecutive_tool_errors(current_turn);
    let escalated = hook_failed || consecutive_errors >= cfg.consecutive_tool_errors.max(1);
    let effort = if escalated {
        &cfg.escalated_effort
    } else {
        &cfg.base_effort
    };
    set_effort(provider_options, effort);
    escalated
}

fn tail_consecutive_tool_errors(facts: &[FactEnvelope]) -> u32 {
    let mut count = 0u32;
    for fact in facts.iter().rev() {
        match &fact.payload {
            Fact::ToolCallCompleted { is_error, .. } => {
                if *is_error {
                    count = count.saturating_add(1);
                } else {
                    break;
                }
            }
            Fact::ToolCallAborted { .. } => {
                count = count.saturating_add(1);
            }
            // ~keep 账面编排事实不打断工具结果尾部连续性，只观察真实的工具结局。
            Fact::StepCompleted { .. }
            | Fact::StepStarted { .. }
            | Fact::LlmCallCommitted { .. }
            | Fact::ToolCallPlanned { .. }
            | Fact::DecisionRequested { .. }
            | Fact::DecisionResolved { .. }
            | Fact::ExtensionFact { .. } => {}
            _ => break,
        }
    }
    count
}

fn set_effort(provider_options: &mut BTreeMap<String, serde_json::Value>, effort: &str) {
    let openai = provider_options
        .entry("openai".into())
        .or_insert_with(|| serde_json::json!({}));
    if !openai.is_object() {
        *openai = serde_json::json!({});
    }
    let openai_obj = openai.as_object_mut().expect("openai options object");
    let reasoning = openai_obj
        .entry("reasoning")
        .or_insert_with(|| serde_json::json!({}));
    if !reasoning.is_object() {
        *reasoning = serde_json::json!({});
    }
    reasoning
        .as_object_mut()
        .expect("reasoning options object")
        .insert(
            "effort".into(),
            serde_json::Value::String(effort.to_owned()),
        );

    let anthropic = provider_options
        .entry("anthropic".into())
        .or_insert_with(|| serde_json::json!({}));
    if !anthropic.is_object() {
        *anthropic = serde_json::json!({});
    }
    let anthropic_obj = anthropic.as_object_mut().expect("anthropic options object");
    let output_config = anthropic_obj
        .entry("output_config")
        .or_insert_with(|| serde_json::json!({}));
    if !output_config.is_object() {
        *output_config = serde_json::json!({});
    }
    output_config
        .as_object_mut()
        .expect("output_config object")
        .insert(
            "effort".into(),
            serde_json::Value::String(effort.to_owned()),
        );
}
