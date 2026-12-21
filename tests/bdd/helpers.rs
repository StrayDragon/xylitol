use std::cell::RefCell;
use std::sync::Arc;

use xylitol::XyDriverError;
use xylitol_official_plugin_hooks::{HookDispatcher, HookEvent, HookPhase};
use xylitol_official_plugin_session::LogSessionStore;
use xylitol_runtime::agent::capabilities::AgentCapabilities;
use xylitol_runtime::agent::runtime::AgentRuntime;
use xylitol_runtime::agent::tools::ToolSet;

use crate::bdd::fixtures::AgentState;

pub(crate) fn scripted_provider(
    script: &xylitol_kernel::provider::factory::FakeScriptHandle,
    config: &xylitol_plugin_sdk::model::XyModelConfig,
) -> Arc<dyn xylitol_plugin_sdk::XyModel> {
    xylitol_kernel::provider::factory::build_provider_with_script(config, None, script)
}

pub(crate) fn scripted_model_builder(
    script: &xylitol_kernel::provider::factory::FakeScriptHandle,
) -> xylitol_plugin_sdk::XyModelBuilder {
    let script = script.clone();
    Arc::new(move |config: &xylitol_plugin_sdk::model::XyModelConfig| {
        xylitol_kernel::provider::factory::build_provider_with_script(config, None, &script)
    })
}

pub(crate) fn result_ok_str(r: &RefCell<Option<Result<String, XyDriverError>>>) -> String {
    let guard = r.borrow();
    guard.as_ref().unwrap().as_ref().unwrap().clone()
}

pub(crate) fn strip_quotes(s: &str) -> String {
    let s = s.trim();
    let s = if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    };
    s.replace("\\n", "\n").replace("\\\"", "\"")
}

pub(crate) fn check_or_contains(haystack: &str, or_clause: &str) -> bool {
    let lower = haystack.to_lowercase();
    or_clause
        .split(" 或 ")
        .any(|c| lower.contains(&strip_quotes(c).to_lowercase()))
}

pub(crate) fn make_agent(agent: &AgentState) -> AgentRuntime {
    make_agent_with_store(agent).0
}

pub(crate) fn make_agent_with_store(
    agent: &AgentState,
) -> (AgentRuntime, Arc<dyn xylitol_plugin_sdk::XySessionStore>) {
    let dir = tempfile::tempdir().unwrap();
    use std::sync::Arc;
    let store: Arc<dyn xylitol_plugin_sdk::XySessionStore> =
        Arc::new(LogSessionStore::new(dir.keep()));
    let sink: Arc<dyn xylitol_plugin_sdk::XyEventSink> =
        Arc::new(xylitol_kernel::event::EventBus::new());
    let hook_bus: Option<Arc<dyn xylitol::XyHookBus>> = if agent.real_hooks.get() {
        let config = xylitol_official_plugin_hooks::HooksConfig {
            global: agent.hook_entries.borrow().clone(),
            ..Default::default()
        };
        Some(Arc::new(HookDispatcher::new(&config)))
    } else {
        agent
            .wiring_hook_log
            .borrow()
            .clone()
            .map(|log| log as Arc<dyn xylitol::XyHookBus>)
    };
    let todo = xylitol_official_plugin_todo::SessionAgentTodoGateway::new(store.clone());
    let mut tools = xylitol_official_plugin_tools::core_tools();
    tools.extend(xylitol_official_plugin_todo::todo_tools(todo));
    let mut session = AgentCapabilities::new(
        agent.registry.borrow().clone(),
        ToolSet::from_iter(tools),
        store.clone(),
        sink,
        Some("you are helpful".into()),
        Vec::new(),
        Vec::new(),
        ".".into(),
        None,
        scripted_model_builder(&agent.fake_script),
        xylitol_runtime::permission::allow_all_permission(),
        xylitol_runtime::agent::capabilities::QueueMode::default(),
        xylitol_runtime::agent::capabilities::QueueMode::default(),
        hook_bus,
    );
    session.install_compaction(xylitol_kernel::composition::official_compaction_factory());
    session.set_obs_gate(agent.obs_gate.clone());
    if session.current_model().is_none()
        && let Some(id) = agent.registry.borrow().list().first().map(|m| m.id.clone())
    {
        let _ = futures::executor::block_on(session.select_model(&id));
    }
    (AgentRuntime::new(session), store)
}

pub(crate) fn bind_session_or_panic(agent: &mut AgentRuntime, session_id: impl Into<String>) {
    agent.bind_session(session_id).expect("bind_session");
}

pub(crate) async fn agent_submit_root(
    agent: &mut AgentRuntime,
    prompt: &str,
) -> xylitol_runtime::agent::XyEventStream {
    if agent.session_id().is_none() {
        bind_session_or_panic(agent, uuid::Uuid::new_v4().to_string());
    }
    agent.submit_root(prompt).await
}

pub(crate) async fn agent_submit_root_with_id(
    agent: &mut AgentRuntime,
    prompt: &str,
    session_id: &str,
) -> xylitol_runtime::agent::XyEventStream {
    bind_session_or_panic(agent, session_id.to_string());
    agent.submit_root(prompt).await
}

pub(crate) async fn agent_submit_turn(
    agent: &mut AgentRuntime,
    parts: Vec<xylitol_plugin_sdk::message::AgentPart>,
    context: Vec<xylitol_plugin_sdk::message::AgentMessage>,
    system_prompt: Option<String>,
) -> xylitol_runtime::agent::XyEventStream {
    if agent.session_id().is_none() {
        bind_session_or_panic(agent, uuid::Uuid::new_v4().to_string());
    }
    agent.submit_turn(parts, context, system_prompt).await
}

pub(crate) async fn run_wiring_operation(
    agent: &AgentState,
    op: &str,
) -> Result<(), XyDriverError> {
    use xylitol::embed::XySessionOps;
    use xylitol::embed::assemble_driver;
    use xylitol_plugin_sdk::session::SessionTreeKind;

    match op {
        "确保新会话" => {
            let _ = agent.ensure_wiring_hook_log();
            let (mut runtime, store) = make_agent_with_store(agent);
            let orphan = uuid::Uuid::new_v4().to_string();
            bind_session_or_panic(&mut runtime, orphan);
            let mut driver = assemble_driver(runtime, store);
            driver.session_tree(SessionTreeKind::MessageHistory).await?;
            Ok(())
        }
        "选择模型 fake" => {
            let _ = agent.ensure_wiring_hook_log();
            ensure_wiring_fake_model(agent, true);
            let (runtime, store) = make_agent_with_store(agent);
            let mut driver = assemble_driver(runtime, store);
            driver.select_model("fake").await.map(|_| ())
        }
        "设置思考级别 high" => {
            let _ = agent.ensure_wiring_hook_log();
            ensure_wiring_fake_model(agent, true);
            let (runtime, store) = make_agent_with_store(agent);
            let mut driver = assemble_driver(runtime, store);
            driver.select_model("fake").await?;
            if let Some(log) = agent.wiring_hook_log.borrow().as_ref() {
                log.calls.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            driver.set_thinking_level("high".into()).await.unwrap();
            Ok(())
        }
        "打开会话树" => {
            let _ = agent.ensure_wiring_hook_log();
            let (mut runtime, store) = make_agent_with_store(agent);
            let orphan = uuid::Uuid::new_v4().to_string();
            bind_session_or_panic(&mut runtime, orphan);
            let mut driver = assemble_driver(runtime, store);
            driver
                .session_tree(SessionTreeKind::MessageHistory)
                .await
                .map(|_| ())
        }
        "切换会话 target" => {
            let _ = agent.ensure_wiring_hook_log();
            let (mut runtime, store) = make_agent_with_store(agent);
            let current = uuid::Uuid::new_v4().to_string();
            let target = "target".to_string();
            store.create(&current, Some("."), None).await?;
            store.create(&target, Some("."), None).await?;
            bind_session_or_panic(&mut runtime, current);
            let mut driver = assemble_driver(runtime, store);
            driver.switch_session(&target).await.map(|_| ())
        }
        "执行 bash" => {
            let _ = agent.ensure_wiring_hook_log();
            let (runtime, store) = make_agent_with_store(agent);
            let mut driver = assemble_driver(runtime, store);
            xylitol_kernel::driver::XyDriver::bash_run(&mut driver, "true", false)
                .await?
                .await
                .map(|_| ())
        }
        other => Err(format!("未知操作: {other}").into()),
    }
}

pub(crate) fn ensure_wiring_fake_model(agent: &AgentState, thinking: bool) {
    use xylitol_plugin_sdk::model::XyModelMeta;
    use xylitol_plugin_sdk::model::{XyModelConfig, XyModelKind};
    let mut reg = agent.registry.borrow_mut();
    if reg.find("fake").is_some() {
        return;
    }
    reg.register(XyModelMeta {
        id: "fake".into(),
        config: XyModelConfig {
            kind: XyModelKind::Fake,
            api_key: String::new(),
            model: "fake-model".into(),
            base_url: None,
            api: None,
            compat: None,
            prompt_cache: None,
        },
        display_name: "Fake".into(),
        thinking,
        context_window: 200_000,
        api: String::new(),
        provider: String::new(),
        cost_input: 0.0,
        cost_output: 0.0,
        cost_cache_read: 0.0,
        cost_cache_write: 0.0,
        max_tokens: 0,
        thinking_levels: if thinking {
            vec!["off".into(), "high".into()]
        } else {
            vec!["off".into()]
        },
        thinking_level_map: Default::default(),
    });
}

pub(crate) async fn dispatch_hook(agent: &AgentState, event: HookEvent, phase: HookPhase) {
    agent
        .last_hook_stdin
        .replace(Some(event.to_json_context(phase)));
    let dispatcher = HookDispatcher::new(&xylitol_official_plugin_hooks::HooksConfig {
        global: agent.hook_entries.borrow().clone(),
        ..Default::default()
    });
    agent
        .hook_result
        .replace(Some(dispatcher.dispatch(&event, phase).await));
}

#[macro_export]
macro_rules! tool_call {
    ($tool:expr, $ctx:expr, $json:expr, $ws:expr) => {
        match $tool.execute(&$ctx, $json).await {
            Ok(r) => $ws.last_result.replace(Some(Ok(r))),
            Err(e) => $ws
                .last_result
                .replace(Some(Err(XyDriverError::from(e.to_string())))),
        }
    };
}

pub(crate) async fn with_test_timeout<F, Fut>(
    f: F,
) -> Result<Fut::Output, tokio::time::error::Elapsed>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future,
{
    with_test_timeout_for(std::time::Duration::from_secs(10), f).await
}

pub(crate) async fn with_test_timeout_for<F, Fut>(
    budget: std::time::Duration,
    f: F,
) -> Result<Fut::Output, tokio::time::error::Elapsed>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future,
{
    tokio::time::timeout(budget, f()).await
}

pub(crate) fn python3() -> &'static str {
    static PY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PY.get_or_init(|| {
        for candidate in ["python3.13", "python3.12", "python3.11", "python3"] {
            let ok = std::process::Command::new(candidate)
                .args(["-c", "import tomllib"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                return candidate.to_string();
            }
        }
        "python3".to_string()
    })
}

/// ~keep 与 justfile 的 XYLITOL_PY 同源：uv run 拥有解释器（pyproject requires-python）。
pub(crate) fn repo_script(script: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new("uv");
    cmd.args(["run", "python", script]);
    cmd
}

pub(crate) fn python_flock_probe(path: &std::path::Path) -> Option<i32> {
    let script = format!(
        "import fcntl, sys\nf=open({path:?}, 'r+')\ntry:\n fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)\n sys.exit(0)\nexcept BlockingIOError:\n sys.exit(2)\n",
        path = path
    );
    std::process::Command::new(python3())
        .arg("-c")
        .arg(&script)
        .status()
        .ok()
        .and_then(|s| s.code())
}

pub(crate) fn python_hold_lock(path: &std::path::Path) -> std::process::Child {
    let script = format!(
        "import fcntl, sys, time\nf=open({path:?}, 'r+')\nfcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)\nsys.stdout.write('held\\n')\nsys.stdout.flush()\ntime.sleep(60)\n",
        path = path
    );
    let mut child = std::process::Command::new(python3())
        .arg("-c")
        .arg(&script)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("python3 hold session.lock");
    let mut stdout = child.stdout.take().expect("hold stdout");
    let mut buf = [0u8; 4];
    std::io::Read::read_exact(&mut stdout, &mut buf).expect("wait until held");
    assert_eq!(&buf, b"held", "python hold handshake");
    child
}

pub(crate) fn kill_child(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{with_test_timeout, with_test_timeout_for};

    #[tokio::test(flavor = "current_thread")]
    async fn completes_within_budget() {
        let out = with_test_timeout(|| async { 42u32 })
            .await
            .expect("短主体 MUST 在默认预算内完成");
        assert_eq!(out, 42);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn times_out_when_deadlocked() {
        let out = with_test_timeout_for(Duration::from_millis(50), || async {
            std::future::pending::<u32>().await
        })
        .await;
        assert!(out.is_err(), "挂死主体 MUST 以超时失败而非挂起");
    }
}
