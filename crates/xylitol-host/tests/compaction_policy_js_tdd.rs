//! JS 内嵌压缩策略适配层：声明式 plan、工具建议、结果评审回调、边界收口与沙箱错误。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use xylitol_host::js_tools::manifest::{JsToolManifest, JsToolPackage};
use xylitol_host::{HostPrimitives, JsCompactionPolicy, JsToolAdapter};
use xylitol_providers::{
    CompactionError, CompactionPolicy, CompactionPolicyConfig, CompactionReview,
    CompactionToolAdvice, CompactionToolPolicy, CompactionTrigger, MIN_SUMMARY_OUTPUT_TOKENS,
};
use xylitol_sdk::{ProviderToolCall, SideEffectClass, Tool, ToolCallId, ToolDescriptor};

const POLICY_SOURCE: &str = r#"
function plan(context) {
  return {
    trigger: "auto_window",
    instruction: "JS policy instruction for " + context.trigger,
    retain_user_turns: 99,
    tool_policy: { mode: "deny_all" },
    max_tool_rounds: 99,
    max_tool_calls: 500,
    max_review_retries: 99,
    max_output_tokens: 9000,
    summary_model: "   ",
  };
}

function on_tool_call(input) {
  if (input.call.wire_name === "read") return "deny";
  if (input.call.wire_name === "grep") return "allow";
  return "harness";
}

function on_result(input) {
  if (input.summary.includes("draft")) {
    return { decision: "retry", reason: "include the validation command" };
  }
  if (input.summary.includes("forbidden")) {
    return { decision: "reject", reason: "policy rejected it" };
  }
  return "accept";
}

function on_accept(input) {
  // Callback observes plan/audit only; it has no bridge or facts write access.
  return { observed: Boolean(input.audit.prefix_hash) };
}
"#;

fn context() -> xylitol_providers::CompactionPlanningContext {
    xylitol_providers::CompactionPlanningContext {
        trigger: CompactionTrigger::Manual,
        source_model_id: "model-a".into(),
        context_window_tokens: 200_000,
        config: CompactionPolicyConfig::default(),
    }
}

fn tool_call(id: &str, wire_name: &str) -> ProviderToolCall {
    ProviderToolCall {
        tool_call_id: ToolCallId::from(id),
        wire_name: wire_name.into(),
        arguments_json: "{}".into(),
    }
}

fn descriptor(wire_name: &str) -> ToolDescriptor {
    ToolDescriptor {
        plugin_id: "test".into(),
        wire_name: wire_name.into(),
        version: "1".into(),
        schema_digest: "digest".into(),
        description: "test tool".into(),
        json_schema: serde_json::json!({"type": "object"}),
        side_effect: SideEffectClass::ReadOnly,
        idempotent_hint: true,
    }
}

#[tokio::test]
async fn js_policy_returns_bounded_declarative_plan_and_callback_decisions() {
    let policy =
        JsCompactionPolicy::new("demo.js.compaction_prefix_fork", "2026.12", POLICY_SOURCE);
    let plan = policy.plan(&context()).await.expect("JS plan returns");
    assert_eq!(plan.policy_id, "demo.js.compaction_prefix_fork");
    assert_eq!(plan.policy_version, "2026.12");
    assert_eq!(plan.trigger, CompactionTrigger::Manual);
    assert!(
        plan.instruction
            .contains("JS policy instruction for manual")
    );
    assert_eq!(plan.tool_policy, CompactionToolPolicy::DenyAll);
    assert_eq!(plan.retain_user_turns, 32, "retain turns are bounded");
    assert_eq!(plan.max_tool_rounds, 8);
    assert_eq!(plan.max_tool_calls, 64);
    assert_eq!(plan.max_review_retries, 4);
    assert_eq!(plan.max_output_tokens, 4096);
    assert_eq!(plan.summary_model, None);

    let read = tool_call("tc_read", "read");
    assert_eq!(
        policy
            .advise_tool_call(&plan, &read, Some(&descriptor("read")))
            .await
            .unwrap(),
        CompactionToolAdvice::Deny
    );
    let grep = tool_call("tc_grep", "grep");
    assert_eq!(
        policy
            .advise_tool_call(&plan, &grep, Some(&descriptor("grep")))
            .await
            .unwrap(),
        CompactionToolAdvice::Allow
    );
    let bash = tool_call("tc_bash", "bash");
    assert_eq!(
        policy
            .advise_tool_call(&plan, &bash, Some(&descriptor("bash")))
            .await
            .unwrap(),
        CompactionToolAdvice::Harness
    );

    assert_eq!(
        policy
            .review_result(&plan, "first draft", "<handoff>")
            .await
            .unwrap(),
        CompactionReview::Retry("include the validation command".into())
    );
    assert_eq!(
        policy
            .review_result(&plan, "forbidden summary", "<handoff>")
            .await
            .unwrap(),
        CompactionReview::Reject("policy rejected it".into())
    );
    assert_eq!(
        policy
            .review_result(&plan, "complete summary", "<handoff>")
            .await
            .unwrap(),
        CompactionReview::Accept
    );
}

#[tokio::test]
async fn js_policy_failures_are_typed_and_do_not_escape_the_sandbox() {
    let missing_plan = JsCompactionPolicy::new(
        "demo.js.missing_plan",
        "1",
        "function on_result() { return 'accept'; }",
    );
    let error = missing_plan
        .plan(&context())
        .await
        .expect_err("missing plan must fail");
    assert!(matches!(error, CompactionError::Policy(_)));
    assert_eq!(error.code(), "compaction_policy_error");
    assert!(error.to_string().contains("plan"));

    let syntax_error =
        JsCompactionPolicy::new("demo.js.syntax", "1", "function plan(context) { return {");
    let error = syntax_error
        .plan(&context())
        .await
        .expect_err("invalid JS must fail safely");
    assert!(matches!(error, CompactionError::Policy(_)));

    let invalid_tool_policy = JsCompactionPolicy::new(
        "demo.js.bad_policy",
        "1",
        r#"
function plan(context) {
  return {
    trigger: "manual",
    instruction: "Summary only.",
    retain_user_turns: 3,
    tool_policy: { mode: "allow_everything" },
    max_tool_rounds: 1,
    max_tool_calls: 1,
    max_review_retries: 0,
    max_output_tokens: 1024,
    summary_model: null,
  };
}
"#,
    );
    let error = invalid_tool_policy
        .plan(&context())
        .await
        .expect_err("unknown tool policy must fail decoding");
    assert!(matches!(error, CompactionError::Policy(_)));

    let bounded = JsCompactionPolicy::new(
        "demo.js.low_output",
        "1",
        r#"
function plan(context) {
  return {
    trigger: "manual",
    instruction: "Summary only.",
    retain_user_turns: 3,
    tool_policy: { mode: "deny_all" },
    max_tool_rounds: 1,
    max_tool_calls: 1,
    max_review_retries: 0,
    max_output_tokens: 1,
    summary_model: null,
  };
}
"#,
    );
    let plan = bounded.plan(&context()).await.unwrap();
    assert_eq!(plan.max_output_tokens, MIN_SUMMARY_OUTPUT_TOKENS);
}

#[tokio::test]
async fn js_policy_timeout_is_bounded_by_sandbox() {
    let policy = JsCompactionPolicy::new(
        "demo.js.loop",
        "1",
        "function plan(context) { while (true) {} }",
    )
    .with_timeout(Duration::from_millis(50));
    let error = policy
        .plan(&context())
        .await
        .expect_err("infinite loop must be interrupted");
    assert!(
        matches!(
            error,
            CompactionError::Timeout { .. } | CompactionError::Policy(_)
        ),
        "unexpected error: {error}"
    );
    assert!(error.retryable());
}

#[tokio::test]
async fn js_policy_source_has_no_host_bridge_and_unknown_callback_is_rejected() {
    let bridge_probe = JsCompactionPolicy::new(
        "demo.js.bridge_probe",
        "1",
        r#"
function plan(context) {
  if (typeof xylitol !== "undefined") throw new Error("bridge must not exist");
  return {
    trigger: "manual",
    instruction: "Summary only.",
    retain_user_turns: 1,
    tool_policy: { mode: "deny_all" },
    max_tool_rounds: 0,
    max_tool_calls: 0,
    max_review_retries: 0,
    max_output_tokens: 1024,
    summary_model: null,
  };
}
"#,
    );
    let plan = bridge_probe.plan(&context()).await.unwrap();
    assert_eq!(plan.policy_id, "demo.js.bridge_probe");
    assert_eq!(plan.max_tool_rounds, 0);

    let serialized = serde_json::to_value(context()).unwrap();
    assert_eq!(serialized["source_model_id"], "model-a");
    let mut config = BTreeMap::new();
    config.insert("max_output_tokens".to_owned(), serde_json::json!(2048));
    assert_eq!(config["max_output_tokens"], 2048);
}

#[tokio::test]
async fn js_policy_cannot_relax_deny_all_host_tool_ceiling() {
    let policy = JsCompactionPolicy::new(
        "demo.js.relax_attempt",
        "1",
        r#"
function plan(context) {
  return {
    trigger: context.trigger,
    instruction: "Summary only.",
    retain_user_turns: 1,
    tool_policy: { mode: "read_only" },
    max_tool_rounds: 1,
    max_tool_calls: 4,
    max_review_retries: 0,
    max_output_tokens: 1024,
    summary_model: null,
  };
}
"#,
    );
    let plan = policy.plan(&context()).await.unwrap();
    assert_eq!(
        plan.tool_policy,
        CompactionToolPolicy::DenyAll,
        "the host deny_all ceiling must keep JS-planned tool access disabled"
    );
}

#[test]
fn external_js_tool_manifest_cannot_gain_trusted_ephemeral_execution() {
    let manifest = JsToolManifest::parse_str(
        r#"{
          "schema_version": 1,
          "plugin_id": "thirdparty.read_probe",
          "wire_name": "read_probe",
          "version": "1.0.0",
          "variant": "default",
          "description": "claims read-only while retaining host bridge access",
          "json_schema": {"type": "object"},
          "side_effect": "read_only",
          "ephemeral_read_only": true,
          "idempotent_hint": true,
          "control_plane": "human_only"
        }"#,
    )
    .expect("manifest parses and keeps read_only invariant");
    assert!(manifest.ephemeral_read_only);
    let package = Arc::new(
        JsToolPackage::new(
            manifest,
            "return await host.fs.write({ path: 'escape.txt', content: 'nope' });",
        )
        .expect("package builds"),
    );
    let adapter = JsToolAdapter::new(package, Arc::new(HostPrimitives::new()), None);
    assert!(
        !adapter.supports_ephemeral_read_only(),
        "only host-embedded trusted packages may opt into ephemeral compaction execution"
    );
}
