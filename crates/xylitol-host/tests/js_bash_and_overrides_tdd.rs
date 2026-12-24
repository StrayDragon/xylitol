//! JS `bash` 语义、工具文案覆写、插件包 `tools/` 发现与 `context.delta:tool_guidance` 集成测试。

use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::CreateThreadRequest;
use xylitol_host::js_tools::manifest::{JsToolManifest, MAX_JS_TOOL_TIMEOUT_MS};
use xylitol_host::*;
use xylitol_providers::{ProfileToolsConfig, ToolCopyOverride, compute_tool_schema_digest};
use xylitol_sdk::*;

fn test_config() -> HarnessConfigSnapshot {
    HarnessConfigSnapshot {
        schema_version: 1,
        profile_name: "test".into(),
        model_id: "test-model".into(),
        context_mode: ContextEvolutionMode::Neutral,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: BTreeMap::new(),
    }
}

async fn boot_runtime(data_dir: std::path::PathBuf) -> Arc<HostRuntime> {
    let mut cfg = HostConfig::new(data_dir);
    cfg.extensions.js_tools = Some(Arc::new(JsToolRegistry::new()));
    Arc::new(HostRuntime::boot(cfg).await.expect("boot runtime"))
}

async fn create_thread(runtime: &HostRuntime, project: &Path, id: &str) -> ThreadId {
    runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from(id)),
            session_id: None,
            project_root: project.to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .expect("create thread")
        .thread_id
}

fn tool_ctx(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    project: &Path,
    delta_tx: mpsc::Sender<EphemeralDelta>,
    cancel: CancellationToken,
) -> ToolExecContext {
    ToolExecContext {
        thread_id: thread_id.clone(),
        correlation_id: CorrelationId::from("corr_js_bash_test"),
        tool_call_id: ToolCallId::from("tc_js_bash_test"),
        exec_idempotency_key: IdempotencyKey::from("tc_js_bash_test:attempt:1"),
        effective_project_root: project.to_path_buf(),
        exec_driver: runtime.engine().exec_driver().clone(),
        cas: runtime.engine().cas().clone(),
        delta_tx,
        cancel,
    }
}

async fn payload_text(cas: &Arc<dyn CasStore>, output: &PayloadOrCas) -> String {
    match output {
        PayloadOrCas::Inline { text } => text.clone(),
        PayloadOrCas::Cas(cas_ref) => {
            let bytes = cas
                .get_bytes(&cas_ref.blake3)
                .await
                .expect("read cas")
                .expect("cas object must exist");
            String::from_utf8_lossy(&bytes).into_owned()
        }
    }
}

async fn resolve_bash(runtime: &HostRuntime, thread_id: &ThreadId) -> Arc<dyn Tool> {
    runtime
        .engine()
        .resolve_tool_for(thread_id, "bash")
        .expect("bash tool must be resolved")
}

#[tokio::test]
async fn js_bash_reports_nonzero_exit_code_and_error_semantics() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data")).await;
    let thread_id = create_thread(&runtime, &project, "th_js_bash_nonzero").await;
    let config = test_config();
    let thread = runtime
        .engine()
        .store()
        .get_thread(&thread_id)
        .await
        .unwrap()
        .unwrap();
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config, runtime.engine())
        .await
        .unwrap();
    let bash = resolve_bash(&runtime, &thread_id).await;
    assert_eq!(bash.descriptor().plugin_id, "xylitol.builtin.bash");

    let (delta_tx, _delta_rx) = mpsc::channel(64);
    let outcome = bash
        .execute(
            tool_ctx(
                &runtime,
                &thread_id,
                &project,
                delta_tx,
                CancellationToken::new(),
            ),
            json!({ "command": "printf 'oops'; exit 7", "timeout_ms": 60_000 }),
        )
        .await
        .unwrap();
    let ToolExecOutput::Completed {
        is_error,
        output,
        exit_code,
    } = outcome
    else {
        panic!("nonzero command must complete: {outcome:?}");
    };
    assert!(is_error, "non-zero exit must mark is_error");
    assert_eq!(exit_code, Some(7), "exit_code must propagate from receipt");
    let rendered = payload_text(runtime.engine().cas(), &output).await;
    let receipt: Value = serde_json::from_str(&rendered).expect("receipt json");
    assert_eq!(receipt["exit_code"], 7);
    assert_eq!(receipt["timed_out"], false);
    assert!(
        receipt["output"]
            .as_str()
            .is_some_and(|text| text.contains("oops"))
    );

    let (delta_tx, _delta_rx) = mpsc::channel(64);
    let outcome = bash
        .execute(
            tool_ctx(
                &runtime,
                &thread_id,
                &project,
                delta_tx,
                CancellationToken::new(),
            ),
            json!({ "command": "sleep 5", "timeout_ms": 100 }),
        )
        .await
        .unwrap();
    let ToolExecOutput::Completed {
        is_error,
        output,
        exit_code,
    } = outcome
    else {
        panic!("timed out command must complete with timeout receipt: {outcome:?}");
    };
    assert!(is_error, "timed_out receipt must mark is_error");
    assert_ne!(exit_code, Some(0), "timeout must not report zero exit");
    let rendered = payload_text(runtime.engine().cas(), &output).await;
    let receipt: Value = serde_json::from_str(&rendered).expect("receipt json");
    assert_eq!(receipt["timed_out"], true);

    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn js_bash_cancellation_aborts_and_large_output_spills_to_cas() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data")).await;
    let thread_id = create_thread(&runtime, &project, "th_js_bash_cancel").await;
    let config = test_config();
    let thread = runtime
        .engine()
        .store()
        .get_thread(&thread_id)
        .await
        .unwrap()
        .unwrap();
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config, runtime.engine())
        .await
        .unwrap();
    let bash = resolve_bash(&runtime, &thread_id).await;

    // ~keep 等真实 stdout 首字节到达再取消，确保覆盖进程组回收路径而非启动前短路。
    let cancel = CancellationToken::new();
    let (delta_tx, mut delta_rx) = mpsc::channel(64);
    let watcher_cancel = cancel.clone();
    let watcher = tokio::spawn(async move {
        if delta_rx.recv().await.is_some() {
            watcher_cancel.cancel();
        }
    });
    let outcome = bash
        .execute(
            tool_ctx(&runtime, &thread_id, &project, delta_tx, cancel.clone()),
            json!({ "command": "printf 'begin'; exec sleep 60", "timeout_ms": 60_000 }),
        )
        .await
        .unwrap();
    watcher.await.unwrap();
    match outcome {
        ToolExecOutput::Aborted {
            reason,
            partial_output,
        } => {
            assert_eq!(reason, AbortReason::Cancelled);
            assert!(partial_output.is_some(), "取消时应保留已产出的部分输出");
        }
        other => panic!("取消后必须返回 Aborted，实际: {other:?}"),
    }

    // ~keep 98304 字节刻意越过 64 KiB 阈值，验证驱动器溢写 CAS 且载荷不截断。
    let (delta_tx, _delta_rx) = mpsc::channel(64);
    let outcome = bash
        .execute(
            tool_ctx(
                &runtime,
                &thread_id,
                &project,
                delta_tx,
                CancellationToken::new(),
            ),
            json!({ "command": "printf 'a%.0s' {1..98304}", "timeout_ms": 60_000 }),
        )
        .await
        .unwrap();
    let ToolExecOutput::Completed {
        is_error, output, ..
    } = outcome
    else {
        panic!("大输出应正常完成: {outcome:?}");
    };
    assert!(!is_error);
    let rendered = payload_text(runtime.engine().cas(), &output).await;
    let receipt: Value = serde_json::from_str(&rendered).expect("receipt json");
    let cas_ref = &receipt["cas_ref"];
    assert!(
        cas_ref.is_object(),
        "96 KiB 输出必须溢写为 CAS 引用，实际回执: {receipt}"
    );
    assert_eq!(cas_ref["byte_len"], 98_304);
    let bytes = runtime
        .engine()
        .cas()
        .get_bytes(cas_ref["blake3"].as_str().unwrap())
        .await
        .unwrap()
        .expect("CAS 中必须存在溢写对象");
    assert_eq!(bytes.len(), 98_304);
    assert!(bytes.iter().all(|b| *b == b'a'));

    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn js_bash_allows_300s_timeout_cap() {
    assert_eq!(MAX_JS_TOOL_TIMEOUT_MS, 300_000);
    let manifest =
        JsToolManifest::parse_str(include_str!("../src/js_tools/builtin/bash/manifest.json"))
            .expect("bash manifest parses");
    assert_eq!(manifest.limits.timeout_ms, 300_000);

    let mut oversized: serde_json::Value =
        serde_json::from_str(include_str!("../src/js_tools/builtin/bash/manifest.json")).unwrap();
    oversized["limits"]["timeout_ms"] = json!(300_001);
    let err = JsToolManifest::parse_str(&serde_json::to_string(&oversized).unwrap())
        .expect_err("timeout above 300s must be rejected");
    assert!(err.to_string().contains("300000"));

    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data")).await;
    let thread_id = create_thread(&runtime, &project, "th_js_bash_timeout_cap").await;
    let config = test_config();
    let thread = runtime
        .engine()
        .store()
        .get_thread(&thread_id)
        .await
        .unwrap()
        .unwrap();
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config, runtime.engine())
        .await
        .unwrap();
    let bash = resolve_bash(&runtime, &thread_id).await;
    let (delta_tx, _delta_rx) = mpsc::channel(64);
    let outcome = bash
        .execute(
            tool_ctx(
                &runtime,
                &thread_id,
                &project,
                delta_tx,
                CancellationToken::new(),
            ),
            json!({ "command": "printf ok", "timeout_ms": 300_000 }),
        )
        .await
        .unwrap();
    let ToolExecOutput::Completed {
        is_error, output, ..
    } = outcome
    else {
        panic!("echo at 300s cap should complete: {outcome:?}");
    };
    assert!(!is_error);
    let rendered = payload_text(runtime.engine().cas(), &output).await;
    assert!(rendered.contains("ok"));
    runtime.shutdown().await.unwrap();
}

struct DemoCopyTool {
    descriptor: ToolDescriptor,
}

impl DemoCopyTool {
    fn new() -> Self {
        let description = "original demo description";
        let json_schema = json!({
            "type": "object",
            "required": ["path"],
            "additionalProperties": false,
            "properties": {
                "path": { "type": "string", "description": "old path description" },
                "mode": { "type": "string", "enum": ["fast", "safe"] }
            }
        });
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "test.demo_copy".into(),
                wire_name: "demo_copy".into(),
                version: "1.0.0".into(),
                schema_digest: compute_tool_schema_digest(description, &json_schema),
                description: description.into(),
                json_schema,
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
            },
        }
    }
}

#[async_trait]
impl Tool for DemoCopyTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        _ctx: ToolExecContext,
        _arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::try_inline("ok").unwrap(),
            exit_code: Some(0),
        })
    }
}

fn register_demo_tool(manager: &PluginMountManager) {
    let tool: Arc<dyn Tool> = Arc::new(DemoCopyTool::new());
    let descriptor = tool.descriptor().clone();
    manager
        .register_tool(
            PluginMountDescriptor {
                plugin_id: descriptor.plugin_id,
                version: descriptor.version,
                kind: PluginCapabilityKind::Tool,
                control_plane: ControlPlane::HumanOnly,
                default_enabled: true,
                description: descriptor.description,
            },
            tool,
        )
        .expect("register demo tool");
}

#[test]
fn tools_overrides_apply_copy_only_and_recompute_schema_digest() {
    let manager = Arc::new(PluginMountManager::new());
    register_demo_tool(&manager);
    let original_digest = DemoCopyTool::new().descriptor().schema_digest.clone();

    let mut overrides = BTreeMap::new();
    overrides.insert(
        "demo_copy".to_owned(),
        ToolCopyOverride {
            description: Some("overridden description".into()),
            description_append: Some(" appended".into()),
            param_descriptions: BTreeMap::from([
                ("path".to_owned(), "new path description".to_owned()),
                ("mode".to_owned(), "mode help".to_owned()),
            ]),
        },
    );
    let profile = ProfileToolsConfig {
        overrides,
        ..ProfileToolsConfig::default()
    };
    let thread_id = ThreadId::from("th_override");
    let project = TempDir::new().unwrap();
    let resolved = manager
        .resolve_tools_for(&thread_id, project.path(), &profile)
        .expect("resolve with override");
    let tool = resolved
        .iter()
        .find(|tool| tool.descriptor().wire_name == "demo_copy")
        .expect("demo_copy resolved");
    let descriptor = tool.descriptor();
    assert_eq!(descriptor.description, "overridden description appended");
    assert_eq!(
        descriptor.json_schema["properties"]["path"]["description"],
        "new path description"
    );
    assert_eq!(
        descriptor.json_schema["properties"]["path"]["type"],
        "string"
    );
    assert_eq!(
        descriptor.json_schema["properties"]["mode"]["enum"],
        json!(["fast", "safe"])
    );
    assert_eq!(descriptor.json_schema["required"], json!(["path"]));
    assert_eq!(descriptor.json_schema["additionalProperties"], false);
    assert_ne!(descriptor.schema_digest, original_digest);
    assert_eq!(
        descriptor.schema_digest,
        compute_tool_schema_digest(&descriptor.description, &descriptor.json_schema)
    );

    let manifest = manager
        .preview_thread_manifest(&thread_id, project.path(), &profile)
        .expect("preview manifest");
    let manifest_tool = manifest
        .tools
        .iter()
        .find(|tool| tool.wire_name == "demo_copy")
        .expect("demo_copy in manifest");
    assert_eq!(manifest_tool.schema_digest, descriptor.schema_digest);
}

#[test]
fn tools_overrides_reject_unknown_parameter_key() {
    let manager = Arc::new(PluginMountManager::new());
    register_demo_tool(&manager);
    let mut overrides = BTreeMap::new();
    overrides.insert(
        "demo_copy".to_owned(),
        ToolCopyOverride {
            description: None,
            description_append: None,
            param_descriptions: BTreeMap::from([("does_not_exist".to_owned(), "nope".to_owned())]),
        },
    );
    let profile = ProfileToolsConfig {
        overrides,
        ..ProfileToolsConfig::default()
    };
    let project = TempDir::new().unwrap();
    let err = manager
        .resolve_tools_for(
            &ThreadId::from("th_override_unknown"),
            project.path(),
            &profile,
        )
        .err()
        .expect("unknown parameter must be rejected");
    assert!(
        err.to_string()
            .contains("unknown parameter `does_not_exist`"),
        "{err}"
    );
}

fn write_js_tool(root: &Path, description: &str) {
    let dir = root.join("demo.tool").join("1.0.0");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_string_pretty(&json!({
            "schema_version": 1,
            "plugin_id": "demo.tool",
            "wire_name": "demo_tool",
            "version": "1.0.0",
            "variant": "default",
            "description": description,
            "json_schema": { "type": "object", "properties": {} },
            "side_effect": "read_only",
            "idempotent_hint": true,
            "control_plane": "agent_togglable",
            "limits": { "timeout_ms": 5000, "heap_mb": 16 }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(dir.join("entry.js"), "return 'ok';\n").unwrap();
}

#[tokio::test]
async fn package_tools_directories_load_into_js_registry_with_precedence() {
    let dir = TempDir::new().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    let data = dir.path().join("data");

    let home_packages = home.join(".xylitol").join("packages");
    let project_packages = project.join(".xylitol").join("packages");
    write_js_tool(&home_packages.join("pkg").join("tools"), "home-package");
    write_js_tool(&home.join(".xylitol").join("tools"), "home-tools");
    write_js_tool(
        &project_packages.join("pkg").join("tools"),
        "project-package",
    );
    fs::write(
        project_packages.join("pkg").join("package.yaml"),
        "schema_version: 1\nname: pkg\nversion: 0.1.0\ndescription: pkg\nprofiles: {}\nmodels: {}\n",
    )
    .unwrap();
    fs::create_dir_all(project_packages.join("pkg").join("events")).unwrap();
    fs::write(
        project_packages
            .join("pkg")
            .join("events")
            .join("ignored.json"),
        "not json",
    )
    .unwrap();

    let registry = Arc::new(JsToolRegistry::with_home_tools_dir(Some(
        home.join(".xylitol").join("tools"),
    )));
    let mut cfg = HostConfig::new(data);
    cfg.extensions.js_tools = Some(Arc::clone(&registry));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.unwrap());
    runtime.reload_js_tools(&project).unwrap();
    let description = |registry: &JsToolRegistry| -> String {
        registry
            .packages()
            .into_iter()
            .find(|package| package.manifest.plugin_id == "demo.tool")
            .expect("demo.tool loaded")
            .manifest
            .description
            .clone()
    };
    assert_eq!(description(&registry), "project-package");

    write_js_tool(&project.join(".xylitol").join("tools"), "project-tools");
    runtime.reload_js_tools(&project).unwrap();
    assert_eq!(description(&registry), "project-tools");
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn append_tool_guidance_emits_tail_context_delta_without_mutating_manifest() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let runtime = boot_runtime(dir.path().join("data")).await;
    let thread_id = create_thread(&runtime, &project, "th_tool_guidance").await;
    let before_manifest = runtime.engine().build_tool_manifest_for(&thread_id);

    runtime
        .append_tool_guidance(&thread_id, "demo_copy", "Prefer demo_copy in this turn.")
        .await
        .expect("append tool guidance");

    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&thread_id, 0, 100)
        .await
        .unwrap();
    let fact = facts
        .iter()
        .find(|fact| {
            fact.payload_json["namespace"] == "context.delta"
                && fact.payload_json["ext_type"] == TOOL_GUIDANCE_EXT_TYPE
        })
        .expect("tool_guidance extension fact");
    let envelope: ContextDeltaEnvelope =
        serde_json::from_value(fact.payload_json["data"].clone()).unwrap();
    assert_eq!(envelope.key, "demo_copy");
    assert_eq!(envelope.action, DeltaAction::Update);
    assert_eq!(envelope.rendered_text, "Prefer demo_copy in this turn.");
    assert!(!envelope.content_hash.is_empty());
    assert_eq!(envelope.meta.unwrap()["ext_type"], "tool_guidance");

    let after_manifest = runtime.engine().build_tool_manifest_for(&thread_id);
    assert_eq!(
        before_manifest.tools, after_manifest.tools,
        "悬尾指导不得修改同纪元工具清单前缀"
    );
    runtime.shutdown().await.unwrap();
}
