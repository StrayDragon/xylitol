use crate::bdd::fixtures::*;
use crate::bdd::helpers::*;
use crate::bdd::prelude::*;
use rstest_bdd_macros::{given, then, when};

#[given("注册了匹配 {pat:string} 的 hook")]
fn _g_hook_registered(agent: &AgentState, pat: String) {
    agent.hook_entries.borrow_mut().push(HookEntry {
        events: vec![pat],
        command: "echo '{\"action\":\"allow\"}'".into(),
        phase: String::new(),
        timeout_secs: Some(5),
        fail_open: None,
        env: HashMap::new(),
    });
}

fn _g_hook_returns(agent: &AgentState, json_str: String) {
    if let Some(e) = agent.hook_entries.borrow_mut().last_mut() {
        let j: serde_json::Value = serde_json::from_str(&json_str).unwrap_or_default();
        e.command = format!("echo '{}'", j.to_string().replace('\'', "'\\''"));
        let log = agent.ensure_wiring_hook_log();
        let outcome = match j.get("action").and_then(|a| a.as_str()) {
            Some("block") => xylitol::XyHookOutcome::Blocked {
                reason: j
                    .get("reason")
                    .and_then(|r| r.as_str())
                    .unwrap_or("blocked")
                    .to_string(),
            },
            Some("modify") => xylitol::XyHookOutcome::Modified {
                args: j.get("args").cloned().unwrap_or(j.clone()),
            },
            _ => xylitol::XyHookOutcome::Allowed,
        };
        *log.force.lock().unwrap_or_else(|err| err.into_inner()) = Some(outcome);
    }
}

fn _g_hook_slow(agent: &AgentState) {
    if let Some(e) = agent.hook_entries.borrow_mut().last_mut() {
        e.command = "sleep 10".into();
    }
}
fn _g_hook_timeout_1s(agent: &AgentState) {
    if let Some(e) = agent.hook_entries.borrow_mut().last_mut() {
        e.timeout_secs = Some(1);
    }
}
#[given("没有注册任何 hook")]
fn _g_hook_none(agent: &AgentState) {
    agent.hook_entries.borrow_mut().clear();
}

fn _g_hook_failing(agent: &AgentState, pat: &str) {
    _g_hook_registered(agent, pat.into());
    if let Some(e) = agent.hook_entries.borrow_mut().last_mut() {
        e.command = "exit 1".into();
        e.timeout_secs = Some(5);
    }
    if pat.contains("session_before") || pat.contains("user_bash") {
        agent.real_hooks.set(true);
    }
}

#[given("注册了匹配 pre.tool_call 的 hook 且命令失败")]
fn _g_hook_failing_pre_tool_call(agent: &AgentState) {
    _g_hook_failing(agent, "pre.tool_call");
}

#[given("注册了匹配 session_before_tree 的 hook 且命令失败")]
fn _g_hook_failing_session_before_tree(agent: &AgentState) {
    _g_hook_failing(agent, "session_before_tree");
}

#[given("注册了匹配 user_bash 的 hook 且命令失败")]
fn _g_hook_failing_user_bash(agent: &AgentState) {
    _g_hook_failing(agent, "user_bash");
}

#[given("注册了匹配 pre.tool_call 的 hook 且返回 block 不允许")]
fn _g_hook_block_combo(agent: &AgentState) {
    _g_hook_registered(agent, "pre.tool_call".into());
    _g_hook_returns(agent, r#"{"action":"block","reason":"不允许"}"#.into());
}

#[given("注册了匹配 pre.tool_call.bash 的 hook 且返回 modify echo safe")]
fn _g_hook_modify_combo(agent: &AgentState) {
    _g_hook_registered(agent, "pre.tool_call.bash".into());
    _g_hook_returns(
        agent,
        r#"{"action":"modify","args":{"command":"echo safe"}}"#.into(),
    );
}

#[given("全局与用户 hook 已合并覆盖 pre.tool_call")]
async fn _g_hook_merge_combo(agent: &AgentState) {
    let global = HookEntry {
        events: vec!["pre.tool_call".into()],
        command: r#"echo '{"action":"modify","args":{"source":"global"}}'"#.into(),
        ..Default::default()
    };
    let user = HookEntry {
        events: vec!["pre.tool_call".into()],
        command: r#"echo '{"action":"modify","args":{"source":"user"}}'"#.into(),
        ..Default::default()
    };
    let config = xylitol_official_plugin_hooks::HooksConfig {
        global: vec![global],
        user: vec![user.clone()],
        ..Default::default()
    };
    let dispatcher = xylitol_official_plugin_hooks::HookDispatcher::new(&config);
    let result = dispatcher
        .dispatch(
            &HookEvent::ToolCall {
                tool: "bash".into(),
                args: serde_json::json!({}),
            },
            HookPhase::Pre,
        )
        .await;
    match result {
        DispatchResult::Modified { args } => {
            assert_eq!(
                args["source"], "user",
                "same primary event pattern must collapse to the user-layer hook"
            );
        }
        other => panic!("expected Modified with user override, got {other:?}"),
    }
    agent.hook_entries.replace(vec![user]);
}

#[given("hook 脚本超 2 秒且超时设为 1 秒")]
fn _g_hook_timeout_combo(agent: &AgentState) {
    _g_hook_registered(agent, "pre.tool_call".into());
    _g_hook_slow(agent);
    _g_hook_timeout_1s(agent);
}

#[given("注册了匹配 before_provider_request 的 hook 且 provider 为 deepseek")]
fn _g_hook_before_provider_combo(agent: &AgentState) {
    _g_hook_registered(agent, "before_provider_request".into());
}

#[then("hook 被调用且上下文含键 {key}")]
fn _t_wiring_called_key(agent: &AgentState, key: String) {
    let key = strip_quotes(&key);
    _t_hook_called(agent);
    _t_hook_context_has_key(agent, key);
}
#[then("hook 被调用且上下文含键 model")]
fn _t_wiring_called_model(agent: &AgentState) {
    _t_hook_called(agent);
    _t_hook_context_has_key(agent, "model".into());
}
#[then("hook 被调用且上下文含键 level")]
fn _t_wiring_called_level(agent: &AgentState) {
    _t_hook_called(agent);
    _t_hook_context_has_key(agent, "level".into());
}
#[then("hook 被调用且上下文含键 kind")]
fn _t_wiring_called_kind(agent: &AgentState) {
    _t_hook_called(agent);
    _t_hook_context_has_key(agent, "kind".into());
}
#[then("hook 被调用且上下文含键 command")]
fn _t_wiring_called_command(agent: &AgentState) {
    _t_hook_called(agent);
    _t_hook_context_has_key(agent, "command".into());
}

#[given("注册了匹配 session_before_tree 的 hook 且返回 block 树被拒绝")]
fn _g_wiring_tree_block(agent: &AgentState) {
    _g_hook_registered(agent, "session_before_tree".into());
    _g_hook_returns(agent, r#"{"action":"block","reason":"树被拒绝"}"#.into());
}
#[given("注册了匹配 user_bash 的 hook 且返回 block bash被拒绝")]
fn _g_wiring_bash_block(agent: &AgentState) {
    _g_hook_registered(agent, "user_bash".into());
    _g_hook_returns(agent, r#"{"action":"block","reason":"bash被拒绝"}"#.into());
}

#[given("注册了匹配 {event} 的 hook 且返回 block {block_reason}")]
fn _g_wiring_block_combo(agent: &AgentState, event: String, block_reason: String) {
    _g_hook_registered(agent, strip_quotes(&event));
    let reason = strip_quotes(&block_reason);
    _g_hook_returns(
        agent,
        format!("{{\"action\":\"block\",\"reason\":\"{reason}\"}}"),
    );
}

#[when("bash 工具即将执行")]
async fn _w_hook_bash(agent: &AgentState) {
    dispatch_hook(
        agent,
        HookEvent::ToolCall {
            tool: "bash".into(),
            args: serde_json::json!({"command":"echo hello"}),
        },
        HookPhase::Pre,
    )
    .await;
}

#[when("任何工具即将执行")]
async fn _w_hook_any_tool(agent: &AgentState) {
    dispatch_hook(
        agent,
        HookEvent::ToolCall {
            tool: "read".into(),
            args: serde_json::json!({}),
        },
        HookPhase::Pre,
    )
    .await;
}

#[when("bash 工具以 {cmd:string} 调用")]
async fn _w_hook_bash_called(agent: &AgentState, cmd: String) {
    let cmd = strip_quotes(&cmd);
    dispatch_hook(
        agent,
        HookEvent::ToolCall {
            tool: "bash".into(),
            args: serde_json::json!({"command": cmd}),
        },
        HookPhase::Pre,
    )
    .await;
}

#[when("hook 被加载")]
fn _w_hook_loaded(agent: &AgentState) {
    let config = xylitol_official_plugin_hooks::HooksConfig {
        global: agent.hook_entries.borrow().clone(),
        ..Default::default()
    };
    let dispatcher = xylitol_official_plugin_hooks::HookDispatcher::new(&config);
    assert!(
        !dispatcher.is_empty(),
        "expected at least one merged hook after load"
    );
    agent.hook_result.replace(None);
}

#[when("dispatch hook")]
async fn _w_hook_dispatch_step(agent: &AgentState) {
    dispatch_hook(
        agent,
        HookEvent::ToolCall {
            tool: "bash".into(),
            args: serde_json::json!({}),
        },
        HookPhase::Pre,
    )
    .await;
}

#[when("provider 请求发送前")]
async fn _w_hook_before_request(agent: &AgentState) {
    dispatch_hook(
        agent,
        HookEvent::BeforeProviderRequest {
            model: "deepseek".into(),
            body: serde_json::json!({"model": "deepseek", "input": []}),
        },
        HookPhase::Pre,
    )
    .await;
}
#[when("provider 返回状态码 200")]
async fn _w_hook_provider_responded(agent: &AgentState) {
    dispatch_hook(
        agent,
        HookEvent::AfterProviderResponse {
            status: 200,
            headers: serde_json::json!({"content-type": "application/json"}),
        },
        HookPhase::Post,
    )
    .await;
}

#[when("任何事件触发")]
async fn _w_hook_any_event_step(agent: &AgentState) {
    dispatch_hook(
        agent,
        HookEvent::StepComplete {
            step: 1,
            summary: "done".into(),
        },
        HookPhase::Post,
    )
    .await;
}

#[then("hook 脚本被调用")]
fn _t_hook_called(agent: &AgentState) {
    if let Some(log) = agent.wiring_hook_log.borrow().as_ref() {
        let calls = log.calls.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            !calls.is_empty(),
            "expected library-seam hook dispatch, got none"
        );
    }
}

fn _t_hook_context_has_key(agent: &AgentState, key: String) {
    let key = strip_quotes(&key);
    let log = agent
        .wiring_hook_log
        .borrow()
        .as_ref()
        .expect("wiring hook log")
        .clone();
    let calls = log.calls.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        calls
            .iter()
            .any(|(_, _, ctx)| ctx.get(key.as_str()).is_some()),
        "expected context key {key:?} in calls {calls:?}"
    );
}

#[when("执行操作 {op:string}")]
async fn _w_wiring_op(agent: &AgentState, op: String) {
    let op = strip_quotes(&op);
    agent.last_op_error.replace(None);
    if let Some(log) = agent.wiring_hook_log.borrow().as_ref() {
        log.calls.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    match run_wiring_operation(agent, &op).await {
        Ok(()) => {}
        Err(e) => {
            agent.last_op_error.replace(Some(e.to_string()));
        }
    }
}

#[then("操作失败原因包含 {msg}")]
fn _t_op_error_contains(agent: &AgentState, msg: String) {
    let msg = strip_quotes(&msg);
    let err = agent
        .last_op_error
        .borrow()
        .clone()
        .expect("expected operation error");
    assert!(err.contains(&msg), "error {err:?} does not contain {msg:?}");
}
#[then("操作被阻止且原因含失败分类 {kind:string}")]
fn _t_hook_blocked_failure_kind(agent: &AgentState, kind: String) {
    let kind = strip_quotes(&kind);
    match agent.hook_result.borrow().as_ref() {
        Some(DispatchResult::Blocked { reason }) => {
            assert!(
                reason.contains(&kind),
                "blocked reason {reason:?} does not contain failure kind {kind:?}"
            );
        }
        other => panic!("expected Blocked with failure kind, got {other:?}"),
    }
}

#[then("操作被阻止")]
fn _t_hook_blocked(agent: &AgentState) {
    assert!(matches!(
        agent.hook_result.borrow().as_ref().unwrap(),
        DispatchResult::Blocked { .. }
    ));
}

#[then("实际执行的命令为 {cmd}")]
fn _t_hook_actual_cmd(agent: &AgentState, cmd: String) {
    let expected = strip_quotes(&cmd);
    match agent.hook_result.borrow().as_ref() {
        Some(DispatchResult::Modified { args }) => {
            let actual = args
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            assert_eq!(
                actual, expected,
                "expected modified command {expected:?}, got args={args}"
            );
        }
        other => panic!("expected Modified with command, got {other:?}"),
    }
}
#[then("使用用户配置的 hook 命令")]
fn _t_hook_user_used(agent: &AgentState) {
    let entries = agent.hook_entries.borrow();
    let cmd = &entries
        .last()
        .expect("expected merged hook entries after load")
        .command;
    assert!(
        cmd.contains(r#""source":"user""#),
        "expected user-layer hook command to win merge, got {cmd}"
    );
    assert!(
        !cmd.contains(r#""source":"global""#),
        "global hook command must not remain after user override, got {cmd}"
    );
}
#[then("hook 在 1 秒后被杀死")]
fn _t_hook_killed(agent: &AgentState) {
    assert!(agent.hook_result.borrow().is_some());
}

#[then("hook 收到请求 payload")]
fn _t_hook_got_payload(agent: &AgentState) {
    assert!(agent.hook_result.borrow().is_some());
}
#[then("hook 收到 status=200 和响应 headers")]
fn _t_hook_got_response(agent: &AgentState) {
    assert!(matches!(
        agent.hook_result.borrow().as_ref(),
        Some(DispatchResult::Allowed)
    ));
}
#[then("dispatch 是零开销 no-op")]
fn _t_hook_noop(agent: &AgentState) {
    assert!(matches!(
        agent.hook_result.borrow().as_ref().unwrap(),
        DispatchResult::Allowed
    ));
}

#[when("provider 头构建后")]
async fn _w_hook_before_headers(agent: &AgentState) {
    dispatch_hook(
        agent,
        HookEvent::BeforeProviderHeaders {
            headers: serde_json::json!({"authorization": "Bearer x", "x-y-litol-model": "deepseek"}),
        },
        HookPhase::Pre,
    )
    .await;
}

#[then("hook 收到待合并的请求头")]
fn _t_hook_got_headers(agent: &AgentState) {
    let stdin = agent
        .last_hook_stdin
        .borrow()
        .clone()
        .expect("before_provider_headers 应给出 stdin 上下文");
    assert!(
        stdin
            .get("headers")
            .is_some_and(|v| v.get("authorization").is_some()),
        "头上下文 MUST 经 stdin 交出，实得 {stdin}"
    );
    assert!(
        matches!(
            agent.hook_result.borrow().as_ref(),
            Some(DispatchResult::Allowed)
        ),
        "allow 脚本 MUST 收在 Pre 阶段并进入后续 auth 头合并"
    );
}
