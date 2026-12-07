use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_plugin_sdk::{
    AgentMessage, AgentPart, LoopChain, ObsSessionContext, XyBatchMode, XyEvent, XyHookBus,
    XyLlmMessage, XyToolCatalog, XyToolDispatch, XyToolError, XyToolErrorKind, XyToolOutcome,
};

use super::hooks::AgentHooks;

use super::tool_exec::{ToolExecEnv, prepare_call, run_one};
use crate::agent::tools::{ToolCatalog, ToolSet};

type PermissionCheck = dyn Fn(&str, &str) -> Option<String> + Send + Sync;

struct NestedCallGuard<'a>(&'a AtomicUsize);

impl Drop for NestedCallGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct DispatchHandle {
    tools: ToolSet,
    hooks: AgentHooks,
    hook_bus: Option<Arc<dyn XyHookBus>>,
    permission_check: Option<Arc<PermissionCheck>>,
    cancel: CancellationToken,
    turn_id: Option<String>,
    batch_mode: XyBatchMode,
    workspace: String,
    workspaces: Vec<String>,
    obs_session: ObsSessionContext,
    obs_gate: xylitol_plugin_sdk::ObsGate,
    loop_chain: LoopChain,
    step_index: u32,
    parent_call_id: String,
    catalog: Arc<ToolCatalog>,
    max_nested: usize,
    nested: AtomicUsize,
    sequence: AtomicUsize,
    progress_tx: Option<mpsc::Sender<String>>,
    nested_calls: std::sync::Mutex<Vec<serde_json::Value>>,
}

impl DispatchHandle {
    pub(crate) fn new(
        env: &ToolExecEnv<'_>,
        parent_call_id: &str,
        max_nested: usize,
        progress_tx: Option<mpsc::Sender<String>>,
    ) -> Self {
        let catalog = Arc::new(ToolCatalog::from_toolset(env.tools, None));
        Self {
            tools: env.tools.clone(),
            hooks: env.hooks.clone(),
            hook_bus: env.hook_bus.clone(),
            permission_check: env.permission_check.clone(),
            cancel: env.cancel.clone(),
            turn_id: env.turn_id.map(str::to_string),
            batch_mode: env.batch_mode,
            workspace: env.workspace.to_string(),
            workspaces: env.workspaces.to_vec(),
            obs_session: env.obs_session.clone(),
            obs_gate: env.obs_gate.clone(),
            loop_chain: env.loop_chain.clone(),
            step_index: env.step_index,
            parent_call_id: parent_call_id.to_string(),
            catalog,
            max_nested,
            nested: AtomicUsize::new(0),
            sequence: AtomicUsize::new(0),
            progress_tx,
            nested_calls: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn env(&self) -> ToolExecEnv<'_> {
        ToolExecEnv {
            tools: &self.tools,
            hooks: &self.hooks,
            hook_bus: &self.hook_bus,
            permission_check: &self.permission_check,
            cancel: &self.cancel,
            turn_id: self.turn_id.as_deref(),
            batch_mode: self.batch_mode,
            workspace: &self.workspace,
            workspaces: &self.workspaces,
            obs_session: &self.obs_session,
            obs_gate: &self.obs_gate,
            loop_chain: &self.loop_chain,
            step_index: self.step_index,
        }
    }

    fn next_id(&self) -> String {
        let n = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        format!("{}:code:{n}", self.parent_call_id)
    }
}

#[async_trait]
impl XyToolDispatch for DispatchHandle {
    async fn call(
        &self,
        _parent_call_id: &str,
        name: &str,
        args: serde_json::Value,
    ) -> Result<XyToolOutcome, XyToolError> {
        if name == "run_code" {
            return Err(XyToolError::InvalidArgs(
                "run_code cannot be called recursively".into(),
            ));
        }
        let Some(tool) = self.tools.get(name) else {
            return Err(XyToolError::InvalidArgs(format!("unknown tool: {name}")));
        };
        let canonical = tool.name();
        if self.catalog.describe(canonical).is_none() {
            return Err(XyToolError::InvalidArgs(format!(
                "tool is not available to codemode: {canonical}"
            )));
        }
        let previous = self.nested.fetch_add(1, Ordering::Relaxed);
        if previous >= self.max_nested {
            self.nested.fetch_sub(1, Ordering::Relaxed);
            return Err(XyToolError::InvalidArgs(format!(
                "nested tool call limit exceeded ({})",
                self.max_nested
            )));
        }
        let _nested_guard = NestedCallGuard(&self.nested);
        let id = self.next_id();
        let env = self.env();
        let call = prepare_call(&env, &id, name, &args, None).await;
        if call.stop_run {
            return Err(XyToolError::InvalidArgs(
                "nested call stopped by middleware".into(),
            ));
        }
        if let Some(fault) = call.fault {
            return Err(XyToolError::ExecutionFailed(anyhow::anyhow!(
                fault.message()
            )));
        }
        if let Some(reason) = call.denied_reason {
            return Err(XyToolError::PermissionDenied(reason));
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<XyEvent>();
        let started = std::time::Instant::now();
        let outcome = run_one(&env, &call, tx, None, 0).await;
        let elapsed_ms = started.elapsed().as_millis();
        while let Ok(event) = rx.try_recv() {
            if let XyEvent::ToolExecutionUpdate { output, .. } = event
                && let Some(progress) = &self.progress_tx
            {
                let _ = progress.send(output).await;
            }
        }
        if outcome.stop_run {
            return Err(XyToolError::InvalidArgs(
                "nested call stopped by middleware".into(),
            ));
        }
        if let Some(fault) = outcome.fault {
            return Err(XyToolError::ExecutionFailed(anyhow::anyhow!(
                fault.message()
            )));
        }
        let (parts, details, is_error) = match outcome.message {
            AgentMessage::Llm(XyLlmMessage::ToolResultMessage {
                content,
                details,
                is_error,
                ..
            }) => (content, details, is_error),
            other => (vec![AgentPart::text(other.text())], None, false),
        };
        let args_preview = preview(&args, 120);
        let nested_error_kind = details
            .as_ref()
            .and_then(|details| details.get("error_kind"))
            .cloned()
            .or_else(|| is_error.then_some(serde_json::json!("execution_failed")));
        self.nested_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(serde_json::json!({
                "name": name,
                "args_preview": args_preview,
                "ok": !is_error,
                "error_kind": nested_error_kind,
                "elapsed_ms": elapsed_ms,
            }));
        Ok(XyToolOutcome {
            parts,
            details,
            is_error,
            error_kind: is_error.then_some(XyToolErrorKind::ExecutionFailed),
        })
    }

    fn catalog(&self) -> Arc<dyn XyToolCatalog> {
        self.catalog.clone()
    }

    fn nested_summary(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!(
            self.nested_calls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        ))
    }
}

fn preview(value: &serde_json::Value, limit: usize) -> String {
    let text = value.to_string();
    if text.len() <= limit {
        return text;
    }
    let mut cut = limit;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use serde_json::{Value, json};

    use super::*;
    use xylitol_plugin_sdk::{XyTool, XyToolCtx, XyToolExposure};

    struct Stub(&'static str, XyToolExposure);

    #[async_trait]
    impl XyTool for Stub {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "stub"
        }
        fn parameters_schema(&self) -> Value {
            json!({"type": "object"})
        }
        fn exposure(&self) -> XyToolExposure {
            self.1
        }
        async fn execute_outcome(
            &self,
            _: &XyToolCtx,
            _: Value,
        ) -> Result<XyToolOutcome, XyToolError> {
            Ok(XyToolOutcome::text("ok"))
        }
    }

    fn env<'a>(tools: &'a ToolSet) -> ToolExecEnv<'a> {
        static HOOKS: std::sync::OnceLock<AgentHooks> = std::sync::OnceLock::new();
        static CHAIN: std::sync::OnceLock<LoopChain> = std::sync::OnceLock::new();
        static OBS: std::sync::OnceLock<ObsSessionContext> = std::sync::OnceLock::new();
        static GATE: std::sync::OnceLock<xylitol_plugin_sdk::ObsGate> = std::sync::OnceLock::new();
        static CANCEL: std::sync::OnceLock<CancellationToken> = std::sync::OnceLock::new();
        ToolExecEnv {
            tools,
            hooks: HOOKS.get_or_init(AgentHooks::empty),
            hook_bus: &None,
            permission_check: &None,
            cancel: CANCEL.get_or_init(CancellationToken::new),
            turn_id: None,
            batch_mode: XyBatchMode::Sequential,
            workspace: "/tmp",
            workspaces: &[],
            obs_session: OBS.get_or_init(ObsSessionContext::default),
            obs_gate: GATE.get_or_init(xylitol_plugin_sdk::ObsGate::process),
            loop_chain: CHAIN.get_or_init(LoopChain::default),
            step_index: 0,
        }
    }

    #[tokio::test]
    async fn dispatch_rejects_recursion_and_hidden_tools() {
        let set = ToolSet::from_iter(vec![
            Arc::new(Stub("read", XyToolExposure::Direct)) as Arc<dyn XyTool>,
            Arc::new(Stub("run_code", XyToolExposure::ModelOnly)) as Arc<dyn XyTool>,
            Arc::new(Stub("secret", XyToolExposure::Hidden)) as Arc<dyn XyTool>,
        ]);
        let handle = DispatchHandle::new(&env(&set), "outer", 4, None);
        assert!(handle.call("outer", "run_code", json!({})).await.is_err());
        assert!(handle.call("outer", "secret", json!({})).await.is_err());
    }

    #[tokio::test]
    async fn early_return_releases_nested_quota() {
        let set = ToolSet::from_iter(vec![
            Arc::new(Stub("read", XyToolExposure::Direct)) as Arc<dyn XyTool>
        ]);
        let mut hooks = AgentHooks::empty();
        hooks.add_before(Arc::new(|_name, _id, args| {
            (args.get("deny").and_then(|v| v.as_bool()) == Some(true))
                .then(|| "denied by fixture".to_string())
        }));
        let chain = LoopChain::default();
        let obs = ObsSessionContext::default();
        let gate = xylitol_plugin_sdk::ObsGate::new();
        let cancel = CancellationToken::new();
        let env = ToolExecEnv {
            tools: &set,
            hooks: &hooks,
            hook_bus: &None,
            permission_check: &None,
            cancel: &cancel,
            turn_id: None,
            batch_mode: XyBatchMode::Sequential,
            workspace: "/tmp",
            workspaces: &[],
            obs_session: &obs,
            obs_gate: &gate,
            loop_chain: &chain,
            step_index: 0,
        };
        let handle = DispatchHandle::new(&env, "outer", 1, None);
        let denied = handle.call("outer", "read", json!({"deny": true})).await;
        assert!(denied.is_err(), "denied call must fail");
        let ok = handle
            .call("outer", "read", json!({}))
            .await
            .expect("quota must be released after the early return");
        assert!(!ok.is_error);
    }

    #[tokio::test]
    async fn dispatch_calls_visible_tool() {
        let set = ToolSet::from_iter(vec![
            Arc::new(Stub("read", XyToolExposure::Direct)) as Arc<dyn XyTool>
        ]);
        let handle = DispatchHandle::new(&env(&set), "outer", 4, None);
        let result = handle.call("outer", "read", json!({})).await.expect("call");
        assert!(!result.is_error);
        let summary = handle.nested_summary().expect("nested summary");
        assert_eq!(summary[0]["name"], "read");
        assert_eq!(summary[0]["ok"], true);
    }
}
