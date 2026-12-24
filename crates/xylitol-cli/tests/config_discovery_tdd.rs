//! 6 级配置发现、显式缺失报错、零 Key 启动与 `print` 缺 Key 退出的集成测试。

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;
use xylitol_cli::client::{HostConfigInputs, build_host_config_injected, discover_config_path};
use xylitol_host::{
    HostDispatcher, HostFrame, HostRequest, HostRequestEnvelope, HostRuntime, ListModelsResponse,
};
use xylitol_providers::configured_profile_tools;

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[test]
fn config_discovery_follows_six_tier_precedence() {
    let dir = TempDir::new().unwrap();
    let cwd = dir.path().join("cwd");
    let home = dir.path().join("home");
    let xdg = dir.path().join("xdg");
    let data = dir.path().join("data");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&home).unwrap();

    let explicit = dir.path().join("explicit.yaml");
    let env_file = dir.path().join("env.yaml");
    let cwd_yaml = cwd.join(".xylitol").join("config.yaml");
    let cwd_yml = cwd.join(".xylitol").join("config.yml");
    let xdg_yaml = xdg.join("xylitol").join("config.yaml");
    let xdg_yml = xdg.join("xylitol").join("config.yml");
    let data_yaml = data.join("config.yaml");
    let data_yml = data.join("config.yml");
    for path in [
        &explicit, &env_file, &cwd_yaml, &cwd_yml, &xdg_yaml, &xdg_yml, &data_yaml, &data_yml,
    ] {
        write_file(path, "schema_version: 1\n");
    }

    let discover = |explicit_arg: Option<&str>, env_arg: Option<&str>, xdg_arg: Option<&Path>| {
        discover_config_path(
            explicit_arg.map(Path::new),
            env_arg,
            &cwd,
            xdg_arg,
            Some(&home),
            &data,
        )
        .unwrap()
    };

    assert_eq!(
        discover(
            Some(explicit.to_str().unwrap()),
            Some(env_file.to_str().unwrap()),
            Some(&xdg)
        ),
        Some(explicit.clone()),
        "tier 1 --config wins"
    );
    assert_eq!(
        discover(None, Some(env_file.to_str().unwrap()), Some(&xdg)),
        Some(env_file.clone()),
        "tier 2 $XYLITOL_CONFIG wins"
    );
    assert_eq!(discover(None, None, Some(&xdg)), Some(cwd_yaml.clone()));
    fs::remove_file(&cwd_yaml).unwrap();
    assert_eq!(discover(None, None, Some(&xdg)), Some(cwd_yml.clone()));
    fs::remove_file(&cwd_yml).unwrap();
    assert_eq!(discover(None, None, Some(&xdg)), Some(xdg_yaml.clone()));
    fs::remove_file(&xdg_yaml).unwrap();
    assert_eq!(discover(None, None, Some(&xdg)), Some(xdg_yml.clone()));
    fs::remove_file(&xdg_yml).unwrap();
    assert_eq!(discover(None, None, Some(&xdg)), Some(data_yaml.clone()));
    fs::remove_file(&data_yaml).unwrap();
    assert_eq!(discover(None, None, Some(&xdg)), Some(data_yml.clone()));
    fs::remove_file(&data_yml).unwrap();
    assert_eq!(discover(None, None, Some(&xdg)), None);

    let home_xdg = home.join(".config").join("xylitol").join("config.yaml");
    write_file(&home_xdg, "schema_version: 1\n");
    assert_eq!(
        discover(None, None, None),
        Some(home_xdg),
        "XDG 缺省回落到 ~/.config/xylitol/config.yaml"
    );
}

#[test]
fn missing_explicit_and_env_config_paths_are_errors() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("missing.yaml");
    let err =
        discover_config_path(Some(&missing), None, dir.path(), None, None, dir.path()).unwrap_err();
    assert!(err.contains("--config"), "{err}");
    assert!(err.contains(&missing.display().to_string()), "{err}");

    let err = discover_config_path(
        None,
        Some(missing.to_str().unwrap()),
        dir.path(),
        None,
        None,
        dir.path(),
    )
    .unwrap_err();
    assert!(err.contains("XYLITOL_CONFIG"), "{err}");
    assert!(err.contains(&missing.display().to_string()), "{err}");
}

fn empty_inputs<'a>(
    data: &'a Path,
    project: &'a Path,
    cwd: &'a Path,
    home: &'a Path,
) -> HostConfigInputs<'a> {
    HostConfigInputs {
        data_dir: data,
        project_root: project,
        explicit_config: None,
        env_config: None,
        model_override: None,
        cwd,
        xdg_config_home: None,
        home: Some(home),
    }
}

#[tokio::test]
async fn zero_config_boot_without_keys_and_list_models_reports_unavailable() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    let cwd = dir.path().join("cwd");
    let data = dir.path().join("data");
    for path in [&home, &project, &cwd, &data] {
        fs::create_dir_all(path).unwrap();
    }
    let cfg = build_host_config_injected(empty_inputs(&data, &project, &cwd, &home), |_| None)
        .expect("zero-config host config");
    assert_eq!(cfg.default_config.model_id, "claude-sonnet-4-6");
    let hint = cfg
        .default_model_unavailable_hint()
        .expect("missing key hint");
    assert!(hint.contains("export ANTHROPIC_API_KEY="), "{hint}");
    assert!(hint.contains("~/.xylitol/config.yaml"), "{hint}");

    let runtime = HostRuntime::boot(cfg).await.expect("boot without keys");
    let frame = HostDispatcher::new(std::sync::Arc::new(runtime))
        .handle_rpc(HostRequestEnvelope {
            request_id: "list_models_zero_config".into(),
            request: HostRequest::ListModels { thread_id: None },
        })
        .await;
    let HostFrame::Response {
        ok: true,
        result: Some(value),
        ..
    } = frame
    else {
        panic!("list_models must succeed without keys: {frame:?}");
    };
    let models: ListModelsResponse = serde_json::from_value(value).unwrap();
    assert_eq!(models.default_model_id, "claude-sonnet-4-6");
    let anthropic_model = models
        .models
        .iter()
        .find(|model| model.model_id == "claude-sonnet-4-6")
        .expect("default model listed");
    assert!(!anthropic_model.available);
    assert!(
        anthropic_model
            .unavailable_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("export ANTHROPIC_API_KEY="))
    );
    let openai_model = models
        .models
        .iter()
        .find(|model| model.model_id == "gpt-5.4")
        .expect("openai default model listed");
    assert!(!openai_model.available);
    assert!(
        openai_model
            .unavailable_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("export OPENAI_API_KEY="))
    );
}

#[test]
fn print_exits_1_with_missing_key_hint_before_turn() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let config = dir.path().join("config.yaml");
    write_file(
        &config,
        r#"
schema_version: 1
default_provider: mock
default_model: model-x
providers:
  mock:
    dialect: openai_responses
    base_url: "http://127.0.0.1:1"
    api_key_env: "XYLITOL_TEST_MISSING_KEY"
models:
  model-x:
    provider: mock
    profile: neutral
"#,
    );

    let output = Command::new(env!("CARGO_BIN_EXE_xylitol"))
        .args([
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            config.to_str().unwrap(),
            "print",
            "--project",
            project.to_str().unwrap(),
            "hello",
        ])
        .env_remove("XYLITOL_CONFIG")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .env_remove("XYLITOL_TEST_MISSING_KEY")
        .current_dir(&project)
        .output()
        .expect("run xylitol print");
    assert_eq!(
        output.status.code(),
        Some(1),
        "missing key must exit 1; stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("export XYLITOL_TEST_MISSING_KEY="),
        "stderr must carry copyable export hint: {stderr}"
    );
    assert!(stderr.contains("~/.xylitol/config.yaml"), "{stderr}");
}

#[test]
fn zero_config_default_helper_stays_readable() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    let project = dir.path().join("project");
    let cwd = dir.path().join("cwd");
    let home = dir.path().join("home");
    let inputs = empty_inputs(&data, &project, &cwd, &home);
    let cfg = build_host_config_injected(inputs, |_| None).unwrap();
    assert_eq!(cfg.providers_config.default_provider, "anthropic");
    assert!(cfg.providers_config.profiles.contains_key("universal"));
    assert!(
        cfg.providers_config
            .profiles
            .contains_key("frontier-minimal")
    );
}

#[tokio::test]
async fn boot_mounts_project_package_tools_without_manual_reload() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().join("home");
    let cwd = dir.path().join("cwd");
    let data = dir.path().join("data");
    let project = dir.path().join("project");
    for path in [&home, &cwd, &data, &project] {
        fs::create_dir_all(path).unwrap();
    }

    let package_dir = project.join(".xylitol").join("packages").join("demo");
    let tool_dir = package_dir
        .join("tools")
        .join("demo.pkg.tool")
        .join("1.0.0");
    fs::create_dir_all(&tool_dir).unwrap();
    fs::write(
        tool_dir.join("manifest.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "schema_version": 1,
            "plugin_id": "demo.pkg.tool",
            "wire_name": "demo_tool",
            "version": "1.0.0",
            "variant": "default",
            "description": "package provided demo tool",
            "json_schema": { "type": "object", "properties": {} },
            "side_effect": "read_only",
            "idempotent_hint": true,
            "control_plane": "human_only",
            "limits": { "timeout_ms": 5000, "heap_mb": 16 }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(tool_dir.join("entry.js"), "return 'demo-ok';\n").unwrap();
    write_file(
        &package_dir.join("package.yaml"),
        r#"
schema_version: 1
name: demo
version: 0.1.0
description: demo package with tools
profiles:
  demo-profile:
    tools:
      wire_map:
        demo_alias: demo.pkg.tool@1.0.0
models:
  demo-model:
    provider: anthropic
    profile: demo-profile
"#,
    );

    let cfg = build_host_config_injected(empty_inputs(&data, &project, &cwd, &home), |_| None)
        .expect("host config with package");
    let runtime = HostRuntime::boot(cfg)
        .await
        .expect("boot mounts package tools without manual reload");
    assert!(
        runtime
            .js_tools()
            .packages()
            .iter()
            .any(|package| package.manifest.plugin_id == "demo.pkg.tool"),
        "packages/*/tools must load during HostRuntime::boot"
    );
    assert!(
        runtime
            .plugin_mount()
            .has_tool_entry("demo.pkg.tool", "1.0.0", "demo_tool"),
        "package tool must be registered in plugin mount during boot"
    );

    let resolved = runtime
        .providers_config()
        .resolve_model("demo-model", runtime.catalog().as_ref())
        .expect("resolve package model");
    let profile_tools = configured_profile_tools(&resolved.snapshot).unwrap();
    let thread = runtime
        .engine()
        .create_thread(xylitol_core::CreateThreadRequest {
            thread_id: Some(xylitol_sdk::ThreadId::from("th_pkg_tools_boot")),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .expect("create thread");
    runtime.set_thread_config(&thread.thread_id, resolved.snapshot.clone());
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &resolved.snapshot, runtime.engine())
        .await
        .expect("sync turn boundary");
    let tool = runtime
        .engine()
        .resolve_tool_for(&thread.thread_id, "demo_alias")
        .expect("wire_map alias must resolve package tool");
    assert_eq!(tool.descriptor().plugin_id, "demo.pkg.tool");
    assert_eq!(tool.descriptor().wire_name, "demo_alias");
    assert_eq!(profile_tools.wire_map["demo_alias"], "demo.pkg.tool@1.0.0");
    runtime.shutdown().await.unwrap();
}
