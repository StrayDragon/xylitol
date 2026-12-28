//! `Model Plugin Package` 发现优先级、内置预设、宽松多 Provider 可用性与零配置推断测试。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_providers::*;
use xylitol_sdk::*;

fn write_package(root: &Path, package: &str, yaml: &str) {
    let dir = root.join(".xylitol").join("packages").join(package);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("package.yaml"), yaml).unwrap();
}

fn env_with(key: &'static str, value: &'static str) -> impl Fn(&str) -> Option<String> {
    move |name| (name == key).then(|| value.to_owned())
}

#[test]
fn packages_follow_user_project_config_precedence() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    write_package(
        &home,
        "acme",
        r#"
schema_version: 1
name: acme
version: 0.1.0
description: user package
profiles:
  shared:
    system_preamble: from-user
models:
  shared-model:
    provider: mock
    profile: shared
    context_window: 1000
"#,
    );
    write_package(
        &home,
        "user-only",
        r#"
schema_version: 1
name: user-only
version: 0.1.0
description: only in home
profiles:
  user-only-profile:
    system_preamble: user-only
models: {}
"#,
    );
    write_package(
        &project,
        "acme",
        r#"
schema_version: 1
name: acme
version: 0.2.0
description: project package
profiles:
  shared:
    system_preamble: from-project
models:
  shared-model:
    provider: mock
    profile: shared
    context_window: 2000
"#,
    );

    let packages = discover_model_packages(Some(&home), Some(&project)).unwrap();
    let acme = packages
        .iter()
        .find(|package| package.name == "acme")
        .expect("project package overrides user package");
    assert_eq!(acme.version, "0.2.0");
    assert_eq!(
        acme.profiles["shared"].system_preamble.as_deref(),
        Some("from-project")
    );
    assert_eq!(acme.models["shared-model"].context_window, Some(2000));
    assert!(packages.iter().any(|package| package.name == "user-only"));

    let mut cfg = ProvidersConfigFile::default();
    apply_packages(&mut cfg, &packages);
    let user_cfg = ProvidersConfigFile::from_yaml_str(
        r#"
schema_version: 1
default_provider: mock
default_model: shared-model
profiles:
  shared:
    system_preamble: from-config
models:
  shared-model:
    provider: mock
    profile: shared
    context_window: 3000
"#,
    )
    .unwrap();
    cfg.merge_layer(&user_cfg);

    let catalog = ModelCatalog::builtin();
    let resolved = cfg.resolve_model("shared-model", &catalog).unwrap();
    assert_eq!(resolved.system_preamble, "from-config");
    assert_eq!(resolved.context_window, Some(3000));
}

#[test]
fn builtin_universal_and_frontier_minimal_presets_have_no_model_matrix() {
    let profiles = builtin_profiles();
    assert_eq!(profiles.len(), 2);
    assert!(profiles.contains_key(UNIVERSAL_PROFILE_NAME));
    assert!(profiles.contains_key(FRONTIER_MINIMAL_PROFILE_NAME));

    let cfg = ProvidersConfigFile::from_yaml_str(
        r#"
schema_version: 1
default_provider: mock
default_model: m-universal
models:
  m-universal:
    provider: mock
    profile: universal
  m-neutral:
    provider: mock
    profile: neutral
  m-frontier:
    provider: mock
    profile: frontier-minimal
"#,
    )
    .unwrap();
    let catalog = ModelCatalog::builtin();

    let universal = cfg.resolve_model("m-universal", &catalog).unwrap();
    assert_eq!(universal.profile_name, "universal");
    assert_eq!(universal.window_policy, WindowPolicyConfig::default());
    assert_eq!(
        universal.snapshot.context_mode,
        ContextEvolutionMode::Neutral
    );

    let neutral = cfg.resolve_model("m-neutral", &catalog).unwrap();
    assert_eq!(neutral.window_policy, WindowPolicyConfig::default());
    assert_eq!(neutral.snapshot.context_mode, ContextEvolutionMode::Neutral);

    let frontier = cfg.resolve_model("m-frontier", &catalog).unwrap();
    assert_eq!(frontier.profile_name, "frontier-minimal");
    assert_eq!(
        frontier.snapshot.context_mode,
        ContextEvolutionMode::Frontier
    );
    assert!(frontier.window_policy.expose_meter);
    assert_eq!(frontier.window_policy.emergency_compact_ratio, 0.92);
}

#[test]
fn project_package_layers_after_user_package_regardless_of_name_order() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    write_package(
        &home,
        "zzz-user",
        r#"
schema_version: 1
name: zzz-user
version: 0.1.0
description: sorts after project package name
profiles:
  shared:
    system_preamble: from-user-zzz
models: {}
"#,
    );
    write_package(
        &project,
        "aaa-project",
        r#"
schema_version: 1
name: aaa-project
version: 0.1.0
description: sorts before user package name
profiles:
  shared:
    system_preamble: from-project-aaa
models: {}
"#,
    );

    let packages = discover_model_packages(Some(&home), Some(&project)).unwrap();
    let mut cfg = ProvidersConfigFile::from_yaml_str(
        "schema_version: 1\nmodels:\n  m:\n    provider: mock\n    profile: shared\n",
    )
    .unwrap();
    apply_packages(&mut cfg, &packages);
    let resolved = cfg.resolve_model("m", &ModelCatalog::builtin()).unwrap();
    assert_eq!(resolved.profile_name, "shared");
    assert_eq!(resolved.system_preamble, "from-project-aaa");
}

#[test]
fn package_events_directory_is_ignored_and_tools_directory_is_collected() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    let pkg_dir = project.join(".xylitol").join("packages").join("events-pkg");
    fs::create_dir_all(pkg_dir.join("events").join("sub")).unwrap();
    fs::write(
        pkg_dir.join("events").join("sub").join("noise.yaml"),
        "bad: [",
    )
    .unwrap();
    fs::write(
        pkg_dir.join("package.yaml"),
        r#"
schema_version: 1
name: events-pkg
version: 0.1.0
description: has events
profiles: {}
models: {}
"#,
    )
    .unwrap();

    let packages = discover_model_packages(None, Some(&project)).unwrap();
    assert_eq!(packages.len(), 1);
    assert!(packages[0].tools_dir.is_none());
    assert!(package_tools_dirs(&packages).is_empty());

    let tools_dir = pkg_dir.join("tools");
    fs::create_dir_all(&tools_dir).unwrap();
    let packages = discover_model_packages(None, Some(&project)).unwrap();
    assert_eq!(package_tools_dirs(&packages), vec![tools_dir]);
}

#[test]
fn malformed_package_yaml_reports_path_annotated_error() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("project");
    let pkg_dir = project.join(".xylitol").join("packages").join("broken");
    fs::create_dir_all(&pkg_dir).unwrap();
    let manifest = pkg_dir.join("package.yaml");
    fs::write(&manifest, "schema_version: [not-valid").unwrap();
    let err = discover_model_packages(None, Some(&project)).unwrap_err();
    let rendered = err.to_string();
    assert!(
        rendered.contains(&manifest.display().to_string()),
        "error must carry manifest path: {rendered}"
    );

    fs::write(
        &manifest,
        "schema_version: 2\nname: broken\nversion: 1.0.0\ndescription: future\nprofiles: {}\nmodels: {}\n",
    )
    .unwrap();
    let err = discover_model_packages(None, Some(&project)).unwrap_err();
    assert!(err.to_string().contains(&manifest.display().to_string()));

    fs::remove_file(&manifest).unwrap();
    let err = discover_model_packages(None, Some(&project)).unwrap_err();
    assert!(err.to_string().contains(&manifest.display().to_string()));
}

#[test]
fn lenient_router_records_missing_key_and_returns_actionable_hint() {
    let cfg =
        ProvidersConfigFile::zero_config_default(env_with("OPENAI_API_KEY", "sk-openai"), None);
    let catalog = Arc::new(ModelCatalog::builtin());
    let router = ProviderRouter::from_config_lenient(
        &cfg,
        Arc::clone(&catalog),
        env_with("OPENAI_API_KEY", "sk-openai"),
    )
    .expect("lenient router");
    let availability = router.availability();
    assert_eq!(
        availability.get("openai"),
        Some(&ProviderAvailability::Ready)
    );
    assert_eq!(
        availability.get("anthropic"),
        Some(&ProviderAvailability::MissingApiKey {
            env_var: "ANTHROPIC_API_KEY".into()
        })
    );

    let strict_err =
        ProviderRouter::from_config(&cfg, catalog, env_with("OPENAI_API_KEY", "sk-openai"))
            .err()
            .expect("strict router must report missing key");
    assert!(strict_err.to_string().contains("ANTHROPIC_API_KEY"));

    let req = LlmRequest {
        fingerprint: CachePrefixFingerprint {
            model_id: "claude-sonnet-4-6".into(),
            manifest: EpochManifest {
                harness_config_hash: "c".repeat(64),
                tool_manifest_hash: "t".repeat(64),
            },
        },
        system_blocks: vec![],
        messages: vec![],
        tools: vec![],
        max_output_tokens: None,
        temperature: None,
        provider_options: BTreeMap::new(),
        immutable_prefix_messages: None,
    };
    let (delta_tx, _delta_rx) = mpsc::channel(4);
    let err = futures_executor_block_on(router.complete(req, delta_tx, CancellationToken::new()))
        .expect_err("missing-key provider must fail before network");
    let ProviderError::Fatal(message) = err else {
        panic!("expected fatal provider error, got {err:?}");
    };
    assert!(message.contains("export ANTHROPIC_API_KEY="), "{message}");
    assert!(message.contains("~/.xylitol/config.yaml"), "{message}");
    assert!(!message.contains("stack backtrace"), "{message}");
}

fn futures_executor_block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

#[test]
fn zero_config_default_infers_model_and_provider_by_key_or_override() {
    let none = |_: &str| None;
    let both = |name: &str| match name {
        "ANTHROPIC_API_KEY" => Some("sk-a".to_owned()),
        "OPENAI_API_KEY" => Some("sk-o".to_owned()),
        _ => None,
    };
    let only_openai = |name: &str| (name == "OPENAI_API_KEY").then(|| "sk-o".to_owned());

    let cfg = ProvidersConfigFile::zero_config_default(none, None);
    assert_eq!(cfg.default_model.as_deref(), Some("claude-sonnet-4-6"));
    assert_eq!(cfg.default_provider, "anthropic");
    assert!(cfg.models.contains_key("claude-sonnet-4-6"));
    assert!(cfg.models.contains_key("gpt-5.4"));

    let cfg = ProvidersConfigFile::zero_config_default(both, None);
    assert_eq!(cfg.default_model.as_deref(), Some("claude-sonnet-4-6"));
    assert_eq!(cfg.default_provider, "anthropic");

    let cfg = ProvidersConfigFile::zero_config_default(only_openai, None);
    assert_eq!(cfg.default_model.as_deref(), Some("gpt-5.4"));
    assert_eq!(cfg.default_provider, "openai");

    let cfg = ProvidersConfigFile::zero_config_default(both, Some("gpt-5.4"));
    assert_eq!(cfg.default_model.as_deref(), Some("gpt-5.4"));
    assert_eq!(cfg.default_provider, "openai");
    assert_eq!(cfg.models["gpt-5.4"].provider.as_deref(), Some("openai"));

    let cfg = ProvidersConfigFile::zero_config_default(only_openai, Some("claude-opus-4-6"));
    assert_eq!(cfg.default_model.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(cfg.default_provider, "anthropic");
    assert_eq!(
        cfg.models["claude-opus-4-6"].provider.as_deref(),
        Some("anthropic")
    );

    let cfg = ProvidersConfigFile::zero_config_default(both, Some("o3-mini"));
    assert_eq!(cfg.default_provider, "openai");
    assert_eq!(cfg.models["o3-mini"].provider.as_deref(), Some("openai"));
}

#[test]
fn tools_overrides_reject_schema_keys_during_deserialization() {
    for forbidden in ["required", "json_schema"] {
        let yaml = format!(
            "schema_version: 1\nprofiles:\n  strict:\n    tools:\n      overrides:\n        bash:\n          {forbidden}: []\n"
        );
        let err = ProvidersConfigFile::from_yaml_str(&yaml)
            .expect_err("schema keys must be rejected by ToolCopyOverride");
        let rendered = err.to_string();
        assert!(
            rendered.contains("unknown field"),
            "error must name the unknown field: {rendered}"
        );
        assert!(
            rendered.contains(forbidden),
            "error must mention `{forbidden}`: {rendered}"
        );
        assert!(rendered.contains("bash"), "{rendered}");
    }

    let valid = ProvidersConfigFile::from_yaml_str(
        "schema_version: 1\nprofiles:\n  copy:\n    tools:\n      overrides:\n        bash:\n          description: hi\n          description_append: \"!\"\n          param_descriptions:\n            command: run it\n",
    )
    .expect("copy-only overrides must parse");
    let copy = &valid.profiles["copy"].tools.as_ref().unwrap().overrides["bash"];
    assert_eq!(copy.description.as_deref(), Some("hi"));
    assert_eq!(copy.description_append.as_deref(), Some("!"));
    assert_eq!(copy.param_descriptions["command"], "run it");
}
