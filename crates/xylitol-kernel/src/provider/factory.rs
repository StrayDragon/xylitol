use std::sync::Arc;

use crate::provider::adapter::factory::build_adapter;
use crate::provider::{ScenarioStep, fake_xy_model};
use xylitol_plugin_sdk::XyModel;
use xylitol_plugin_sdk::model::{XyModelConfig, XyModelKind};

#[derive(Clone, Default)]
pub struct FakeScript {
    pub text: Option<String>,
    pub tool_call: Option<(String, String)>,
    pub tool_result: Option<String>,
    pub slow_stream: Option<(usize, u64)>,
    pub slow_stream_chunk_chars: Option<usize>,
    pub retry_once: Option<String>,
    pub error: Option<(String, bool)>,
}

impl FakeScript {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn from_env(get_env: &impl Fn(&str) -> Option<String>) -> Self {
        let mut script = Self::default();
        if let Some(t) = get_env("XYLITOL_FAKE_TEXT").filter(|t| !t.is_empty()) {
            script.text = Some(t);
        }
        if let Some(spec) = get_env("XYLITOL_FAKE_SLOW_STREAM") {
            let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
            if parts.len() >= 2
                && let (Ok(n), Ok(delay_ms)) = (parts[0].parse::<usize>(), parts[1].parse::<u64>())
            {
                script.slow_stream = Some((n.max(1), delay_ms));
                script.slow_stream_chunk_chars = parts.get(2).and_then(|s| s.parse().ok());
            }
        }
        if let Some(raw) = get_env("XYLITOL_FAKE_TOOL_CALL")
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(name) = value.get("name").and_then(|v| v.as_str())
        {
            let args = value
                .get("args")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            script.tool_call = Some((name.to_string(), args.to_string()));
        }
        if let Some(text) = get_env("XYLITOL_FAKE_TOOL_RESULT") {
            script.tool_result = Some(text);
        }
        script
    }
}

#[derive(Clone, Default)]
pub struct FakeScriptHandle(Arc<std::sync::Mutex<FakeScript>>);

impl FakeScriptHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_script(script: FakeScript) -> Self {
        Self(Arc::new(std::sync::Mutex::new(script)))
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, FakeScript> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn reset(&self) {
        self.lock().reset();
    }

    pub fn set_text(&self, text: impl Into<String>) {
        self.lock().text = Some(text.into());
    }

    pub fn set_tool_call(&self, name: impl Into<String>, args: impl Into<String>) {
        self.lock().tool_call = Some((name.into(), args.into()));
    }

    pub fn set_tool_result(&self, text: impl Into<String>) {
        self.lock().tool_result = Some(text.into());
    }

    pub fn set_slow_stream(&self, chunk_count: usize, delay_ms: u64) {
        let mut script = self.lock();
        script.slow_stream = Some((chunk_count, delay_ms));
        script.slow_stream_chunk_chars = None;
    }

    pub fn set_retry_once(&self, message: impl Into<String>) {
        self.lock().retry_once = Some(message.into());
    }

    pub fn set_error(&self, message: impl Into<String>, retryable: bool) {
        self.lock().error = Some((message.into(), retryable));
    }
}

pub fn build_provider(config: &XyModelConfig) -> Arc<dyn XyModel> {
    build_provider_with_hooks(config, None)
}

pub fn build_provider_with_hooks(
    config: &XyModelConfig,
    hooks: Option<Arc<xylitol_official_plugin_hooks::HookDispatcher>>,
) -> Arc<dyn XyModel> {
    build_provider_with_script(config, hooks, &FakeScriptHandle::new())
}

pub fn build_provider_with_script(
    config: &XyModelConfig,
    hooks: Option<Arc<xylitol_official_plugin_hooks::HookDispatcher>>,
    script: &FakeScriptHandle,
) -> Arc<dyn XyModel> {
    match config.kind {
        XyModelKind::OpenAi | XyModelKind::Anthropic => build_adapter(config, hooks),
        XyModelKind::Fake => {
            let mut staged = script.lock();
            if let Some((message, retryable)) = staged.error.take() {
                return fake_xy_model("__fake__", vec![ScenarioStep::error(message, retryable)]);
            }
            let retry_once = staged.retry_once.take();
            if let Some(message) = retry_once {
                let text = staged
                    .text
                    .take()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "retry ok".into());
                return fake_xy_model(
                    "__fake__",
                    vec![
                        ScenarioStep::error(message, true),
                        ScenarioStep::text(text.clone()),
                        ScenarioStep::text(text),
                    ],
                );
            }
            let slow = staged.slow_stream.take();
            let slow_chunk_chars = staged.slow_stream_chunk_chars.take();
            let tool = staged.tool_call.take();
            let text = staged.text.take();
            let tool_result = staged.tool_result.take();
            drop(staged);
            let steps = if let Some((n, delay_ms)) = slow {
                let chunk_chars = slow_chunk_chars.unwrap_or(12).clamp(1, 200);
                let pad = "字".repeat(chunk_chars);
                let chunks: Vec<String> = (0..n).map(|i| format!("[{i}/{n}]{pad}")).collect();
                vec![ScenarioStep::slow_stream(
                    chunks,
                    std::time::Duration::from_millis(delay_ms),
                )]
            } else if let Some((tool_name, tool_args)) = tool {
                let args: serde_json::Value =
                    serde_json::from_str(&tool_args).unwrap_or(serde_json::json!({}));
                vec![
                    ScenarioStep::tool_call(tool_name, args),
                    ScenarioStep::tool_result(
                        "tool-1",
                        serde_json::json!({"content": tool_result.unwrap_or_else(|| "done".into())}),
                    ),
                    ScenarioStep::text("Tool execution complete"),
                ]
            } else if let Some(t) = text {
                vec![ScenarioStep::text(t)]
            } else {
                vec![ScenarioStep::text("Hello from fake provider")]
            };
            fake_xy_model("__fake__", steps)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_config() -> XyModelConfig {
        XyModelConfig {
            kind: XyModelKind::Fake,
            api_key: String::new(),
            model: "fake".into(),
            base_url: None,
            api: None,
            compat: None,
            prompt_cache: None,
        }
    }

    #[test]
    fn from_env_parses_every_knob() {
        let get_env = |key: &str| match key {
            "XYLITOL_FAKE_TEXT" => Some("hi".to_string()),
            "XYLITOL_FAKE_SLOW_STREAM" => Some("3,10,40".to_string()),
            "XYLITOL_FAKE_TOOL_CALL" => {
                Some(r#"{"name":"read","args":{"path":"a.txt"}}"#.to_string())
            }
            "XYLITOL_FAKE_TOOL_RESULT" => Some("ok".to_string()),
            _ => None,
        };
        let script = FakeScript::from_env(&get_env);
        assert_eq!(script.text.as_deref(), Some("hi"));
        assert_eq!(script.slow_stream, Some((3, 10)));
        assert_eq!(script.slow_stream_chunk_chars, Some(40));
        assert_eq!(
            script.tool_call.as_ref().map(|(name, _)| name.as_str()),
            Some("read")
        );
        assert_eq!(script.tool_result.as_deref(), Some("ok"));
    }

    #[test]
    fn provider_build_consumes_script_once() {
        let script = FakeScriptHandle::new();
        script.set_text("only once");
        let _ = build_provider_with_script(&fake_config(), None, &script);
        assert!(script.lock().text.is_none());
        assert!(script.lock().slow_stream.is_none());
    }

    #[test]
    fn separate_handles_do_not_share_state() {
        let first = FakeScriptHandle::new();
        let second = FakeScriptHandle::new();
        first.set_text("first");
        let _ = build_provider_with_script(&fake_config(), None, &second);
        assert_eq!(first.lock().text.as_deref(), Some("first"));
    }
}
