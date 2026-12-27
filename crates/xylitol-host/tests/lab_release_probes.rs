//! 真实 API 发布前探针：手动运行，不进 `just qa`（缺 Key 时显式跳过）。
//!
//! 可用 `XYLITOL_LAB_OPENAI_BASE_URL` / `XYLITOL_LAB_OPENAI_MODEL` 与
//! `XYLITOL_LAB_ANTHROPIC_BASE_URL` / `XYLITOL_LAB_ANTHROPIC_MODEL` 指向本地兼容网关。

use serde::de::DeserializeOwned;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use xylitol_host::*;
use xylitol_providers::{
    DEFAULT_ANTHROPIC_MODEL, DEFAULT_OPENAI_MODEL, ModelCatalog, ModelEntryConfig,
    ProvidersConfigFile,
};
use xylitol_sdk::*;

const PROBE_TIMEOUT: Duration = Duration::from_secs(240);

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn openai_probe_model() -> String {
    env_nonempty("XYLITOL_LAB_OPENAI_MODEL").unwrap_or_else(|| DEFAULT_OPENAI_MODEL.to_owned())
}

fn anthropic_probe_model() -> String {
    env_nonempty("XYLITOL_LAB_ANTHROPIC_MODEL")
        .unwrap_or_else(|| DEFAULT_ANTHROPIC_MODEL.to_owned())
}

fn probe_providers() -> ProvidersConfigFile {
    let env = |key: &str| std::env::var(key).ok();
    let openai_model = openai_probe_model();
    let anthropic_model = anthropic_probe_model();
    let mut providers = ProvidersConfigFile::zero_config_default(env, Some(&openai_model));
    providers.default_provider = "openai".to_owned();
    providers.default_model = Some(openai_model.clone());
    for (provider, model_id) in [
        ("openai", openai_model.as_str()),
        ("anthropic", anthropic_model.as_str()),
    ] {
        providers.models.insert(
            model_id.to_owned(),
            ModelEntryConfig {
                provider: Some(provider.to_owned()),
                profile: Some("neutral".to_owned()),
                ..ModelEntryConfig::default()
            },
        );
    }
    if let Some(base_url) = env_nonempty("XYLITOL_LAB_OPENAI_BASE_URL")
        && let Some(endpoint) = providers.providers.get_mut("openai")
    {
        endpoint.base_url = Some(base_url);
    }
    if let Some(base_url) = env_nonempty("XYLITOL_LAB_ANTHROPIC_BASE_URL")
        && let Some(endpoint) = providers.providers.get_mut("anthropic")
    {
        endpoint.base_url = Some(base_url);
    }
    providers
}

fn has_key(key: &str) -> bool {
    std::env::var(key).is_ok_and(|value| !value.trim().is_empty())
}

fn skip_if_missing(keys: &[&str]) -> bool {
    let missing: Vec<&str> = keys.iter().copied().filter(|key| !has_key(key)).collect();
    if missing.is_empty() {
        false
    } else {
        eprintln!("SKIP: 未设置 {}，跳过真实 API 探针", missing.join(", "));
        true
    }
}

async fn boot_probe(data_dir: &Path, project: &Path, default_model: &str) -> Arc<HostRuntime> {
    let env = |key: &str| std::env::var(key).ok();
    let mut cfg = HostConfig::new(data_dir);
    cfg.configure_providers(
        probe_providers(),
        Some(default_model),
        Arc::new(ModelCatalog::builtin()),
        env,
    )
    .expect("configure real providers");
    cfg.extensions.js_tools = Some(Arc::new(JsToolRegistry::with_roots(
        None,
        Some(project.to_path_buf()),
    )));
    Arc::new(HostRuntime::boot(cfg).await.expect("boot host"))
}

async fn rpc(runtime: &Arc<HostRuntime>, request: HostRequest) -> HostFrame {
    HostDispatcher::new(Arc::clone(runtime))
        .handle_rpc_as(
            HostRequestEnvelope {
                request_id: "lab_probe_req".into(),
                request,
            },
            &Principal::local_admin(),
        )
        .await
}

fn decode_ok<T: DeserializeOwned>(frame: HostFrame, context: &str) -> T {
    match frame {
        HostFrame::Response {
            ok: true,
            result: Some(value),
            ..
        } => serde_json::from_value(value)
            .unwrap_or_else(|err| panic!("{context}: decode failed: {err}")),
        other => panic!("{context}: expected ok response, got {other:?}"),
    }
}

async fn create_thread(runtime: &Arc<HostRuntime>, project: &Path, model_id: &str) -> ThreadId {
    let response: AttachThreadResponse = decode_ok(
        rpc(
            runtime,
            HostRequest::CreateThread {
                project_root: project.to_path_buf(),
                worktree_path: None,
                session_id: None,
                parent_thread_id: None,
                fork_at_seq: None,
                title: Some("lab probe".into()),
                initial_goal: Some("verify real API release probe".into()),
                model_id: Some(model_id.into()),
                profile_name: None,
            },
        )
        .await,
        "create thread",
    );
    response.thread.thread_id
}

async fn submit_and_wait(
    runtime: &Arc<HostRuntime>,
    thread_id: &ThreadId,
    content: &str,
    timeout: Duration,
) {
    let submitted: serde_json::Value = decode_ok(
        rpc(
            runtime,
            HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: content.into(),
                attachments: vec![],
                source: "lab_probe".into(),
                idempotency_key: None,
            },
        )
        .await,
        "submit input",
    );
    assert!(
        submitted["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.contains("TurnStarted")),
        "expected TurnStarted, got {submitted}"
    );
    tokio::time::timeout(timeout, runtime.engine().wait_turn_idle(thread_id))
        .await
        .expect("turn did not settle before probe timeout");
}

async fn read_facts(runtime: &HostRuntime, thread_id: &ThreadId) -> Vec<Fact> {
    runtime
        .engine()
        .store()
        .read_thread_facts(thread_id, 0, 4096)
        .await
        .expect("read facts")
        .into_iter()
        .map(|stored| serde_json::from_value(stored.payload_json).expect("decode fact"))
        .collect()
}

fn assert_js_tool_roundtrip(facts: &[Fact], context: &str) {
    let mut planned = 0usize;
    let mut completed = 0usize;
    let mut usage_tokens = 0u64;
    let mut turn_completed = false;
    for fact in facts {
        match fact {
            Fact::LlmCallCommitted { usage, .. } => {
                usage_tokens += usage.input_tokens + usage.output_tokens;
            }
            Fact::ToolCallPlanned { .. } => planned += 1,
            Fact::ToolCallCompleted {
                wire_name,
                is_error,
                ..
            } => {
                assert!(
                    !is_error,
                    "{context}: JS tool `{wire_name}` returned an error"
                );
                completed += 1;
            }
            Fact::TurnCompleted { .. } => turn_completed = true,
            _ => {}
        }
    }
    assert!(
        planned > 0 && completed > 0,
        "{context}: expected JS tool roundtrip, planned={planned}, completed={completed}"
    );
    assert!(
        usage_tokens > 0,
        "{context}: expected non-zero token usage in committed LLM calls"
    );
    assert!(turn_completed, "{context}: expected TurnCompleted fact");
}

#[tokio::test]
#[ignore = "manual real-API probe; requires OPENAI_API_KEY / ANTHROPIC_API_KEY"]
async fn lab_openai_responses_stream_and_tool_roundtrip() {
    if skip_if_missing(&["OPENAI_API_KEY"]) {
        return;
    }
    let model = openai_probe_model();
    let dir = TempDir::new().expect("tempdir");
    let project = dir.path().join("project");
    fs::create_dir_all(&project).expect("create project");
    fs::write(project.join("seed.txt"), "seed-openai-42\n").expect("write seed");

    let runtime = boot_probe(&dir.path().join("data"), &project, &model).await;
    let thread_id = create_thread(&runtime, &project, &model).await;
    submit_and_wait(
        &runtime,
        &thread_id,
        "Call the read tool (not run_code) on seed.txt, then call the bash tool to run `printf probe-bash-ok`, then reply with both outputs.",
        PROBE_TIMEOUT,
    )
    .await;
    let facts = read_facts(&runtime, &thread_id).await;
    assert_js_tool_roundtrip(&facts, "openai responses");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
#[ignore = "manual real-API probe; requires OPENAI_API_KEY / ANTHROPIC_API_KEY"]
async fn lab_anthropic_messages_stream_and_tool_roundtrip() {
    if skip_if_missing(&["ANTHROPIC_API_KEY"]) {
        return;
    }
    let model = anthropic_probe_model();
    let dir = TempDir::new().expect("tempdir");
    let project = dir.path().join("project");
    fs::create_dir_all(&project).expect("create project");
    fs::write(project.join("seed.txt"), "seed-anthropic-42\n").expect("write seed");

    let runtime = boot_probe(&dir.path().join("data"), &project, &model).await;
    let thread_id = create_thread(&runtime, &project, &model).await;
    submit_and_wait(
        &runtime,
        &thread_id,
        "Call the read tool (not run_code) on seed.txt, then call the bash tool to run `printf probe-bash-ok`, then reply with both outputs.",
        PROBE_TIMEOUT,
    )
    .await;
    let facts = read_facts(&runtime, &thread_id).await;
    assert_js_tool_roundtrip(&facts, "anthropic messages");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
#[ignore = "manual real-API probe; requires OPENAI_API_KEY / ANTHROPIC_API_KEY"]
async fn lab_cross_provider_switch_cancel_and_restart_recovery() {
    if skip_if_missing(&["OPENAI_API_KEY", "ANTHROPIC_API_KEY"]) {
        return;
    }
    let openai_model = openai_probe_model();
    let anthropic_model = anthropic_probe_model();
    let dir = TempDir::new().expect("tempdir");
    let project = dir.path().join("project");
    fs::create_dir_all(&project).expect("create project");
    fs::write(project.join("seed.txt"), "seed-cross-42\n").expect("write seed");
    let data_dir = dir.path().join("data");

    let runtime = boot_probe(&data_dir, &project, &openai_model).await;
    let thread_id = create_thread(&runtime, &project, &openai_model).await;
    submit_and_wait(
        &runtime,
        &thread_id,
        "Reply with exactly: baseline-ok",
        PROBE_TIMEOUT,
    )
    .await;

    let in_place: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: anthropic_model.clone(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Auto),
                dry_run: false,
            },
        )
        .await,
        "auto switch to anthropic",
    );
    assert_eq!(in_place.resolved_mode, "in_place");
    assert_eq!(in_place.target_model_id, anthropic_model);

    submit_and_wait(
        &runtime,
        &thread_id,
        "Reply with exactly: claude-ok",
        PROBE_TIMEOUT,
    )
    .await;

    let epoch_before_handoff = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .expect("get epoch before handoff")
        .expect("active epoch before handoff");

    let handoff: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: openai_model.clone(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Handoff),
                dry_run: false,
            },
        )
        .await,
        "explicit handoff to openai",
    );
    assert_eq!(handoff.resolved_mode, "handoff");
    assert!(!handoff.tool_manifest_changed);
    let epoch_after_handoff = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .expect("get epoch")
        .expect("active epoch");
    assert_ne!(epoch_after_handoff.epoch_id, epoch_before_handoff.epoch_id);
    assert_eq!(epoch_after_handoff.model_id, openai_model);

    let fork: SwitchModelResponse = decode_ok(
        rpc(
            &runtime,
            HostRequest::SwitchModel {
                thread_id: thread_id.clone(),
                model_id: anthropic_model.clone(),
                profile_name: None,
                reasoning_effort: None,
                mode: Some(SwitchMode::Fork),
                dry_run: false,
            },
        )
        .await,
        "fork switch to anthropic",
    );
    assert_eq!(fork.resolved_mode, "fork");
    let forked_id = fork.forked_thread_id.expect("forked thread id");
    assert_ne!(forked_id, thread_id);
    let parent_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .expect("get parent epoch")
        .expect("parent active epoch");
    assert_eq!(parent_epoch.model_id, openai_model);

    let submitted: serde_json::Value = decode_ok(
        rpc(
            &runtime,
            HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content:
                    "Write a long 3000-word essay about distributed systems. Do not use tools."
                        .into(),
                attachments: vec![],
                source: "lab_probe".into(),
                idempotency_key: None,
            },
        )
        .await,
        "submit cancellable turn",
    );
    assert!(
        submitted["outcome"]
            .as_str()
            .is_some_and(|outcome| outcome.contains("TurnStarted")),
        "expected TurnStarted before cancel, got {submitted}"
    );
    let cancelled: serde_json::Value = decode_ok(
        rpc(
            &runtime,
            HostRequest::CancelTurn {
                thread_id: thread_id.clone(),
            },
        )
        .await,
        "cancel turn",
    );
    assert_eq!(cancelled["cancelled"], serde_json::json!(true));
    tokio::time::timeout(PROBE_TIMEOUT, runtime.engine().wait_turn_idle(&thread_id))
        .await
        .expect("cancelled turn did not settle");
    let cancel_facts = read_facts(&runtime, &thread_id).await;
    assert!(
        cancel_facts.iter().any(|fact| matches!(
            fact,
            Fact::TurnCancelled { .. } | Fact::TurnCompleted { .. }
        )),
        "expected cancelled turn to settle with TurnCancelled or TurnCompleted"
    );

    let model_before_restart = runtime
        .engine()
        .effective_config(&thread_id)
        .model_id
        .clone();
    runtime.shutdown().await.expect("shutdown first runtime");
    drop(runtime);

    let restarted = boot_probe(&data_dir, &project, &openai_model).await;
    let reattached: AttachThreadResponse = decode_ok(
        rpc(
            &restarted,
            HostRequest::OpenOrAttachThread {
                project_root: project.clone(),
                worktree_path: None,
                session_id: None,
                thread_id: Some(thread_id.clone()),
                title: None,
                initial_goal: None,
            },
        )
        .await,
        "reattach after restart",
    );
    assert_eq!(reattached.thread.thread_id, thread_id);
    assert_eq!(
        restarted.engine().effective_config(&thread_id).model_id,
        model_before_restart
    );
    restarted
        .shutdown()
        .await
        .expect("shutdown restarted runtime");
}
