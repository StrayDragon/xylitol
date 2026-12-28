//! 压缩策略评估运行器契约：相同 warm prefix 下比较默认 fork、静默工具门、只读 allowlist、
//! 独立摘要模型与 Provider 原生压缩的缓存、成本与工具行为。

use std::collections::BTreeMap;
use xylitol_providers::*;
use xylitol_sdk::*;

fn tool(wire_name: &str, side_effect: SideEffectClass) -> ToolDescriptor {
    ToolDescriptor {
        plugin_id: "eval.tools".into(),
        wire_name: wire_name.into(),
        version: "1".into(),
        schema_digest: format!("digest-{wire_name}"),
        description: format!("{wire_name} tool for evaluation"),
        json_schema: serde_json::json!({"type": "object", "properties": {}}),
        side_effect,
        idempotent_hint: true,
    }
}

fn warm_prefix() -> LlmRequest {
    let context = "Long conversation context with exact path crates/xylitol-providers/src/compaction_runtime.rs and validation command cargo test -p xylitol-providers. "
        .repeat(40);
    LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "eval-model".into(),
            manifest: EpochManifest {
                harness_config_hash: "a".repeat(64),
                tool_manifest_hash: "b".repeat(64),
            },
        },
        system_blocks: vec![
            "You are a coding agent working in the XYlitol repository.".into(),
            "Immutable anchors: branch rewrite; path crates/xylitol-providers/src/compaction_runtime.rs".into(),
        ],
        messages: vec![
            ProviderMessage::User {
                content: context,
                attachments: vec![],
            },
            ProviderMessage::Assistant {
                content: "I have reviewed the shared prefix and will preserve the exact facts."
                    .into(),
                tool_calls: vec![],
            },
            ProviderMessage::User {
                content: "Continue the implementation and keep the tool catalog in the request."
                    .into(),
                attachments: vec![],
            },
        ],
        tools: vec![
            tool("read", SideEffectClass::ReadOnly),
            tool("edit", SideEffectClass::ProjectWrite),
        ],
        max_output_tokens: Some(4_096),
        temperature: None,
        provider_options: BTreeMap::from([("reasoning_effort".into(), serde_json::json!("high"))]),
        immutable_prefix_messages: None,
    }
}

#[tokio::test]
async fn builtin_evaluation_compares_cache_tool_policy_and_model_routing() {
    let prefix = warm_prefix();
    let reports = run_builtin_compaction_eval(&prefix).await;
    assert_eq!(reports.len(), 5);
    for report in reports
        .iter()
        .filter(|report| report.variant != "provider_native")
    {
        assert!(report.succeeded, "{}: {:?}", report.variant, report.notes);
    }
    let by_variant = |name: &str| {
        reports
            .iter()
            .find(|report| report.variant == name)
            .unwrap_or_else(|| panic!("missing eval variant {name}"))
    };
    let default = by_variant("prefix_fork_default");
    let quiet = by_variant("prefix_fork_quiet");
    let readonly = by_variant("prefix_fork_read_only");
    let separate = by_variant("prefix_fork_separate_model");
    let native = by_variant("provider_native");

    assert_eq!(default.policy_id.as_deref(), Some(COMPACTION_POLICY_ID));
    assert_eq!(default.model_calls, 2, "tool refusal plus final summary");
    assert!(default.prefix_preserved);
    assert_eq!(default.tool_calls_requested, 1);
    assert_eq!(default.tool_calls_denied, 1);
    assert_eq!(default.tool_calls_executed, 0);
    assert!(
        default.cached_input_tokens > 0,
        "warm prefix must be a cache hit"
    );
    assert_eq!(default.cache_write_tokens, 0);
    assert!(default.cache_hit_ratio > 0.0);
    assert_eq!(default.summary_model.as_deref(), Some("eval-model"));
    assert!(
        default
            .summary_text
            .as_deref()
            .is_some_and(|text| text.contains("cargo test -p xylitol-providers"))
    );
    assert!(default.handoff_text.as_deref().is_some_and(
        |text| text.contains("<recent-messages>") && text.contains("<compacted-summary>")
    ));

    assert!(quiet.prefix_preserved);
    assert_eq!(quiet.tool_calls_denied, 1);
    assert_eq!(quiet.tool_calls_executed, 0);
    assert!(quiet.cached_input_tokens > 0);
    assert!(
        quiet.tail_tokens_estimate < default.tail_tokens_estimate,
        "quiet policy omits the unavailable-tools note and shortens the appended tail"
    );

    assert!(readonly.prefix_preserved);
    assert_eq!(readonly.tool_calls_requested, 1);
    assert_eq!(readonly.tool_calls_denied, 0);
    assert_eq!(readonly.tool_calls_executed, 1);
    assert_eq!(readonly.tool_calls_denied, 0);
    assert!(readonly.cached_input_tokens > 0);

    assert!(!separate.prefix_preserved);
    assert_eq!(
        separate.summary_model.as_deref(),
        Some("eval-summary-model")
    );
    assert_eq!(
        separate.cached_input_tokens, 0,
        "different model route cannot reuse the warm prefix"
    );
    assert!(separate.cache_write_tokens > 0);
    assert!(separate.uncached_input_tokens > default.uncached_input_tokens);
    assert!(default.uncached_input_tokens < separate.uncached_input_tokens);

    assert!(!native.succeeded);
    assert!(native.configuration_probe_only);
    assert!(!native.delegated_to_provider);
    assert_eq!(native.model_calls, 0);
    assert_eq!(
        native.policy_id.as_deref(),
        Some("provider.native.config_probe")
    );
    assert!(!native.prefix_preserved);
    assert_eq!(
        native.error_code.as_deref(),
        Some("provider_native_not_verified")
    );
    assert!(
        native
            .notes
            .iter()
            .any(|note| note.contains("configuration"))
    );

    let markdown = render_compaction_eval_markdown(&reports);
    for name in [
        "prefix_fork_default",
        "prefix_fork_quiet",
        "prefix_fork_read_only",
        "prefix_fork_separate_model",
        "provider_native",
    ] {
        assert!(markdown.contains(name), "markdown table should name {name}");
    }
    assert!(markdown.contains("缓存读"));
    assert!(markdown.contains("工具请求/拒绝/执行"));
    assert!(
        markdown.contains(
            "| provider_native | provider.native.config_probe | 失败 | provider_native_not_verified | 仅配置探测 | 否 |"
        ),
        "provider-native row must make configuration-probe scope, failure status and non-delegation explicit"
    );
}

#[tokio::test]
async fn custom_eval_case_reports_failure_without_losing_comparability() {
    let prefix = warm_prefix();
    let case = CompactionEvalCase {
        variant: CompactionEvalVariant::PrefixForkDefault,
        config: CompactionPolicyConfig {
            max_tool_rounds: 0,
            ..CompactionPolicyConfig::default()
        },
        replies: vec![CompactionEvalReply::ToolCall(ProviderToolCall {
            tool_call_id: ToolCallId::from("tc_eval_loop"),
            wire_name: "read".into(),
            arguments_json: "{}".into(),
        })],
    };
    let report = run_compaction_eval_case(&case, &prefix, None).await;
    assert!(!report.succeeded);
    assert_eq!(
        report.error_code.as_deref(),
        Some("compaction_tool_loop_exceeded")
    );
    assert_eq!(report.variant, "prefix_fork_default");
    assert!(!report.delegated_to_provider);
    assert!(report.notes.iter().any(|note| note.contains("tool loop")));
}
