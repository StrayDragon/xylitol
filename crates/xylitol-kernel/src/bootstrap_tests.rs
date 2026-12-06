use super::*;
use crate::composition::{BuildAgentOptions, build_agent};
use crate::driver::{XyInProcessDriver, assemble_driver};
use std::sync::Arc;
use xylitol_plugin_sdk::XySessionStore;

fn make_driver() -> XyInProcessDriver {
    let agent = build_agent(BuildAgentOptions::default()).expect("build");
    let store: Arc<dyn XySessionStore> =
        Arc::new(xylitol_official_plugin_session::LogSessionStore::new(
            tempfile::tempdir().unwrap().path().join("sessions"),
        ));
    assemble_driver(agent, store)
}

fn env_map<'a>(entries: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |k: &str| {
        entries
            .iter()
            .find(|(name, _)| *name == k)
            .map(|(_, v)| (*v).to_string())
    }
}

fn assembly_input(trust_override: Option<bool>) -> BootstrapInput {
    BootstrapInput {
        config_path: None,
        session: None,
        model: None,
        trust_override,
        interactive: false,
        caller: "test",
        ephemeral_sessions: false,
        static_tools: Vec::new(),
        agent_profile: None,
    }
}

#[tokio::test]
#[serial_test::serial(env_global)]
async fn reload_prompt_context_trusted_injects_agents() {
    let project = tempfile::tempdir().unwrap();
    let agent_dir = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("AGENTS.md"), "TRUSTED_AGENTS_BODY").unwrap();

    let mut driver = make_driver();
    let report =
        reload_prompt_context(&mut driver, project.path(), agent_dir.path(), true, None).await;
    assert!(report.context_file_count >= 1);
    let sp = driver.system_prompt_for_test().unwrap_or_default();
    assert!(
        sp.contains("TRUSTED_AGENTS_BODY"),
        "trusted reload must inject project AGENTS.md"
    );
}

#[tokio::test]
#[serial_test::serial(env_global)]
async fn reload_prompt_context_untrusted_skips_project_agents() {
    let project = tempfile::tempdir().unwrap();
    let agent_dir = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("AGENTS.md"), "SECRET_PROJECT_AGENTS").unwrap();

    let mut driver = make_driver();
    let _ = reload_prompt_context(&mut driver, project.path(), agent_dir.path(), false, None).await;
    let sp = driver.system_prompt_for_test().unwrap_or_default();
    assert!(
        !sp.contains("SECRET_PROJECT_AGENTS"),
        "untrusted reload must not inject project AGENTS.md"
    );
}

fn write_skill(dir: &std::path::Path, name: &str) {
    let skill_dir = dir.join(".xylitol").join("skills").join(name);
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: test\n---\n\nbody\n"),
    )
    .unwrap();
}

#[tokio::test]
#[serial_test::serial(env_global)]
async fn reload_skills_trusted_injects_into_system_prompt() {
    let project = tempfile::tempdir().unwrap();
    let agent_dir = tempfile::tempdir().unwrap();
    write_skill(project.path(), "reload-demo");

    let mut driver = make_driver();
    let before_len = driver.system_prompt_for_test().unwrap_or_default().len();
    let report = reload_skills(&mut driver, project.path(), agent_dir.path(), true).await;
    assert!(report.names.iter().any(|n| n == "reload-demo"));
    let sp = driver.system_prompt_for_test().unwrap_or_default();
    assert!(sp.contains("reload-demo") || sp.contains("<available_skills>"));
    assert!(sp.len() >= before_len);
    assert!(
        driver
            .loaded_skill_names()
            .iter()
            .any(|n| n == "reload-demo")
    );
}

#[tokio::test]
#[serial_test::serial(env_global)]
async fn reload_skills_untrusted_skips_project_skill() {
    let project = tempfile::tempdir().unwrap();
    let agent_dir = tempfile::tempdir().unwrap();
    write_skill(project.path(), "secret-reload");

    let mut driver = make_driver();
    let _ = reload_skills(&mut driver, project.path(), agent_dir.path(), false).await;
    let sp = driver.system_prompt_for_test().unwrap_or_default();
    assert!(!sp.contains("secret-reload"));
    assert!(
        !driver
            .loaded_skill_names()
            .iter()
            .any(|n| n == "secret-reload")
    );
}

#[test]
#[serial_test::serial(env_global)]
fn config_template_error_is_hard_fail() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let proj_xy = project.join(".xylitol");
    std::fs::create_dir_all(&proj_xy).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    std::fs::write(
        proj_xy.join("config.yaml"),
        "# doc {{ secret.KEY }}\nmodels:\n  default_model: q\n  entries:\n    q:\n      provider: openai\n      model: m\n",
    )
    .unwrap();

    let err = match resolve_assembly_with(&assembly_input(Some(true)), env_map(&entries), None) {
        Ok(_) => panic!("template in comment must fail closed"),
        Err(e) => e,
    };
    assert!(
        matches!(err, BootstrapError::ConfigLoadFailed(_)),
        "got {err}"
    );
}

#[test]
#[serial_test::serial(env_global)]
fn yaml_zero_models_hard_fail_no_env_gpt4o() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let proj_xy = project.join(".xylitol");
    std::fs::create_dir_all(&proj_xy).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    std::fs::write(
        proj_xy.join("config.yaml"),
        "models:\n  default_model: x\n  entries: {}\n",
    )
    .unwrap();

    let err = match resolve_assembly_with(&assembly_input(Some(true)), env_map(&entries), None) {
        Ok(_) => panic!("zero models from yaml must hard fail"),
        Err(e) => e,
    };
    assert!(
        matches!(err, BootstrapError::ConfigLoadedZeroModels),
        "got {err}"
    );
}

#[test]
#[serial_test::serial(env_global)]
fn env_only_does_not_invent_models() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    std::fs::create_dir_all(&project).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    let err = match resolve_assembly_with(&assembly_input(Some(true)), env_map(&entries), None) {
        Ok(_) => panic!("env-only must not invent registry models"),
        Err(e) => e,
    };
    assert!(
        matches!(
            err,
            BootstrapError::NoModelsAvailable | BootstrapError::ConfigLoadedZeroModels
        ),
        "got {err}"
    );
}

#[test]
#[serial_test::serial(env_global)]
fn yaml_entry_registers_without_kind_env_key() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let proj_xy = project.join(".xylitol");
    std::fs::create_dir_all(&proj_xy).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    std::fs::write(
        proj_xy.join("config.yaml"),
        r#"models:
  default_model: local-qwen
  entries:
    local-qwen:
      provider: openai
      model: qwen-local
      base_url: http://127.0.0.1:8000/v1
      api: openai-responses
      thinking: false
"#,
    )
    .unwrap();

    let assembly = resolve_assembly_with(&assembly_input(Some(true)), env_map(&entries), None)
        .expect("yaml entry must register without OPENAI_API_KEY");

    let meta = assembly
        .model_registry
        .find("local-qwen")
        .expect("alias registered");
    assert!(meta.config.api_key.is_empty(), "key must stay empty");
    assert!(
        assembly.warnings.iter().any(|w| {
            matches!(
                w,
                crate::bootstrap::BootstrapWarning::NoApiKey { provider }
                    if provider == "openai"
            )
        }),
        "missing key should warn, not skip: {:?}",
        assembly.warnings
    );
}

#[test]
#[serial_test::serial(env_global)]
fn yaml_model_api_is_honored_in_registry_config() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let proj_xy = project.join(".xylitol");
    std::fs::create_dir_all(&proj_xy).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    std::fs::write(
        proj_xy.join("config.yaml"),
        r#"models:
  default_model: completions-model
  entries:
    completions-model:
      provider: openai
      model: m-completions
      api: openai-completions
    responses-model:
      provider: openai
      model: m-responses
      api: openai-responses
    default-api-model:
      provider: openai
      model: m-default
"#,
    )
    .unwrap();

    let assembly = resolve_assembly_with(&assembly_input(Some(true)), env_map(&entries), None)
        .expect("assembly");

    let list = assembly.model_registry.list();
    let by_id = |id: &str| {
        list.iter()
            .find(|m| m.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };

    assert_eq!(
        by_id("completions-model").config.api.as_deref(),
        Some("openai-completions")
    );
    assert_eq!(by_id("completions-model").api, "openai-completions");
    assert_eq!(
        crate::provider::adapter::factory::resolve_adapter_kind(&by_id("completions-model").config),
        crate::provider::adapter::AdapterKind::OpenAiCompletions
    );

    assert_eq!(
        by_id("responses-model").config.api.as_deref(),
        Some("openai-responses")
    );
    assert_eq!(
        crate::provider::adapter::factory::resolve_adapter_kind(&by_id("responses-model").config),
        crate::provider::adapter::AdapterKind::OpenAiResponses
    );

    assert_eq!(by_id("default-api-model").config.api, None);
    assert_eq!(
        crate::provider::adapter::factory::resolve_adapter_kind(&by_id("default-api-model").config),
        crate::provider::adapter::AdapterKind::OpenAiResponses
    );
}

#[test]
#[serial_test::serial(env_global)]
fn build_agent_with_skills_injects_available_skills_section() {
    use xylitol_plugin_sdk::resource::SkillInfo;
    use xylitol_plugin_sdk::source_info::{SourceInfo, SourceOrigin, SourceScope};

    let opts = BuildAgentOptions {
        skills: vec![SkillInfo {
            name: "boot-skill".into(),
            description: Some("from build options".into()),
            source_info: SourceInfo {
                path: std::path::PathBuf::from("/tmp/boot/SKILL.md"),
                source: "user".into(),
                scope: SourceScope::User,
                origin: SourceOrigin::TopLevel,
                base_dir: None,
            },
            disable_model_invocation: false,
        }],
        ..Default::default()
    };
    let agent = build_agent(opts).expect("build");
    let sp = agent.system_prompt().unwrap_or("");
    assert!(sp.contains("<available_skills>"));
    assert!(sp.contains("boot-skill"));
    assert!(sp.contains("Use the read tool"));
    assert_eq!(agent.loaded_skill_names(), vec!["boot-skill".to_string()]);
}

#[tokio::test]
#[serial_test::serial(env_global)]
async fn untrusted_reload_still_loads_user_global_skills() {
    let project = tempfile::tempdir().unwrap();
    let agent_dir = tempfile::tempdir().unwrap();
    write_skill(project.path(), "project-only");
    let user_skill = agent_dir.path().join("skills").join("user-global");
    std::fs::create_dir_all(&user_skill).unwrap();
    std::fs::write(
        user_skill.join("SKILL.md"),
        "---\nname: user-global\ndescription: always\n---\n",
    )
    .unwrap();

    let mut driver = make_driver();
    let report = reload_skills(&mut driver, project.path(), agent_dir.path(), false).await;
    assert!(
        report.names.iter().any(|n| n == "user-global"),
        "untrusted must still load user skills; got {:?}",
        report.names
    );
    assert!(!report.names.iter().any(|n| n == "project-only"));
    let sp = driver.system_prompt_for_test().unwrap_or_default();
    assert!(sp.contains("user-global"));
    assert!(!sp.contains("project-only"));
}

#[test]
#[serial_test::serial(env_global)]
fn trust_override_loads_or_skips_project_xylitol_skills() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    std::fs::create_dir_all(&project).unwrap();
    write_skill(&project, "c1620-proj-skill");
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();
    std::fs::write(
        project.join(".xylitol").join("config.yaml"),
        r#"models:
  default_model: local-qwen
  entries:
    local-qwen:
      provider: openai
      model: qwen-local
      base_url: http://127.0.0.1:8000/v1
      api: openai-responses
      thinking: false
"#,
    )
    .unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];
    let get_env = env_map(&entries);

    let trusted = resolve_assembly_with(
        &assembly_input(Some(true)),
        &get_env,
        Some(project.as_path()),
    )
    .expect("trusted assembly");
    assert!(
        trusted.skills.iter().any(|s| s.name == "c1620-proj-skill"),
        " --trust must discover .xylitol/skills; got {:?}",
        trusted.skills.iter().map(|s| &s.name).collect::<Vec<_>>()
    );

    let denied = resolve_assembly_with(
        &assembly_input(Some(false)),
        &get_env,
        Some(project.as_path()),
    )
    .expect("untrusted assembly");
    assert!(
        denied
            .warnings
            .iter()
            .any(|w| matches!(w, BootstrapWarning::ProjectNotTrusted { .. })),
        " --no-trust must warn ProjectNotTrusted; got {:?}",
        denied.warnings
    );
    assert!(
        !denied.skills.iter().any(|s| s.name == "c1620-proj-skill"),
        "--no-trust must skip project .xylitol skills"
    );
}

#[test]
#[serial_test::serial(env_global)]
fn resolve_assembly_reads_session_max_steps_per_turn() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let proj_xy = project.join(".xylitol");
    std::fs::create_dir_all(&proj_xy).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    std::fs::write(
        proj_xy.join("config.yaml"),
        r#"models:
  default_model: m1
  entries:
    m1:
      provider: openai
      model: m
session:
  max_steps_per_turn: 7
"#,
    )
    .unwrap();

    let assembly = resolve_assembly_with(&assembly_input(Some(true)), env_map(&entries), None)
        .expect("assembly");
    assert_eq!(assembly.max_steps_per_turn, Some(7));
}

#[test]
#[serial_test::serial(env_global)]
fn resolve_assembly_reads_session_stage_name() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let proj_xy = project.join(".xylitol");
    std::fs::create_dir_all(&proj_xy).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    std::fs::write(
        proj_xy.join("config.yaml"),
        r#"models:
  default_model: m1
  entries:
    m1:
      provider: openai
      model: m
session:
  stage_name:
    target_cjk_chars: 12
    max_title_bytes: 96
    timeout_ms: 4000
"#,
    )
    .unwrap();

    let assembly = resolve_assembly_with(&assembly_input(Some(true)), env_map(&entries), None)
        .expect("assembly");
    assert_eq!(assembly.stage_name_config.target_cjk_chars, 12);
    assert_eq!(assembly.stage_name_config.max_title_bytes, 96);
    assert_eq!(assembly.stage_name_config.timeout_ms, 4000);
}

#[test]
#[serial_test::serial(env_global)]
fn bootstrap_block_on_runs_from_current_thread_runtime() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("current-thread runtime");
    let result =
        runtime.block_on(async { block_on_bootstrap_task("test current-thread", async { 7 }) });
    assert_eq!(result, Some(7));
}

#[test]
#[serial_test::serial(env_global)]
fn missing_session_still_applies_settings_thinking_default() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let project_xylitol = project.join(".xylitol");
    let global_config = home.path().join(".config").join("xylitol");
    let agent_dir = home.path().join(".xylitol");
    std::fs::create_dir_all(&project_xylitol).unwrap();
    std::fs::create_dir_all(&global_config).unwrap();
    std::fs::create_dir_all(&agent_dir).unwrap();

    std::fs::write(
        project_xylitol.join("config.yaml"),
        r#"models:
  default_model: m1
  entries:
    m1:
      provider: fake
      model: m1
      thinking: true
      thinking_level_map:
        off: null
        high: high
        max: max
"#,
    )
    .unwrap();
    std::fs::write(
        agent_dir.join("settings.json"),
        r#"{"defaultThinkingLevel":"high"}"#,
    )
    .unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global_config.to_str().expect("UTF-8 config path");
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];
    let get_env = env_map(&entries);

    let input = || BootstrapInput {
        config_path: None,
        session: Some("missing-session".into()),
        model: None,
        trust_override: Some(true),
        interactive: false,
        caller: "test",
        ephemeral_sessions: false,
        static_tools: Vec::new(),
        agent_profile: None,
    };
    let assembly =
        resolve_assembly_with(&input(), &get_env, Some(project.as_path())).expect("assembly");
    assert!(!assembly.session_file_exists);

    let boot = bootstrap_with(input(), &get_env, Some(project.as_path())).expect("bootstrap");
    assert_eq!(boot.agent.thinking_level(), "high");
}

#[test]
#[serial_test::serial(env_global)]
fn bootstrap_error_display_covers_all_variants() {
    let cases = [
        (
            BootstrapError::ConfigLoadFailed("bad yaml".into()),
            "config load failed: bad yaml",
        ),
        (BootstrapError::ConfigLoadedZeroModels, "loaded 0 models"),
        (BootstrapError::NoModelsAvailable, "no models available"),
        (
            BootstrapError::BuildFailed("build broke".into()),
            "agent build failed: build broke",
        ),
        (
            BootstrapError::KernelFailed("kernel broke".into()),
            "kernel boot failed: kernel broke",
        ),
        (
            BootstrapError::AgentProfileNotFound("missing".into()),
            "agent profile `missing` not found",
        ),
        (
            BootstrapError::SessionValidation("session log unreadable".into()),
            "session log unreadable",
        ),
    ];
    for (err, needle) in cases {
        let message = err.to_string();
        assert!(message.contains(needle), "{message}");
        err.static_message();
    }
    assert_eq!(
        BootstrapError::SessionValidation("x".into()).static_message(),
        "x"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[serial_test::serial(env_global)]
async fn restore_session_existing_session_returns_true_and_warns() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let agent_home = home.path().join(".xylitol");
    let sessions_dir = agent_home.join("sessions");
    let cwd = project.path().to_string_lossy().into_owned();
    let store = LogSessionStore::new(sessions_dir.clone());
    store
        .create("existing-session", Some(cwd.as_str()), None)
        .await
        .expect("seed session");

    let input = BootstrapInput {
        session: Some("existing-session".into()),
        ..assembly_input(None)
    };
    let mut warnings = Vec::new();

    let restored = restore_session(&input, &agent_home, &cwd, &mut warnings).expect("restore");

    assert!(restored);
    assert!(
        matches!(
            warnings.as_slice(),
            [BootstrapWarning::RestoringSession { session, path }]
                if session == "existing-session"
                    && *path == sessions_dir.display().to_string()
        ),
        "warnings: {warnings:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[serial_test::serial(env_global)]
async fn restore_session_stored_cwd_missing_fails_validation() {
    let home = tempfile::tempdir().unwrap();
    let agent_home = home.path().join(".xylitol");
    let store = LogSessionStore::new(agent_home.join("sessions"));
    store
        .create(
            "dangling-cwd-session",
            Some("/definitely-missing/xylitol-cwd"),
            None,
        )
        .await
        .expect("seed session");

    let input = BootstrapInput {
        session: Some("dangling-cwd-session".into()),
        ..assembly_input(None)
    };
    let mut warnings = Vec::new();

    let err = restore_session(
        &input,
        &agent_home,
        "/also-missing/xylitol-fallback",
        &mut warnings,
    )
    .expect_err("stored cwd and fallback both missing must fail");

    assert!(
        matches!(err, BootstrapError::SessionValidation(_)),
        "got {err}"
    );
    assert!(warnings.is_empty());
}

#[test]
#[serial_test::serial(env_global)]
fn resolve_assembly_trusted_includes_project_agents_context_file() {
    log::set_max_level(log::LevelFilter::Debug);
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let proj_xy = project.join(".xylitol");
    std::fs::create_dir_all(&proj_xy).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();
    std::fs::write(project.join("AGENTS.md"), "PROJECT_CONTEXT_BODY").unwrap();
    std::fs::write(
        proj_xy.join("config.yaml"),
        r#"models:
  default_model: m1
  entries:
    m1:
      provider: openai
      model: m
"#,
    )
    .unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    let assembly = resolve_assembly_with(
        &assembly_input(Some(true)),
        env_map(&entries),
        Some(project.as_path()),
    )
    .expect("assembly");

    assert!(
        assembly.context_files.iter().any(
            |(path, body)| path.ends_with("AGENTS.md") && body.contains("PROJECT_CONTEXT_BODY")
        ),
        "context files: {:?}",
        assembly.context_files
    );
}

#[test]
#[serial_test::serial(env_global)]
fn resolve_assembly_enabled_permission_section_builds_engine() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("proj");
    let proj_xy = project.join(".xylitol");
    std::fs::create_dir_all(&proj_xy).unwrap();
    let global = home.path().join(".config").join("xylitol");
    std::fs::create_dir_all(&global).unwrap();
    std::fs::write(
        proj_xy.join("config.yaml"),
        r#"models:
  default_model: m1
  entries:
    m1:
      provider: openai
      model: m
security:
  permission:
    enabled: true
    filesystem:
      write_allowed:
        - /tmp/xylitol-kernel-test
"#,
    )
    .unwrap();

    let home_s = home.path().to_str().unwrap();
    let project_s = project.to_str().unwrap();
    let global_s = global.to_str().unwrap();
    let entries = [
        ("HOME", home_s),
        ("XYLITOL_PROJECT_DIR", project_s),
        ("XYLITOL_CONFIG_DIR", global_s),
    ];

    let assembly = resolve_assembly_with(&assembly_input(Some(true)), env_map(&entries), None)
        .expect("assembly");

    assert!(
        assembly.permission.is_some(),
        "enabled security.permission must build a permission engine"
    );
}
