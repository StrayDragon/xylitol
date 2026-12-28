//! JS 内嵌压缩策略适配层：策略脚本只接收纯 JSON 上下文并返回声明式 `CompactionPlan`
//! 或回调决策；运行在无文件/网络桥接的 QuickJS 沙箱中，不能写事实或绕过 Harness 工具门。

use async_trait::async_trait;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use xylitol_providers::{
    CompactionAudit, CompactionError, CompactionPlan, CompactionPlanningContext, CompactionPolicy,
    CompactionReview, CompactionToolAdvice, DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS,
    MIN_SUMMARY_OUTPUT_TOKENS, tighten_compaction_tool_policy,
};
use xylitol_sdk::{ProviderToolCall, ToolDescriptor};

use crate::js_runtime::{NoBridge, SandboxAbort, SandboxConfig, run_script};

const DEFAULT_JS_POLICY_TIMEOUT_MS: u64 = 5_000;

/// QuickJS 压缩策略：脚本定义 `plan(context)`、可选 `on_tool_call(input)`、
/// `on_result(input)` 与 `on_accept(input)` 回调；`on_accept` 在提交事实之前观察被接受的摘要。
pub struct JsCompactionPolicy {
    plugin_id: String,
    plugin_version: String,
    source: String,
    timeout: Duration,
}

impl JsCompactionPolicy {
    pub fn new(
        plugin_id: impl Into<String>,
        plugin_version: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            plugin_version: plugin_version.into(),
            source: source.into(),
            timeout: Duration::from_millis(DEFAULT_JS_POLICY_TIMEOUT_MS),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    async fn run_callback(
        &self,
        function: &str,
        input: serde_json::Value,
        fallback: serde_json::Value,
    ) -> Result<serde_json::Value, CompactionError> {
        let input_json =
            escape_js_line_separators(serde_json::to_string(&input).map_err(|error| {
                CompactionError::Policy(format!("serialize JS input: {error}"))
            })?);
        let fallback_json = serde_json::to_string(&fallback)
            .map_err(|error| CompactionError::Policy(format!("serialize JS fallback: {error}")))?;
        let call = match function {
            "plan" => "if (typeof plan !== \"function\") throw new Error(\"compaction policy must define plan(context)\");\nreturn await plan(__input);"
                .to_owned(),
            "on_tool_call" => format!(
                "if (typeof on_tool_call !== \"function\") return {fallback_json};\nreturn await on_tool_call(__input);"
            ),
            "on_result" => format!(
                "if (typeof on_result !== \"function\") return {fallback_json};\nreturn await on_result(__input);"
            ),
            "on_accept" => format!(
                "if (typeof on_accept !== \"function\") return {fallback_json};\nreturn await on_accept(__input);"
            ),
            other => {
                return Err(CompactionError::Policy(format!(
                    "unsupported JS compaction callback `{other}`"
                )));
            }
        };
        let code = format!("const __input = {input_json};\n{}\n{call}\n", self.source);
        let config = SandboxConfig {
            timeout: self.timeout,
            heap_bytes: 16 << 20,
            max_output_bytes: 8 * 1024,
            filename: format!("{}.js", self.plugin_id.replace('.', "_")),
            ..SandboxConfig::default()
        };
        let outcome = run_script(
            config,
            &code,
            std::sync::Arc::new(NoBridge),
            CancellationToken::new(),
        )
        .await;
        if let Some(abort) = outcome.abort {
            return Err(match abort {
                SandboxAbort::Cancelled => CompactionError::Cancelled,
                SandboxAbort::Timeout => CompactionError::Timeout {
                    seconds: self.timeout.as_secs().max(1),
                },
            });
        }
        match outcome.result {
            Ok(value) => Ok(value),
            Err(error) => Err(CompactionError::Policy(format!(
                "JS compaction policy failed: {error}"
            ))),
        }
    }

    fn normalize_plan(
        &self,
        mut plan: CompactionPlan,
        context: &CompactionPlanningContext,
    ) -> Result<CompactionPlan, CompactionError> {
        plan.policy_id = self.plugin_id.clone();
        plan.policy_version = self.plugin_version.clone();
        plan.trigger = context.trigger;
        plan.retain_user_turns = plan.retain_user_turns.min(32);
        plan.max_tool_rounds = plan.max_tool_rounds.min(8);
        plan.max_tool_calls = plan.max_tool_calls.min(64);
        plan.max_review_retries = plan.max_review_retries.min(4);
        plan.max_output_tokens = plan
            .max_output_tokens
            .clamp(MIN_SUMMARY_OUTPUT_TOKENS, DEFAULT_SUMMARY_MAX_OUTPUT_TOKENS);
        plan.tool_policy =
            tighten_compaction_tool_policy(&context.config.tool_policy, &plan.tool_policy);
        plan.summary_model = plan
            .summary_model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        if plan.instruction.trim().is_empty() {
            return Err(CompactionError::Policy(
                "JS compaction plan must include a non-empty instruction".into(),
            ));
        }
        Ok(plan)
    }
}

fn escape_js_line_separators(input: String) -> String {
    input
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[async_trait]
impl CompactionPolicy for JsCompactionPolicy {
    fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    fn plugin_version(&self) -> &str {
        &self.plugin_version
    }

    async fn plan(
        &self,
        context: &CompactionPlanningContext,
    ) -> Result<CompactionPlan, CompactionError> {
        let input = serde_json::to_value(context)
            .map_err(|error| CompactionError::Policy(format!("serialize JS context: {error}")))?;
        let value = self
            .run_callback("plan", input, serde_json::Value::Null)
            .await?;
        if value.is_null() {
            return Err(CompactionError::Policy(
                "JS compaction policy returned no plan".into(),
            ));
        }
        let plan: CompactionPlan = serde_json::from_value(value).map_err(|error| {
            CompactionError::Policy(format!("decode JS compaction plan: {error}"))
        })?;
        self.normalize_plan(plan, context)
    }

    async fn advise_tool_call(
        &self,
        plan: &CompactionPlan,
        call: &ProviderToolCall,
        descriptor: Option<&ToolDescriptor>,
    ) -> Result<CompactionToolAdvice, CompactionError> {
        let input = serde_json::json!({
            "plan": plan,
            "call": call,
            "descriptor": descriptor,
        });
        let value = self
            .run_callback("on_tool_call", input, serde_json::Value::Null)
            .await?;
        match value {
            serde_json::Value::Null => Ok(CompactionToolAdvice::Harness),
            serde_json::Value::String(decision) => match decision.as_str() {
                "allow" => Ok(CompactionToolAdvice::Allow),
                "deny" => Ok(CompactionToolAdvice::Deny),
                "harness" => Ok(CompactionToolAdvice::Harness),
                other => Err(CompactionError::Policy(format!(
                    "JS on_tool_call returned unknown decision `{other}`"
                ))),
            },
            _ => Err(CompactionError::Policy(
                "JS on_tool_call must return a string decision".into(),
            )),
        }
    }

    async fn review_result(
        &self,
        plan: &CompactionPlan,
        summary: &str,
        handoff: &str,
    ) -> Result<CompactionReview, CompactionError> {
        let input = serde_json::json!({
            "plan": plan,
            "summary": summary,
            "handoff": handoff,
        });
        let value = self
            .run_callback("on_result", input, serde_json::Value::Null)
            .await?;
        let (decision, reason) = match value {
            serde_json::Value::Null => ("accept".to_owned(), None),
            serde_json::Value::String(decision) => (decision, None),
            serde_json::Value::Object(object) => {
                let decision = object
                    .get("decision")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("accept")
                    .to_owned();
                let reason = object
                    .get("reason")
                    .and_then(serde_json::Value::as_str)
                    .map(ToOwned::to_owned);
                (decision, reason)
            }
            _ => {
                return Err(CompactionError::Policy(
                    "JS on_result must return a string or {decision, reason}".into(),
                ));
            }
        };
        match decision.as_str() {
            "accept" => Ok(CompactionReview::Accept),
            "retry" => Ok(CompactionReview::Retry(reason.unwrap_or_default())),
            "reject" => Ok(CompactionReview::Reject(reason.unwrap_or_default())),
            other => Err(CompactionError::Policy(format!(
                "JS on_result returned unknown decision `{other}`"
            ))),
        }
    }

    async fn on_accept(&self, plan: &CompactionPlan, audit: &CompactionAudit) {
        let input = serde_json::json!({ "plan": plan, "audit": audit });
        if let Err(error) = self
            .run_callback("on_accept", input, serde_json::Value::Null)
            .await
        {
            tracing::warn!(%error, "JS compaction on_accept callback failed");
        }
    }
}
