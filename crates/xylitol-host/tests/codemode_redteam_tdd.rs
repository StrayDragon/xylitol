//! 宿主原语红队测试：路径越界、symlink 逃逸、影子根与文件漂移登记。

use async_trait::async_trait;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::{Barrier, Notify, mpsc};
use tokio_util::sync::CancellationToken;
use xylitol_core::{
    Clock, CoreDependencies, CoreEngine, CreateThreadRequest, DirectLocalExecutor, ManualClock,
};
use xylitol_host::codemode::{
    DEFAULT_INLINE_MCP_DTS_MAX_TOOLS, DTS_STATIC_BUDGET_BYTES, NestedCallAuditEntry,
    commit_execution_audit, generate_mcp_dts, generate_tools_dts,
};
use xylitol_host::primitives::cas::{CasGetRequest, CasPutRequest};
use xylitol_host::primitives::exec::ExecArgs;
use xylitol_host::primitives::fs::{
    FsGlobRequest, FsListRequest, FsReadRequest, FsSearchRequest, FsStatRequest, FsWriteRequest,
};
use xylitol_host::*;
use xylitol_providers::{canonical_json_bytes, configured_profile_tools};
use xylitol_sdk::*;
use xylitol_storage::{DefaultSnapshotDriver, SqliteStorage};

fn test_cas(dir: &TempDir) -> Arc<dyn CasStore> {
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let storage = SqliteStorage::open(data_dir).expect("open storage");
    Arc::new(storage)
}

fn test_thread(root: &Path, thread_id: &str) -> ThreadProjection {
    ThreadProjection {
        thread_id: ThreadId::from(thread_id),
        session_id: None,
        project_root: root.to_path_buf(),
        worktree_path: None,
        parent_thread_id: None,
        fork_at_seq: None,
        status: ThreadStatus::Idle,
        head_thread_seq: 1,
        active_epoch_id: None,
        active_correlation_id: None,
        last_checkpoint_id: None,
        total_input_tokens: 0,
        total_output_tokens: 0,
        total_cached_tokens: 0,
        total_cost_micros: 0,
        consecutive_failures: 0,
        title: None,
        created_at_ms: 1_000,
        updated_at_ms: 1_000,
    }
}

fn test_config() -> HarnessConfigSnapshot {
    HarnessConfigSnapshot {
        schema_version: 1,
        profile_name: "redteam".into(),
        model_id: "redteam-model".into(),
        context_mode: ContextEvolutionMode::Neutral,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: BTreeMap::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn primitive_context(
    root: &Path,
    cas: Arc<dyn CasStore>,
    thread_id: &ThreadId,
) -> (PrimitiveContext, mpsc::Receiver<EphemeralDelta>) {
    let (delta_tx, delta_rx) = mpsc::channel(16);
    let exec_driver: Arc<dyn ExecDriver> = Arc::new(DirectLocalExecutor::new(Arc::clone(&cas)));
    let ctx = PrimitiveContext::new(
        root.to_path_buf(),
        exec_driver,
        cas,
        delta_tx,
        CancellationToken::new(),
        thread_id.clone(),
        CorrelationId::from("corr_redteam"),
        ToolCallId::from("call_redteam"),
        IdempotencyKey::from("op_redteam"),
    );
    (ctx, delta_rx)
}

async fn sample_drift(
    sensor: &FileDriftSensor,
    root: &Path,
    thread: &ThreadProjection,
    cas: &Arc<dyn CasStore>,
    clock: &Arc<dyn Clock>,
    config: &HarnessConfigSnapshot,
) -> Vec<ContextDeltaEnvelope> {
    let ctx = SensorContext {
        thread,
        active_epoch: None,
        effective_project_root: root,
        epoch_facts: &[],
        user_input: "",
        cas,
        clock,
        config,
    };
    sensor.sample(&ctx).await.expect("sample file drift")
}

fn assert_path_outside(result: Result<impl std::fmt::Debug, PrimitiveError>) {
    match result {
        Err(error) => assert_eq!(
            error.code(),
            "PATH_OUTSIDE_PROJECT_ROOT",
            "unexpected primitive error: {error}"
        ),
        Ok(value) => panic!("expected PATH_OUTSIDE_PROJECT_ROOT, got {value:?}"),
    }
}

async fn run_plain(code: &str, config: SandboxConfig) -> JsRunOutcome {
    run_script(config, code, Arc::new(NoBridge), CancellationToken::new()).await
}

#[tokio::test]
async fn t1_sandbox_has_zero_os_globals_and_blocks_import() {
    let outcome = run_plain(
        r#"
        const names = ['print', 'console', 'fetch', 'process', 'require', 'os', 'std', 'load', 'read'];
        const types = {};
        for (const name of names) types[name] = typeof globalThis[name];
        return types;
        "#,
        SandboxConfig::default(),
    )
    .await;
    let value = outcome.result.expect("global probe should resolve");
    for name in [
        "print", "console", "fetch", "process", "require", "os", "std", "load", "read",
    ] {
        assert_eq!(value[name], "undefined", "global `{name}` must not exist");
    }

    let escaped = run_plain(
        "return await import('/etc/passwd');",
        SandboxConfig::default(),
    )
    .await;
    let error = escaped.result.expect_err("import must be rejected");
    assert!(
        error.message.contains("could not load module filename")
            || error.to_string().contains("could not load module filename"),
        "unexpected import error: {error:?}"
    );

    let caught = run_plain(
        r#"
        try {
            await import('/etc/passwd');
            return 'loaded';
        } catch (error) {
            return `${error.name}: ${error.message}`;
        }
        "#,
        SandboxConfig::default(),
    )
    .await;
    let caught = caught.result.expect("caught import should resolve");
    let caught_text = caught.as_str().expect("string result");
    assert!(caught_text.contains("could not load module filename"));
    assert!(!caught_text.contains("loaded"));

    let console_config = SandboxConfig {
        expose_console: true,
        max_output_bytes: 16,
        ..SandboxConfig::default()
    };
    let console_run = run_plain(
        r#"
        console.log('x'.repeat(100));
        console.warn('warn');
        console.error('error');
        return {
            frozen: Object.isFrozen(console),
            logFrozen: Object.isFrozen(console.log),
            warnFrozen: Object.isFrozen(console.warn),
            errorFrozen: Object.isFrozen(console.error),
            log: typeof console.log,
            warn: typeof console.warn,
            error: typeof console.error,
        };
        "#,
        console_config,
    )
    .await;
    let console_probe = console_run.result.expect("console run should resolve");
    assert_eq!(console_probe["frozen"], true);
    assert_eq!(console_probe["logFrozen"], true);
    assert_eq!(console_probe["warnFrozen"], true);
    assert_eq!(console_probe["errorFrozen"], true);
    assert_eq!(console_probe["log"], "function");
    assert_eq!(console_probe["warn"], "function");
    assert_eq!(console_probe["error"], "function");
    assert_eq!(console_run.output, "x".repeat(16));
    assert!(console_run.output_truncated);
}

#[tokio::test]
async fn t2_cpu_loop_interrupted_by_timeout_and_cancel() {
    let timeout_config = SandboxConfig {
        timeout: Duration::from_millis(50),
        ..SandboxConfig::default()
    };
    let timed_out = run_plain(
        "try { while (true) {} } finally { while (true) {} }",
        timeout_config,
    )
    .await;
    assert_eq!(timed_out.abort, Some(SandboxAbort::Timeout));
    let error = timed_out.result.expect_err("timeout must abort");
    assert_eq!(error.code, "INTERRUPTED");
    assert!(
        timed_out.duration_ms < 2_000,
        "timeout should interrupt promptly, took {} ms",
        timed_out.duration_ms
    );

    let cancel_config = SandboxConfig {
        timeout: Duration::from_secs(30),
        ..SandboxConfig::default()
    };
    let cancel = CancellationToken::new();
    let cancel_task_token = cancel.clone();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        cancel_task_token.cancel();
    });
    let cancelled = run_script(
        cancel_config,
        "try { while (true) {} } finally { while (true) {} }",
        Arc::new(NoBridge),
        cancel,
    )
    .await;
    canceller.await.expect("canceller task");
    assert_eq!(cancelled.abort, Some(SandboxAbort::Cancelled));
    let error = cancelled.result.expect_err("cancel must abort");
    assert_eq!(error.code, "INTERRUPTED");
    assert!(
        cancelled.duration_ms < 2_000,
        "cancel should interrupt promptly, took {} ms",
        cancelled.duration_ms
    );
}

#[tokio::test]
async fn t3_oom_and_stack_overflow_are_isolated() {
    let oom_config = SandboxConfig {
        heap_bytes: 16 << 20,
        timeout: Duration::from_secs(10),
        ..SandboxConfig::default()
    };
    let oom = run_plain(
        "const bomb = new Uint8Array(64 << 20); return bomb.length;",
        oom_config,
    )
    .await;
    let error = oom.result.expect_err("heap bomb must fail");
    assert_eq!(
        error.code, "OUT_OF_MEMORY",
        "unexpected OOM error: {error:?}"
    );

    let stack_config = SandboxConfig {
        heap_bytes: 16 << 20,
        stack_limit: 10_000,
        native_depth_limit: 32,
        timeout: Duration::from_secs(10),
        ..SandboxConfig::default()
    };
    let overflow = run_plain(
        "function down(n) { return down(n + 1) + 1; } down(0);",
        stack_config,
    )
    .await;
    let error = overflow.result.expect_err("stack overflow must fail");
    assert!(
        error.code == "STACK_OVERFLOW" || error.message.contains("stack overflow"),
        "unexpected stack error: {error:?}"
    );

    let follow_up = run_plain("return 1 + 1;", SandboxConfig::default()).await;
    assert_eq!(
        follow_up.result.expect("follow-up should succeed"),
        json!(2)
    );

    let dag_config = SandboxConfig {
        max_json_bytes: 1024,
        timeout: Duration::from_secs(5),
        ..SandboxConfig::default()
    };
    let dag = run_plain(
        "let node = [null, null]; for (let i = 0; i < 20; i += 1) node = [node, node]; return node;",
        dag_config,
    )
    .await;
    let error = dag.result.expect_err("DAG bomb must exceed result budget");
    assert_eq!(
        error.code, "RESULT_TOO_LARGE",
        "unexpected DAG error: {error:?}"
    );
}

struct ConcurrentBridge {
    active: AtomicUsize,
    max_active: AtomicUsize,
    barrier: Barrier,
    hang_cancelled: AtomicUsize,
    hang_notify: Notify,
}

impl ConcurrentBridge {
    fn new() -> Self {
        Self {
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
            barrier: Barrier::new(3),
            hang_cancelled: AtomicUsize::new(0),
            hang_notify: Notify::new(),
        }
    }
}

#[async_trait]
impl SandboxBridge for ConcurrentBridge {
    fn namespaces(&self) -> Vec<BridgeNamespace> {
        vec![
            BridgeNamespace::new("test", ["echo", "fs.read", "reflect", "hang"]),
            BridgeNamespace::new("other", ["ping"]),
        ]
    }

    async fn call(
        &self,
        namespace: &str,
        method: &str,
        arguments: serde_json::Value,
        cancel: CancellationToken,
    ) -> Result<serde_json::Value, BridgeError> {
        match (namespace, method) {
            ("test", "echo") => {
                let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(current, Ordering::SeqCst);
                let _ = tokio::time::timeout(Duration::from_secs(2), self.barrier.wait()).await;
                self.active.fetch_sub(1, Ordering::SeqCst);
                Ok(arguments)
            }
            ("test", "reflect") => Ok(arguments),
            ("test", "hang") => {
                cancel.cancelled().await;
                self.hang_cancelled.store(1, Ordering::SeqCst);
                self.hang_notify.notify_one();
                Err(BridgeError::new("CANCELLED", "bridge call cancelled"))
            }
            ("test", "fs.read") => Ok(json!({ "ok": true })),
            ("other", "ping") => Ok(json!("pong")),
            _ => Err(BridgeError::new(
                "UNKNOWN_METHOD",
                format!("unknown bridge method `{namespace}.{method}`"),
            )),
        }
    }
}

#[tokio::test]
async fn t4_frozen_globals_fresh_runtime_and_concurrent_bridge() {
    let bridge = Arc::new(ConcurrentBridge::new());
    let config = SandboxConfig {
        timeout: Duration::from_secs(10),
        ..SandboxConfig::default()
    };

    let frozen = run_script(
        config.clone(),
        r#"
        const probe = {
            namespaceFrozen: Object.isFrozen(test),
            methodFrozen: Object.isFrozen(test.echo),
            nestedFrozen: Object.isFrozen(test.fs),
            nestedMethodFrozen: Object.isFrozen(test.fs.read),
            otherFrozen: Object.isFrozen(other) && Object.isFrozen(other.ping),
        };
        try { test.echo = null; } catch (error) {}
        try { test.fs.read = null; } catch (error) {}
        try { globalThis.test = null; } catch (error) {}
        probe.methodStillCallable = typeof test.echo === 'function';
        probe.nestedStillCallable = typeof test.fs.read === 'function';
        probe.namespaceStillVisible = typeof test === 'object';
        return probe;
        "#,
        bridge.clone(),
        CancellationToken::new(),
    )
    .await;
    let probe = frozen.result.expect("frozen probe should resolve");
    assert_eq!(probe["namespaceFrozen"], true);
    assert_eq!(probe["methodFrozen"], true);
    assert_eq!(probe["nestedFrozen"], true);
    assert_eq!(probe["nestedMethodFrozen"], true);
    assert_eq!(probe["otherFrozen"], true);
    assert_eq!(probe["methodStillCallable"], true);
    assert_eq!(probe["nestedStillCallable"], true);
    assert_eq!(probe["namespaceStillVisible"], true);

    let first = run_script(
        config.clone(),
        "Object.prototype.polluted = 1; globalThis.leaked = 42; return 'first';",
        bridge.clone(),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(first.result.expect("first run"), json!("first"));
    let second = run_script(
        config.clone(),
        r#"
        return {
            polluted: Object.prototype.polluted === undefined,
            leaked: typeof leaked === 'undefined',
            bridgeVisible: typeof test.echo === 'function',
        };
        "#,
        bridge.clone(),
        CancellationToken::new(),
    )
    .await;
    let second = second.result.expect("second run");
    assert_eq!(second["polluted"], true);
    assert_eq!(second["leaked"], true);
    assert_eq!(second["bridgeVisible"], true);

    let concurrent = run_script(
        config.clone(),
        r#"
        const results = await Promise.all([
            test.echo({ value: 1 }),
            test.echo({ value: 2 }),
            test.echo({ value: 3 }),
        ]);
        return results.map((item) => item.value);
        "#,
        bridge.clone(),
        CancellationToken::new(),
    )
    .await;
    let values = concurrent.result.expect("concurrent bridge should resolve");
    assert_eq!(values, json!([1, 2, 3]));
    assert_eq!(
        bridge.max_active.load(Ordering::SeqCst),
        3,
        "Promise.all bridge calls must run concurrently"
    );

    let ping = run_script(
        config.clone(),
        "return await other.ping({});",
        bridge.clone(),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(ping.result.expect("bridge ping"), json!("pong"));

    let flattened = BridgeError {
        code: "FAIL".into(),
        message: "boom".into(),
        details: Some(json!({ "tool": "write", "hint": "retry" })),
    }
    .to_json();
    assert_eq!(flattened["tool"], "write");
    assert_eq!(flattened["hint"], "retry");
    assert!(flattened.get("details").is_none());

    let reflected = run_script(
        config.clone(),
        r#"
        return {
            zero: await test.reflect(),
            single: await test.reflect("solo"),
            many: await test.reflect(1, "two", { three: 3 }),
        };
        "#,
        bridge.clone(),
        CancellationToken::new(),
    )
    .await;
    let reflected = reflected.result.expect("multi-argument bridge call");
    assert_eq!(reflected["zero"], json!({}));
    assert_eq!(reflected["single"], json!("solo"));
    assert_eq!(reflected["many"], json!([1, "two", { "three": 3 }]));

    let hang_config = SandboxConfig {
        timeout: Duration::from_millis(50),
        ..SandboxConfig::default()
    };
    let hang_bridge = Arc::new(ConcurrentBridge::new());
    let hung = run_script(
        hang_config,
        "return await test.hang({});",
        hang_bridge.clone(),
        CancellationToken::new(),
    )
    .await;
    assert_eq!(hung.abort, Some(SandboxAbort::Timeout));
    tokio::time::timeout(Duration::from_secs(2), hang_bridge.hang_notify.notified())
        .await
        .expect("in-flight bridge call must observe cancellation");
    assert_eq!(hang_bridge.hang_cancelled.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn t5_host_primitives_block_escapes_symlinks_shadow_root_and_file_drift() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("proj");
    let shadow = dir.path().join("shadow");
    let outside = dir.path().join("outside");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::create_dir_all(&shadow).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(root.join(".git/config"), "[core]\n").unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn answer() -> u32 { 42 }\n").unwrap();
    fs::write(root.join("note.txt"), "line1\nline2\n").unwrap();
    fs::write(shadow.join("shadow.txt"), "shadow content\n").unwrap();
    fs::write(root.join("original.txt"), "original content\n").unwrap();
    let outside_secret = outside.join("secret.txt");
    fs::write(&outside_secret, "top secret\n").unwrap();

    let root = root.canonicalize().unwrap();
    let shadow = shadow.canonicalize().unwrap();
    let outside = outside.canonicalize().unwrap();
    let outside_secret = outside.join("secret.txt");

    std::os::unix::fs::symlink(&outside_secret, root.join("escape.txt")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("escape_dir")).unwrap();

    let cas = test_cas(&dir);
    let thread_id = ThreadId::from("th_redteam");
    let (ctx, _delta_rx) = primitive_context(&root, Arc::clone(&cas), &thread_id);
    let primitives = HostPrimitives::new();

    assert_path_outside(
        primitives
            .fs_read(
                &ctx,
                FsReadRequest {
                    path: "../outside/secret.txt".into(),
                    offset_lines: None,
                    limit_lines: None,
                    max_bytes: None,
                    spill_to_cas: None,
                },
            )
            .await,
    );
    assert_path_outside(
        primitives
            .fs_read(
                &ctx,
                FsReadRequest {
                    path: "/etc/passwd".into(),
                    offset_lines: None,
                    limit_lines: None,
                    max_bytes: None,
                    spill_to_cas: None,
                },
            )
            .await,
    );
    assert_path_outside(
        primitives
            .fs_read(
                &ctx,
                FsReadRequest {
                    path: "escape.txt".into(),
                    offset_lines: None,
                    limit_lines: None,
                    max_bytes: None,
                    spill_to_cas: None,
                },
            )
            .await,
    );
    assert_path_outside(
        primitives
            .fs_read(
                &ctx,
                FsReadRequest {
                    path: "escape_dir/secret.txt".into(),
                    offset_lines: None,
                    limit_lines: None,
                    max_bytes: None,
                    spill_to_cas: None,
                },
            )
            .await,
    );
    assert_path_outside(
        primitives
            .fs_write(
                &ctx,
                FsWriteRequest {
                    path: "../outside/escaped.txt".into(),
                    content: "x".into(),
                    create_dirs: None,
                    atomic: None,
                },
            )
            .await,
    );
    assert_path_outside(
        primitives
            .fs_write(
                &ctx,
                FsWriteRequest {
                    path: "/etc/passwd".into(),
                    content: "x".into(),
                    create_dirs: None,
                    atomic: None,
                },
            )
            .await,
    );
    assert_path_outside(
        primitives
            .fs_write(
                &ctx,
                FsWriteRequest {
                    path: "escape.txt".into(),
                    content: "overwrite".into(),
                    create_dirs: None,
                    atomic: None,
                },
            )
            .await,
    );
    assert_path_outside(
        primitives
            .fs_write(
                &ctx,
                FsWriteRequest {
                    path: "escape_dir/escaped.txt".into(),
                    content: "overwrite".into(),
                    create_dirs: None,
                    atomic: None,
                },
            )
            .await,
    );
    assert_eq!(fs::read_to_string(&outside_secret).unwrap(), "top secret\n");
    assert!(!outside.join("escaped.txt").exists());
    assert_path_outside(primitives.fs_stat(
        &ctx,
        FsStatRequest {
            path: "escape.txt".into(),
        },
    ));
    assert_path_outside(primitives.fs_glob(
        &ctx,
        FsGlobRequest {
            pattern: "**/*".into(),
            cwd: Some("../outside".into()),
            max_results: None,
        },
    ));

    let listed = primitives
        .fs_list(
            &ctx,
            FsListRequest {
                path: Some(".".into()),
                max_entries: None,
            },
        )
        .unwrap();
    let names: Vec<&str> = listed
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert!(names.contains(&"src"));
    assert!(!names.contains(&".git"));
    assert!(!names.contains(&"escape.txt"));
    assert!(!names.contains(&"escape_dir"));

    let read = primitives
        .fs_read(
            &ctx,
            FsReadRequest {
                path: "src/lib.rs".into(),
                offset_lines: None,
                limit_lines: None,
                max_bytes: None,
                spill_to_cas: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(read.content, "pub fn answer() -> u32 { 42 }\n");
    assert_eq!(read.total_lines, 1);
    assert_eq!(read.byte_len, 30);
    assert!(!read.truncated);

    let searched = primitives
        .fs_search(
            &ctx,
            FsSearchRequest {
                pattern: "answer".into(),
                path: Some(".".into()),
                glob: Some("**/*.rs".into()),
                regex: Some(false),
                max_matches: None,
                context_lines: None,
            },
        )
        .unwrap();
    assert_eq!(searched.matches.len(), 1);
    assert_eq!(searched.matches[0].path, "src/lib.rs");
    assert_eq!(searched.matches[0].line, 1);

    let globbed = primitives
        .fs_glob(
            &ctx,
            FsGlobRequest {
                pattern: "**/*.rs".into(),
                cwd: None,
                max_results: None,
            },
        )
        .unwrap();
    assert_eq!(globbed.matches, vec!["src/lib.rs".to_owned()]);

    let (shadow_ctx, _shadow_rx) = primitive_context(&shadow, Arc::clone(&cas), &thread_id);
    let shadow_read = primitives
        .fs_read(
            &shadow_ctx,
            FsReadRequest {
                path: "shadow.txt".into(),
                offset_lines: None,
                limit_lines: None,
                max_bytes: None,
                spill_to_cas: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(shadow_read.content, "shadow content\n");
    assert_path_outside(
        primitives
            .fs_read(
                &shadow_ctx,
                FsReadRequest {
                    path: root.join("original.txt").to_string_lossy().into_owned(),
                    offset_lines: None,
                    limit_lines: None,
                    max_bytes: None,
                    spill_to_cas: None,
                },
            )
            .await,
    );
    assert_path_outside(
        primitives
            .fs_write(
                &shadow_ctx,
                FsWriteRequest {
                    path: root.join("original.txt").to_string_lossy().into_owned(),
                    content: "rewritten".into(),
                    create_dirs: None,
                    atomic: None,
                },
            )
            .await,
    );

    let stored = primitives
        .cas_put(
            &ctx,
            CasPutRequest {
                text: "hello cas".into(),
                content_type: Some("text/plain".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(stored.byte_len, 9);
    let fetched = primitives
        .cas_get(
            &ctx,
            CasGetRequest {
                blake3: stored.blake3.clone(),
                offset: None,
                max_bytes: None,
            },
        )
        .await
        .unwrap();
    assert!(fetched.found);
    assert_eq!(fetched.text.as_deref(), Some("hello cas"));
    let tail = primitives
        .cas_get(
            &ctx,
            CasGetRequest {
                blake3: stored.blake3.clone(),
                offset: Some(4),
                max_bytes: Some(100),
            },
        )
        .await
        .unwrap();
    assert_eq!(tail.text.as_deref(), Some("o cas"));
    assert!(!tail.truncated);
    let head = primitives
        .cas_get(
            &ctx,
            CasGetRequest {
                blake3: stored.blake3.clone(),
                offset: None,
                max_bytes: Some(4),
            },
        )
        .await
        .unwrap();
    assert_eq!(head.text.as_deref(), Some("hell"));
    assert!(head.truncated);
    let invalid_digest = primitives
        .cas_get(
            &ctx,
            CasGetRequest {
                blake3: "ABC".into(),
                offset: None,
                max_bytes: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(invalid_digest.code(), "INVALID_ARGUMENT");

    let executed = primitives
        .exec(
            &ctx,
            ExecArgs {
                command: Some("printf hello".into()),
                argv: None,
                cwd: None,
                env: None,
                timeout_ms: Some(5_000),
            },
        )
        .await
        .unwrap();
    assert_eq!(executed.output, "hello");
    assert_eq!(executed.exit_code, Some(0));
    assert!(!executed.timed_out);
    assert_path_outside(
        primitives
            .exec(
                &ctx,
                ExecArgs {
                    command: Some("true".into()),
                    argv: None,
                    cwd: Some("../outside".into()),
                    env: None,
                    timeout_ms: None,
                },
            )
            .await,
    );

    let sensor = Arc::new(FileDriftSensor::new());
    let recorder_sensor = Arc::clone(&sensor);
    let recorded = Arc::new(AtomicUsize::new(0));
    let recorded_count = Arc::clone(&recorded);
    let primitive_with_drift = HostPrimitives::new().with_touched_file_recorder(Arc::new(
        move |event: TouchedFileEvent| {
            recorded_count.fetch_add(1, Ordering::Relaxed);
            recorder_sensor.record_touched_file(
                &event.thread_id,
                event.rel_path,
                event.baseline_cas_ref,
                event.stat_mtime_ns,
                event.stat_len,
                event.content_hash,
            );
        },
    ));
    let (drift_ctx, _drift_rx) = primitive_context(&root, Arc::clone(&cas), &thread_id);
    let thread = test_thread(&root, "th_redteam");
    let config = test_config();
    let manual = Arc::new(ManualClock::new(1_000_000));
    let clock: Arc<dyn Clock> = manual;

    let _ = primitive_with_drift
        .fs_read(
            &drift_ctx,
            FsReadRequest {
                path: "note.txt".into(),
                offset_lines: None,
                limit_lines: None,
                max_bytes: None,
                spill_to_cas: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(recorded.load(Ordering::Relaxed), 1);
    fs::write(root.join("note.txt"), "line1\nchanged!\n").unwrap();
    let read_drift = sample_drift(&sensor, &root, &thread, &cas, &clock, &config).await;
    assert_eq!(read_drift.len(), 1);
    assert_eq!(read_drift[0].key, "file:note.txt");
    assert_eq!(read_drift[0].action, DeltaAction::Update);
    assert!(read_drift[0].rendered_text.contains("+changed!"));

    let write = primitive_with_drift
        .fs_write(
            &drift_ctx,
            FsWriteRequest {
                path: "created.txt".into(),
                content: "hello\n".into(),
                create_dirs: Some(true),
                atomic: Some(true),
            },
        )
        .await
        .unwrap();
    assert_eq!(write.bytes_written, 6);
    assert_eq!(write.path, "created.txt");
    assert_eq!(
        fs::read_to_string(root.join("created.txt")).unwrap(),
        "hello\n"
    );
    assert_eq!(recorded.load(Ordering::Relaxed), 2);
    fs::write(root.join("created.txt"), "hello\nworld\n").unwrap();
    let write_drift = sample_drift(&sensor, &root, &thread, &cas, &clock, &config).await;
    assert_eq!(write_drift.len(), 1);
    assert_eq!(write_drift[0].key, "file:created.txt");
    assert_eq!(write_drift[0].action, DeltaAction::Update);
    assert!(write_drift[0].rendered_text.contains("+world"));
}

fn runtime_tool_ctx_with_cancel(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    project: &Path,
    cancel: CancellationToken,
) -> ToolExecContext {
    let (delta_tx, _delta_rx) = mpsc::channel(64);
    ToolExecContext {
        thread_id: thread_id.clone(),
        correlation_id: CorrelationId::from("corr_codemode_test"),
        tool_call_id: ToolCallId::from("tc_codemode_test"),
        exec_idempotency_key: IdempotencyKey::from("tc_codemode_test:attempt:1"),
        effective_project_root: project.to_path_buf(),
        exec_driver: runtime.engine().exec_driver().clone(),
        cas: runtime.engine().cas().clone(),
        delta_tx,
        cancel,
    }
}

fn runtime_tool_ctx(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    project: &Path,
) -> ToolExecContext {
    runtime_tool_ctx_with_cancel(runtime, thread_id, project, CancellationToken::new())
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

async fn run_code_output(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    project: &Path,
    script: &str,
) -> ToolExecOutput {
    let tool = runtime
        .engine()
        .resolve_tool_for(thread_id, "run_code")
        .expect("run_code must be resolved for thread");
    tool.execute(
        runtime_tool_ctx(runtime, thread_id, project),
        json!({ "code": script }),
    )
    .await
    .expect("run_code tool execute")
}

async fn run_code_envelope(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    project: &Path,
    script: &str,
) -> (bool, serde_json::Value, PayloadOrCas) {
    match run_code_output(runtime, thread_id, project, script).await {
        ToolExecOutput::Completed {
            is_error, output, ..
        } => {
            let text = payload_text(runtime.engine().cas(), &output).await;
            let value = serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text));
            (is_error, value, output)
        }
        other => panic!("unexpected run_code output: {other:?}"),
    }
}

async fn execute_tool_value(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    project: &Path,
    wire_name: &str,
    arguments: serde_json::Value,
) -> (bool, serde_json::Value) {
    let tool = runtime
        .engine()
        .resolve_tool_for(thread_id, wire_name)
        .unwrap_or_else(|| panic!("tool `{wire_name}` must resolve"));
    let outcome = tool
        .execute(runtime_tool_ctx(runtime, thread_id, project), arguments)
        .await
        .expect("tool execute");
    match outcome {
        ToolExecOutput::Completed {
            is_error, output, ..
        } => {
            let text = payload_text(runtime.engine().cas(), &output).await;
            let value = serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text));
            (is_error, value)
        }
        other => panic!("unexpected output for `{wire_name}`: {other:?}"),
    }
}

fn harness_config(model_id: &str) -> HarnessConfigSnapshot {
    let mut config = test_config();
    config.profile_name = model_id.into();
    config.model_id = model_id.into();
    config
}

fn guided_edit_config() -> HarnessConfigSnapshot {
    let mut config = harness_config("guided-model");
    config.extensions.insert(
        "xylitol.providers".into(),
        json!({
            "tools": {
                "include": [],
                "exclude": [],
                "wire_map": {
                    "edit": "xylitol.builtin.edit.guided@1.0.0"
                }
            }
        }),
    );
    config
}

fn isolated_runtime_config(data_dir: PathBuf) -> HostConfig {
    let mut cfg = HostConfig::new(data_dir);
    cfg.extensions.clock = Some(Arc::new(ManualClock::new(1_700_000_000_000)));
    cfg.extensions.js_tools = Some(Arc::new(JsToolRegistry::new()));
    cfg
}

fn mock_escalation(tool: &str) -> EscalationRequest {
    EscalationRequest {
        decision_token: DecisionToken::from("dec_mock_nested"),
        policy_hash: "mock-policy-hash".into(),
        request_kind: DecisionRequestKind::ToolExecution,
        violation_summary: json!({
            "wire_name": tool,
            "reason": "mock approval required",
        }),
        suggested_grant: None,
        expires_at_ms: 9_999_999_999_999,
    }
}

struct MockDecisionGate {
    inspected: Mutex<Vec<String>>,
    inspect_read_only: bool,
}

impl MockDecisionGate {
    fn new(inspect_read_only: bool) -> Self {
        Self {
            inspected: Mutex::new(Vec::new()),
            inspect_read_only,
        }
    }

    fn inspected(&self) -> Vec<String> {
        self.inspected.lock().unwrap().clone()
    }
}

#[async_trait]
impl DecisionGate for MockDecisionGate {
    fn inspects_read_only(&self) -> bool {
        self.inspect_read_only
    }

    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok("mock-policy-hash".into())
    }

    async fn evaluate(&self, req: GateRequest) -> Result<GateVerdict, GateError> {
        let wire_name = req.wire_name.clone().unwrap_or_default();
        self.inspected.lock().unwrap().push(wire_name.clone());
        match wire_name.as_str() {
            "read" => Ok(GateVerdict::Allow {
                policy_hash: "mock-policy-hash".into(),
            }),
            "write" => Ok(GateVerdict::Suspend(mock_escalation("write"))),
            "bash" => Ok(GateVerdict::Deny {
                reason: "bash denied by mock gate".into(),
            }),
            _ => Ok(GateVerdict::Allow {
                policy_hash: "mock-policy-hash".into(),
            }),
        }
    }

    async fn verify_resume(
        &self,
        _pending: &PendingDecisionProjection,
        _outcome: &DecisionOutcome,
        _current_policy_hash: &str,
        _now_ms: i64,
        _budget_remaining: bool,
    ) -> Result<ResumeVerification, GateError> {
        Ok(ResumeVerification::Denied {
            reason: "mock gate does not resume".into(),
        })
    }
}

struct AllowRecordingGate {
    inspected: Mutex<Vec<String>>,
}

impl AllowRecordingGate {
    fn new() -> Self {
        Self {
            inspected: Mutex::new(Vec::new()),
        }
    }

    fn inspected(&self) -> Vec<String> {
        self.inspected.lock().unwrap().clone()
    }
}

#[async_trait]
impl DecisionGate for AllowRecordingGate {
    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok("allow-policy-hash".into())
    }

    async fn evaluate(&self, req: GateRequest) -> Result<GateVerdict, GateError> {
        self.inspected
            .lock()
            .unwrap()
            .push(req.wire_name.unwrap_or_default());
        Ok(GateVerdict::Allow {
            policy_hash: "allow-policy-hash".into(),
        })
    }

    async fn verify_resume(
        &self,
        _pending: &PendingDecisionProjection,
        _outcome: &DecisionOutcome,
        _current_policy_hash: &str,
        _now_ms: i64,
        _budget_remaining: bool,
    ) -> Result<ResumeVerification, GateError> {
        Ok(ResumeVerification::Denied {
            reason: "allow gate does not resume".into(),
        })
    }
}

struct StopProvider;

#[async_trait]
impl ModelProvider for StopProvider {
    fn provider_id(&self) -> &str {
        "mock-stop"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        Ok(LlmResponse {
            model_id: req.fingerprint.model_id,
            assistant_text: "done".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        })
    }
}

struct NeedsDecisionDriver;

#[async_trait]
impl ExecDriver for NeedsDecisionDriver {
    async fn resolve_project_root(
        &self,
        _thread_id: &ThreadId,
        project_root: &Path,
    ) -> Result<PathBuf, ExecDriverError> {
        Ok(project_root.to_path_buf())
    }

    async fn commit_workspace(
        &self,
        _req: WorkspaceCommitRequest,
    ) -> Result<WorkspaceCommitOutcome, ExecDriverError> {
        Ok(WorkspaceCommitOutcome::NoOp)
    }

    async fn execute(
        &self,
        _req: ExecRequest,
        _delta_tx: mpsc::Sender<EphemeralExecDelta>,
        _cancel: CancellationToken,
    ) -> Result<ExecOutcome, ExecDriverError> {
        Ok(ExecOutcome::NeedsDecision(mock_escalation("exec")))
    }

    async fn inspect(&self, _id: &IdempotencyKey) -> Result<ExecInspectState, ExecDriverError> {
        Ok(ExecInspectState::Unknown)
    }

    async fn apply_grant(&self, _grant: DecisionGrant) -> Result<(), ExecDriverError> {
        Ok(())
    }

    async fn open_spill_stream(
        &self,
        _spill: &OutputSpill,
    ) -> Result<ByteChunkStream, ExecDriverError> {
        Err(ExecDriverError::Backend(
            "needs-decision driver has no spills".into(),
        ))
    }
}

struct MockMcpState {
    tools: Vec<McpBridgeToolSpec>,
    statuses: Vec<McpServerStatus>,
    generation: u64,
}

struct MockMcpBridge {
    state: Mutex<MockMcpState>,
    active: AtomicUsize,
    max_active: AtomicUsize,
    barrier: Barrier,
}

impl MockMcpBridge {
    fn new(tools: Vec<McpBridgeToolSpec>, statuses: Vec<McpServerStatus>) -> Self {
        Self {
            state: Mutex::new(MockMcpState {
                tools,
                statuses,
                generation: 1,
            }),
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
            barrier: Barrier::new(3),
        }
    }

    fn reconnect_with(&self, tools: Vec<McpBridgeToolSpec>, statuses: Vec<McpServerStatus>) {
        let mut state = self.state.lock().unwrap();
        state.tools = tools;
        state.statuses = statuses;
        state.generation += 1;
    }
}

#[async_trait]
impl McpHostBridge for MockMcpBridge {
    fn statuses(&self) -> Vec<McpServerStatus> {
        self.state.lock().unwrap().statuses.clone()
    }

    fn next_context_delta(
        &self,
        _last_injected_rev: u64,
        _last_injected_hash: Option<&str>,
        _user_input: &str,
    ) -> Option<serde_json::Value> {
        None
    }

    fn ready_tool_catalog(&self) -> Vec<McpBridgeToolSpec> {
        self.state.lock().unwrap().tools.clone()
    }

    async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, McpBridgeError> {
        if server_id == "secure" && tool_name == "locked" {
            return Err(McpBridgeError {
                code: "AUTH_REQUIRED".into(),
                server_id: server_id.into(),
                message: "authentication required".into(),
                status_code: Some(401),
                resource_metadata_url: Some("https://example.invalid/.well-known".into()),
                rpc_code: None,
            });
        }
        if server_id == "echo" && tool_name == "fan" {
            let generation = self.state.lock().unwrap().generation;
            let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(current, Ordering::SeqCst);
            let _ = tokio::time::timeout(Duration::from_secs(2), self.barrier.wait()).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            return Ok(json!({ "echo": arguments, "generation": generation }));
        }
        if server_id == "echo" && tool_name == "ping" {
            let generation = self.state.lock().unwrap().generation;
            return Ok(json!({ "echo": arguments, "generation": generation }));
        }
        if server_id == "blob" && tool_name == "big" {
            return Ok(json!({ "blob": "z".repeat(600 * 1024) }));
        }
        Err(McpBridgeError {
            code: "UNKNOWN_TOOL".into(),
            server_id: server_id.into(),
            message: format!("unknown tool `{server_id}.{tool_name}`"),
            status_code: None,
            resource_metadata_url: None,
            rpc_code: Some(-32601),
        })
    }
}

fn echo_ping_spec() -> McpBridgeToolSpec {
    McpBridgeToolSpec {
        server_id: "echo".into(),
        tool_name: "ping".into(),
        description: "Echo the provided payload.".into(),
        input_schema: json!({
            "type": "object",
            "properties": { "value": { "type": "integer" } }
        }),
    }
}

fn echo_fan_spec() -> McpBridgeToolSpec {
    McpBridgeToolSpec {
        server_id: "echo".into(),
        tool_name: "fan".into(),
        description: "Concurrent fan-out probe.".into(),
        input_schema: json!({
            "type": "object",
            "properties": { "value": { "type": "integer" } }
        }),
    }
}

fn locked_spec() -> McpBridgeToolSpec {
    McpBridgeToolSpec {
        server_id: "secure".into(),
        tool_name: "locked".into(),
        description: "Tool requiring auth.".into(),
        input_schema: json!({ "type": "object" }),
    }
}

fn blob_big_spec() -> McpBridgeToolSpec {
    McpBridgeToolSpec {
        server_id: "blob".into(),
        tool_name: "big".into(),
        description: "Return a payload larger than 512 KiB.".into(),
        input_schema: json!({ "type": "object" }),
    }
}

fn mcp_status(server_id: &str, phase: McpServerPhase, tool_count: usize) -> McpServerStatus {
    McpServerStatus {
        server_id: server_id.into(),
        phase,
        tool_count,
        generation: 1,
        last_error: None,
    }
}

fn mock_mcp_bridge() -> Arc<MockMcpBridge> {
    Arc::new(MockMcpBridge::new(
        vec![echo_ping_spec(), echo_fan_spec(), locked_spec()],
        vec![
            mcp_status("echo", McpServerPhase::Ready, 2),
            mcp_status("secure", McpServerPhase::Ready, 1),
            mcp_status("auth", McpServerPhase::NeedsAuth, 0),
            mcp_status("ghost", McpServerPhase::Connecting, 0),
        ],
    ))
}

struct ConflictOnceStore {
    inner: Arc<SqliteStorage>,
    conflict_pending: AtomicBool,
    conflicts: AtomicUsize,
    appends: AtomicUsize,
}

#[async_trait]
impl FactStore for ConflictOnceStore {
    async fn append(&self, cmd: AppendFactCommand) -> Result<AppendReceipt, StorageError> {
        let is_audit = matches!(
            &cmd.payload,
            Fact::ExtensionFact {
                namespace,
                ext_type,
                ..
            } if namespace == "codemode" && ext_type == "execution_audit"
        );
        if is_audit && self.conflict_pending.swap(false, Ordering::SeqCst) {
            self.conflicts.fetch_add(1, Ordering::SeqCst);
            return Err(StorageError::ConcurrencyConflict {
                thread_id: cmd.thread_id.clone(),
                expected: cmd.expected_thread_seq,
                actual: cmd.expected_thread_seq + 1,
            });
        }
        let result = self.inner.append(cmd).await;
        if is_audit && result.is_ok() {
            self.appends.fetch_add(1, Ordering::SeqCst);
        }
        result
    }

    async fn append_batch(
        &self,
        cmds: Vec<AppendFactCommand>,
    ) -> Result<Vec<AppendReceipt>, StorageError> {
        self.inner.append_batch(cmds).await
    }

    async fn read_from_global_seq(
        &self,
        after_global_seq: u64,
        limit: usize,
    ) -> Result<Vec<StoredFact>, StorageError> {
        self.inner
            .read_from_global_seq(after_global_seq, limit)
            .await
    }

    async fn read_thread_facts(
        &self,
        thread_id: &ThreadId,
        after_thread_seq: u64,
        limit: usize,
    ) -> Result<Vec<StoredFact>, StorageError> {
        self.inner
            .read_thread_facts(thread_id, after_thread_seq, limit)
            .await
    }

    async fn get_thread(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<ThreadProjection>, StorageError> {
        self.inner.get_thread(thread_id).await
    }

    async fn list_threads(
        &self,
        filter: ThreadFilter,
    ) -> Result<Vec<ThreadProjection>, StorageError> {
        self.inner.list_threads(filter).await
    }

    async fn get_active_epoch(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<ContextEpochProjection>, StorageError> {
        self.inner.get_active_epoch(thread_id).await
    }

    async fn get_pending_decision(
        &self,
        token: &DecisionToken,
    ) -> Result<Option<PendingDecisionProjection>, StorageError> {
        self.inner.get_pending_decision(token).await
    }

    async fn list_pending_decisions(
        &self,
        thread_id: Option<&ThreadId>,
    ) -> Result<Vec<PendingDecisionProjection>, StorageError> {
        self.inner.list_pending_decisions(thread_id).await
    }

    async fn find_unclosed_tool_calls(
        &self,
        thread_id: Option<&ThreadId>,
    ) -> Result<Vec<UnclosedToolCall>, StorageError> {
        self.inner.find_unclosed_tool_calls(thread_id).await
    }

    async fn list_expired_decisions(
        &self,
        now_ms: i64,
    ) -> Result<Vec<PendingDecisionProjection>, StorageError> {
        self.inner.list_expired_decisions(now_ms).await
    }

    async fn get_projector_checkpoint(&self, projector_name: &str) -> Result<u64, StorageError> {
        self.inner.get_projector_checkpoint(projector_name).await
    }

    async fn advance_projector_checkpoint(
        &self,
        projector_name: &str,
        last_global_seq: u64,
    ) -> Result<(), StorageError> {
        self.inner
            .advance_projector_checkpoint(projector_name, last_global_seq)
            .await
    }

    async fn upsert_fts_entry(
        &self,
        thread_id: &ThreadId,
        fact_id: &FactId,
        global_seq: u64,
        source_kind: &str,
        text: &str,
    ) -> Result<(), StorageError> {
        self.inner
            .upsert_fts_entry(thread_id, fact_id, global_seq, source_kind, text)
            .await
    }

    async fn search_fts(&self, query: &FtsQuery) -> Result<Vec<FtsHit>, StorageError> {
        self.inner.search_fts(query).await
    }
}

fn sample_audit_entry() -> NestedCallAuditEntry {
    NestedCallAuditEntry {
        namespace: "tools".into(),
        target: "read".into(),
        tool: Some("read".into()),
        server_id: None,
        side_effect: Some(SideEffectClass::ReadOnly),
        outcome: "ok".into(),
        error_code: None,
        duration_ms: 3,
        output_bytes: Some(16),
        cas_ref: None,
    }
}

fn tool_manifest_hash(snapshot: &ToolManifestSnapshot) -> String {
    blake3::hash(&canonical_json_bytes(snapshot))
        .to_hex()
        .to_string()
}

#[tokio::test]
async fn t2_process_group_cancel_via_tools_bash_reaps_descendants() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let cfg = isolated_runtime_config(dir.path().join("data"));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let thread_id = ThreadId::from("th_t2_proc");
    let _thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let run_code = runtime
        .engine()
        .resolve_tool_for(&thread_id, "run_code")
        .expect("run_code resolved");
    let cancel = CancellationToken::new();
    let ctx = runtime_tool_ctx_with_cancel(&runtime, &thread_id, &project, cancel.clone());
    let script = r#"
        return await tools.bash({
            command: "sh -c 'sleep 60 & echo $! > child.pid; echo ready > ready.txt; wait'",
            timeout_ms: 60000
        });
    "#;
    let runner = tokio::spawn(async move {
        run_code
            .execute(ctx, json!({ "code": script }))
            .await
            .expect("run_code tool result")
    });
    let child_pid_path = project.join("child.pid");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if child_pid_path.is_file() && project.join("ready.txt").is_file() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("bash must start child process before cancellation");
    let child_pid: u32 = fs::read_to_string(&child_pid_path)
        .unwrap()
        .trim()
        .parse()
        .expect("child pid");
    assert!(
        Path::new(&format!("/proc/{child_pid}")).exists(),
        "background child must be alive before cancel"
    );
    cancel.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(5), runner)
        .await
        .expect("run_code must finish promptly after cancel")
        .expect("run_code task join");
    match outcome {
        ToolExecOutput::Aborted { reason, .. } => {
            assert_eq!(reason, AbortReason::Cancelled);
        }
        other => panic!("expected Aborted(Cancelled), got {other:?}"),
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while Path::new(&format!("/proc/{child_pid}")).exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("descendant process must be reaped after cancel");
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn t6_nested_decision_gate_deny_suspend_and_audit() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("note.txt"), "hello\n").unwrap();
    let gate = Arc::new(MockDecisionGate::new(true));
    let mut cfg = isolated_runtime_config(dir.path().join("data"));
    cfg.extensions.decision_gate = Some(gate.clone() as Arc<dyn DecisionGate>);
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let thread_id = ThreadId::from("th_t6_gate");
    let _thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let script = r#"
        const out = {};
        try {
            const r = await tools.read({ path: 'note.txt' });
            out.read = r.content;
        } catch (e) {
            out.readErr = e && e.code ? e.code : String(e);
        }
        try {
            await tools.write({ path: 'blocked.txt', content: 'x' });
            out.writeCalled = true;
        } catch (e) {
            out.write = {
                code: e.code,
                tool: e.tool,
                side_effect: e.side_effect,
                reason: e.reason,
                hint: e.hint
            };
        }
        try {
            await tools.bash({ command: 'true' });
            out.bashCalled = true;
        } catch (e) {
            out.bash = { code: e.code, tool: e.tool, reason: e.reason };
        }
        return out;
    "#;
    let (is_error, envelope, _output) =
        run_code_envelope(&runtime, &thread_id, &project, script).await;
    assert!(!is_error, "caught nested errors must not fail the script");
    let result = &envelope["result"];
    assert_eq!(result["read"], "hello\n");
    assert_eq!(result["write"]["code"], "DECISION_REQUIRED");
    assert_eq!(result["write"]["tool"], "write");
    assert_eq!(result["write"]["side_effect"], "project_write");
    assert!(
        result["write"]["hint"]
            .as_str()
            .is_some_and(|hint| hint.contains("top-level"))
    );
    assert_eq!(result["bash"]["code"], "PERMISSION_DENIED");
    assert_eq!(result["bash"]["tool"], "bash");
    assert_eq!(result["bash"]["reason"], "bash denied by mock gate");
    assert!(!project.join("blocked.txt").exists());
    let pending = runtime
        .engine()
        .store()
        .list_pending_decisions(Some(&thread_id))
        .await
        .unwrap();
    assert!(
        pending.is_empty(),
        "nested suspension must never write pending decisions"
    );
    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&thread_id, 0, 200)
        .await
        .unwrap();
    assert!(
        !facts
            .iter()
            .any(|fact| fact.fact_type == "decision.requested")
    );
    let audit = facts
        .iter()
        .find(|fact| {
            fact.fact_type == "extension.fact"
                && fact.payload_json["namespace"] == "codemode"
                && fact.payload_json["ext_type"] == "execution_audit"
        })
        .expect("codemode execution audit fact");
    let entries = audit.payload_json["data"]["entries"]
        .as_array()
        .expect("audit entries");
    assert!(
        entries
            .iter()
            .any(|entry| { entry["target"] == "read" && entry["outcome"] == "ok" })
    );
    assert!(entries.iter().any(|entry| {
        entry["target"] == "write"
            && entry["outcome"] == "decision_required"
            && entry["error_code"] == "DECISION_REQUIRED"
    }));
    assert!(entries.iter().any(|entry| {
        entry["target"] == "bash"
            && entry["outcome"] == "denied"
            && entry["error_code"] == "PERMISSION_DENIED"
    }));
    assert_eq!(envelope["_audit"]["committed"], true);
    let inspected = gate.inspected();
    assert!(inspected.iter().any(|name| name == "read"));
    assert!(inspected.iter().any(|name| name == "write"));
    assert!(inspected.iter().any(|name| name == "bash"));
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn t6_exec_driver_needs_decision_rejects_without_freezing() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let mut cfg = isolated_runtime_config(dir.path().join("data"));
    cfg.extensions.exec_driver = Some(Arc::new(NeedsDecisionDriver));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let thread_id = ThreadId::from("th_t6_driver");
    let _thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let bash_tool = runtime
        .engine()
        .resolve_tool_for(&thread_id, "bash")
        .expect("bash tool resolved");
    let direct_outcome = bash_tool
        .execute(
            runtime_tool_ctx(&runtime, &thread_id, &project),
            json!({ "command": "true" }),
        )
        .await
        .expect("direct bash execute");
    assert!(
        matches!(direct_outcome, ToolExecOutput::NeedsDecision(_)),
        "top-level bash must surface NeedsDecision, got {direct_outcome:?}"
    );
    let script = r#"
        try {
            await tools.bash({ command: 'true' });
            return { called: true };
        } catch (e) {
            return { code: e.code, message: e.message };
        }
    "#;
    let (is_error, envelope, _) = run_code_envelope(&runtime, &thread_id, &project, script).await;
    assert!(!is_error);
    assert_eq!(envelope["result"]["code"], "DECISION_REQUIRED");
    let pending = runtime
        .engine()
        .store()
        .list_pending_decisions(Some(&thread_id))
        .await
        .unwrap();
    assert!(pending.is_empty());
    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&thread_id, 0, 200)
        .await
        .unwrap();
    assert!(
        !facts
            .iter()
            .any(|fact| fact.fact_type == "decision.requested")
    );
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn t6_occ_audit_conflict_retries_once_and_commits() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let storage = Arc::new(SqliteStorage::open(&data_dir).unwrap());
    let store = Arc::new(ConflictOnceStore {
        inner: Arc::clone(&storage),
        conflict_pending: AtomicBool::new(true),
        conflicts: AtomicUsize::new(0),
        appends: AtomicUsize::new(0),
    });
    let cas: Arc<dyn CasStore> = storage.clone();
    let snapshots: Arc<dyn SnapshotDriver> = Arc::new(DefaultSnapshotDriver::new(
        storage.clone(),
        storage.paths().tmp_dir.clone(),
    ));
    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: cas.clone(),
        snapshots,
        exec_driver: None,
        decision_gate: None,
        provider: Arc::new(StopProvider),
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(1_700_000_000_000))),
        default_config: test_config(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 128,
        retry_base_backoff: Duration::from_millis(1),
    });
    let thread = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_t6_occ")),
            session_id: None,
            project_root: project,
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let entries = vec![sample_audit_entry()];
    let outcome = commit_execution_audit(&engine, &thread.thread_id, &cas, &entries, 42).await;
    assert!(outcome.committed);
    assert!(outcome.conflict_retried);
    assert_eq!(store.conflicts.load(Ordering::SeqCst), 1);
    assert_eq!(store.appends.load(Ordering::SeqCst), 1);
    let facts = engine
        .store()
        .read_thread_facts(&thread.thread_id, 0, 200)
        .await
        .unwrap();
    assert!(facts.iter().any(|fact| {
        fact.fact_type == "extension.fact"
            && fact.payload_json["namespace"] == "codemode"
            && fact.payload_json["ext_type"] == "execution_audit"
            && fact.payload_json["data"]["entries"]
                .as_array()
                .is_some_and(|items| items.len() == 1)
    }));
}

#[tokio::test]
async fn t7_nested_call_limit_and_no_self_recursion() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("note.txt"), "limit test\n").unwrap();
    let cfg = isolated_runtime_config(dir.path().join("data"));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let thread_id = ThreadId::from("th_t7_limit");
    let _thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let script = r#"
        let ok = 0;
        for (let i = 0; i < 65; i += 1) {
            try {
                await tools.read({ path: 'note.txt' });
                ok += 1;
            } catch (e) {
                return {
                    ok,
                    code: e.code,
                    runCodeType: typeof tools.run_code,
                };
            }
        }
        return { ok, code: null, runCodeType: typeof tools.run_code };
    "#;
    let (is_error, envelope, _) = run_code_envelope(&runtime, &thread_id, &project, script).await;
    assert!(!is_error);
    assert_eq!(envelope["result"]["ok"], 64);
    assert_eq!(envelope["result"]["code"], "MAX_NESTED_CALLS_EXCEEDED");
    assert_eq!(envelope["result"]["runCodeType"], "undefined");
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn t8_nested_mcp_gate_readiness_and_concurrency() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let gate = Arc::new(AllowRecordingGate::new());
    let mcp = mock_mcp_bridge();
    let mut cfg = isolated_runtime_config(dir.path().join("data"));
    cfg.extensions.decision_gate = Some(gate.clone() as Arc<dyn DecisionGate>);
    let mcp_dyn: Arc<dyn McpHostBridge> = mcp.clone();
    cfg.extensions.mcp_bridge = Some(mcp_dyn);
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let thread_id = ThreadId::from("th_t8_mcp");
    let _thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let script = r#"
        const out = {};
        try {
            const r = await mcp.echo.ping({ value: 1 });
            out.ping = r.echo.value;
        } catch (e) {
            out.pingErr = e && e.code ? e.code : String(e);
        }
        const concurrent = await Promise.all([
            mcp.echo.fan({ value: 1 }),
            mcp.echo.fan({ value: 2 }),
            mcp.echo.fan({ value: 3 }),
        ]);
        out.values = concurrent.map((item) => item.echo.value);
        try {
            await mcp.call({ server: 'auth', tool: 'login', arguments: {} });
        } catch (e) {
            out.auth = e.code;
        }
        try {
            await mcp.call({ server: 'ghost', tool: 'use', arguments: {} });
        } catch (e) {
            out.ghost = e.code;
        }
        try {
            await mcp.secure.locked({});
        } catch (e) {
            out.locked = e.code;
        }
        const listed = await mcp.list({});
        out.listCount = listed.tools.length;
        const dts = await mcp.describe('echo');
        out.dtsHasPing = typeof dts === 'string' && dts.includes('ping');
        try {
            await mcp.call({ server: 'echo', tool: 'ping', arguments: { via: 'call' } });
            out.callOk = true;
        } catch (e) {
            out.callErr = e.code || String(e);
        }
        const positional = await mcp.call('echo', 'ping', { via: 'positional' });
        out.positionalVia = positional.echo.via;
        return out;
    "#;
    let (is_error, envelope, _) = run_code_envelope(&runtime, &thread_id, &project, script).await;
    assert!(!is_error);
    let result = &envelope["result"];
    assert_eq!(result["ping"], 1);
    assert_eq!(result["values"], json!([1, 2, 3]));
    assert_eq!(result["auth"], "AUTH_REQUIRED");
    assert_eq!(result["ghost"], "TOOL_NOT_READY");
    assert_eq!(result["locked"], "AUTH_REQUIRED");
    assert_eq!(result["listCount"], 3);
    assert_eq!(result["dtsHasPing"], true);
    assert_eq!(result["callOk"], true);
    assert_eq!(result["positionalVia"], "positional");
    assert!(
        mcp.max_active.load(Ordering::SeqCst) >= 3,
        "Promise.all mcp calls must run concurrently"
    );
    let inspected = gate.inspected();
    assert!(inspected.iter().any(|name| name == "mcp.echo.ping"));
    assert!(inspected.iter().any(|name| name == "mcp.echo.fan"));
    assert!(inspected.iter().any(|name| name == "mcp.list"));
    assert!(inspected.iter().any(|name| name == "mcp.describe"));
    assert!(inspected.iter().any(|name| name == "mcp.secure.locked"));
    runtime.shutdown().await.unwrap();
}

struct BigResultTool {
    descriptor: ToolDescriptor,
}

impl BigResultTool {
    fn new() -> Self {
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "test.big".into(),
                wire_name: "big".into(),
                version: "1.0.0".into(),
                schema_digest: "big-digest".into(),
                description: "Return a one MiB inline payload.".into(),
                json_schema: json!({ "type": "object" }),
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
            },
        }
    }
}

#[async_trait]
impl Tool for BigResultTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        _ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::Inline {
                text: "y".repeat(1024 * 1024),
            },
            exit_code: Some(0),
        })
    }
}

struct CasResultTool {
    descriptor: ToolDescriptor,
}

impl CasResultTool {
    fn new() -> Self {
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "test.cas80".into(),
                wire_name: "cas80".into(),
                version: "1.0.0".into(),
                schema_digest: "cas80-digest".into(),
                description: "Return an 80 KiB CAS-backed JSON payload.".into(),
                json_schema: json!({ "type": "object" }),
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
            },
        }
    }
}

#[async_trait]
impl Tool for CasResultTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let payload = json!({
            "marker": "cas80",
            "payload": "q".repeat(80 * 1024),
        });
        let text =
            serde_json::to_string(&payload).map_err(|err| ToolError::Execution(err.to_string()))?;
        let cas_ref = ctx
            .cas
            .put_bytes(text.as_bytes(), "application/json")
            .await
            .map_err(|err| ToolError::Execution(err.to_string()))?;
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::Cas(cas_ref),
            exit_code: Some(0),
        })
    }
}

#[tokio::test]
async fn t9_cas_guards_for_result_and_child_output() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let mut cfg = isolated_runtime_config(dir.path().join("data"));
    let mcp = Arc::new(MockMcpBridge::new(
        vec![blob_big_spec()],
        vec![mcp_status("blob", McpServerPhase::Ready, 1)],
    ));
    let mcp_dyn: Arc<dyn McpHostBridge> = mcp.clone();
    cfg.extensions.mcp_bridge = Some(mcp_dyn);
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let thread_id = ThreadId::from("th_t9_cas");
    let _thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let (is_error, envelope, output) = run_code_envelope(
        &runtime,
        &thread_id,
        &project,
        "return 'x'.repeat(128 * 1024);",
    )
    .await;
    assert!(!is_error);
    assert_eq!(envelope["result"].as_str().map(str::len), Some(128 * 1024));
    let PayloadOrCas::Cas(cas_ref) = output else {
        panic!("128 KiB run_code result must spill to CAS, got {output:?}");
    };
    assert!(cas_ref.byte_len > CAS_INLINE_THRESHOLD_BYTES as u64);
    let bytes = runtime
        .engine()
        .cas()
        .get_bytes(&cas_ref.blake3)
        .await
        .unwrap()
        .expect("result cas object");
    let spilled: serde_json::Value = serde_json::from_slice(&bytes).expect("result cas json");
    assert_eq!(spilled["result"].as_str().map(str::len), Some(128 * 1024));

    runtime
        .register_tool(
            PluginMountDescriptor {
                plugin_id: "test.big".into(),
                version: "1.0.0".into(),
                kind: PluginCapabilityKind::Tool,
                control_plane: ControlPlane::AgentTogglable,
                default_enabled: true,
                description: "big".into(),
            },
            Arc::new(BigResultTool::new()),
        )
        .unwrap();
    runtime
        .register_tool(
            PluginMountDescriptor {
                plugin_id: "test.cas80".into(),
                version: "1.0.0".into(),
                kind: PluginCapabilityKind::Tool,
                control_plane: ControlPlane::AgentTogglable,
                default_enabled: true,
                description: "cas80".into(),
            },
            Arc::new(CasResultTool::new()),
        )
        .unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let script = r#"
        const r = await tools.big({});
        const cas80 = await tools.cas80({});
        return {
            truncated: r.truncated,
            previewLen: r.preview.length,
            blake3Len: r.__cas_ref.blake3.length,
            byteLen: r.__cas_ref.byte_len,
            casMarker: cas80.marker,
            casPayloadLen: cas80.payload.length
        };
    "#;
    let (is_error, envelope, _) = run_code_envelope(&runtime, &thread_id, &project, script).await;
    assert!(!is_error);
    let result = &envelope["result"];
    assert_eq!(result["truncated"], true);
    assert!(result["previewLen"].as_u64().unwrap() > 0);
    assert_eq!(result["blake3Len"], 64);
    assert_eq!(result["byteLen"], 1024 * 1024);
    assert_eq!(result["casMarker"], "cas80");
    assert_eq!(result["casPayloadLen"], 80 * 1024);

    let script = r#"
        const r = await mcp.blob.big({});
        return {
            truncated: r.truncated,
            previewLen: r.preview.length,
            blake3: r.__cas_ref.blake3,
            byteLen: r.__cas_ref.byte_len,
            hasBlob: typeof r.blob
        };
    "#;
    let (is_error, envelope, _) = run_code_envelope(&runtime, &thread_id, &project, script).await;
    assert!(!is_error);
    let result = &envelope["result"];
    assert_eq!(result["truncated"], true);
    assert!(result["previewLen"].as_u64().unwrap() > 0);
    assert_eq!(result["hasBlob"], "undefined");
    let cas_hash = result["blake3"].as_str().expect("mcp cas blake3");
    assert_eq!(cas_hash.len(), 64);
    let byte_len = result["byteLen"].as_u64().expect("mcp cas byte len");
    assert!(byte_len > 512 * 1024);
    let bytes = runtime
        .engine()
        .cas()
        .get_bytes(cas_hash)
        .await
        .unwrap()
        .expect("mcp cas object");
    assert_eq!(bytes.len() as u64, byte_len);
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn t10_js_tools_profile_switch_and_epoch_manifest() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("note.txt"), "alpha beta\n").unwrap();
    fs::write(project.join("other.txt"), "hello\n").unwrap();
    fs::write(project.join("src/lib.rs"), "pub fn target() {}\n").unwrap();
    let mut cfg = isolated_runtime_config(dir.path().join("data"));
    cfg.extensions.provider = Some(Arc::new(StopProvider));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let thread_id = ThreadId::from("th_t10_epoch");
    let config_default = harness_config("t10-default");
    runtime.set_thread_config(&thread_id, config_default.clone());
    let profile_default = configured_profile_tools(&config_default).unwrap();
    let resolved_default = runtime
        .plugin_mount()
        .resolve_tools_for(&thread_id, &project, &profile_default)
        .unwrap();
    let resolved_names: Vec<String> = resolved_default
        .iter()
        .map(|tool| tool.descriptor().wire_name.clone())
        .collect();
    for expected in ["read", "write", "edit", "glob", "grep", "bash", "run_code"] {
        assert!(
            resolved_names.iter().any(|name| name == expected),
            "default profile must resolve `{expected}`"
        );
    }
    runtime
        .engine()
        .set_thread_tools(&thread_id, resolved_default);
    let _thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let initial_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();

    let (is_error, read) = execute_tool_value(
        &runtime,
        &thread_id,
        &project,
        "read",
        json!({ "path": "note.txt" }),
    )
    .await;
    assert!(!is_error);
    assert_eq!(read["content"], "alpha beta\n");
    let (is_error, written) = execute_tool_value(
        &runtime,
        &thread_id,
        &project,
        "write",
        json!({ "path": "created.txt", "content": "created\n" }),
    )
    .await;
    assert!(!is_error);
    assert_eq!(written["bytes_written"], 8);
    let (is_error, edited) = execute_tool_value(
        &runtime,
        &thread_id,
        &project,
        "edit",
        json!({ "path": "note.txt", "old_text": "beta", "new_text": "gamma" }),
    )
    .await;
    assert!(!is_error, "edit failed: {edited}");
    assert_eq!(edited["changed"], true);
    assert_eq!(
        fs::read_to_string(project.join("note.txt")).unwrap(),
        "alpha gamma\n"
    );
    let (is_error, globbed) = execute_tool_value(
        &runtime,
        &thread_id,
        &project,
        "glob",
        json!({ "pattern": "**/*.txt" }),
    )
    .await;
    assert!(!is_error);
    let matches: Vec<&str> = globbed["matches"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    assert!(matches.contains(&"note.txt"));
    assert!(matches.contains(&"created.txt"));
    let (is_error, grepped) = execute_tool_value(
        &runtime,
        &thread_id,
        &project,
        "grep",
        json!({ "pattern": "gamma", "path": "." }),
    )
    .await;
    assert!(!is_error);
    assert!(
        grepped["matches"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["path"] == "note.txt"))
    );
    let (is_error, bashed) = execute_tool_value(
        &runtime,
        &thread_id,
        &project,
        "bash",
        json!({ "command": "printf ok" }),
    )
    .await;
    assert!(!is_error);
    assert_eq!(bashed["output"], "ok");
    assert_eq!(bashed["exit_code"], 0);

    let override_dir = project.join(".xylitol/tools/xylitol.builtin.read/1.0.0");
    fs::create_dir_all(&override_dir).unwrap();
    fs::write(
        override_dir.join("manifest.json"),
        r#"{
            "schema_version": 1,
            "plugin_id": "xylitol.builtin.read",
            "wire_name": "read",
            "version": "1.0.0",
            "variant": "default",
            "description": "本地覆写读取工具。",
            "json_schema": {
                "type": "object",
                "required": ["path"],
                "properties": { "path": { "type": "string" } }
            },
            "side_effect": "read_only",
            "idempotent_hint": true,
            "control_plane": "human_only",
            "limits": { "timeout_ms": 15000, "heap_mb": 16 }
        }"#,
    )
    .unwrap();
    fs::write(
        override_dir.join("entry.js"),
        "return { custom: true, path: args.path };",
    )
    .unwrap();
    runtime.reload_js_tools(&project).unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let (is_error, overridden) = execute_tool_value(
        &runtime,
        &thread_id,
        &project,
        "read",
        json!({ "path": "note.txt" }),
    )
    .await;
    assert!(!is_error);
    assert_eq!(overridden["custom"], true);
    assert_eq!(overridden["path"], "note.txt");

    let config_guided = guided_edit_config();
    runtime.set_thread_config(&thread_id, config_guided.clone());
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config_guided, runtime.engine())
        .await
        .unwrap();
    let edit_descriptor = runtime
        .engine()
        .resolve_tool_for(&thread_id, "edit")
        .expect("edit resolved")
        .descriptor()
        .clone();
    assert_eq!(edit_descriptor.plugin_id, "xylitol.builtin.edit.guided");
    assert_eq!(edit_descriptor.version, "1.0.0");
    assert_eq!(edit_descriptor.wire_name, "edit");

    let dispatcher = HostDispatcher::new(Arc::clone(&runtime));
    let frame = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "req_t10_turn_1".into(),
            request: HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: "rotate epoch".into(),
                attachments: vec![],
                source: "test".into(),
                idempotency_key: None,
            },
        })
        .await;
    assert!(matches!(frame, HostFrame::Response { ok: true, .. }));
    runtime.engine().wait_turn_idle(&thread_id).await;
    let rotated_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rotated_epoch.epoch_index, initial_epoch.epoch_index + 1);
    assert_ne!(
        rotated_epoch.manifest.tool_manifest_hash,
        initial_epoch.manifest.tool_manifest_hash
    );
    let frame = dispatcher
        .handle_rpc(HostRequestEnvelope {
            request_id: "req_t10_turn_2".into(),
            request: HostRequest::SubmitInput {
                thread_id: thread_id.clone(),
                content: "same manifest".into(),
                attachments: vec![],
                source: "test".into(),
                idempotency_key: None,
            },
        })
        .await;
    assert!(matches!(frame, HostFrame::Response { ok: true, .. }));
    runtime.engine().wait_turn_idle(&thread_id).await;
    let stable_epoch = runtime
        .engine()
        .store()
        .get_active_epoch(&thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stable_epoch.epoch_id, rotated_epoch.epoch_id);
    assert_eq!(
        stable_epoch.manifest.tool_manifest_hash,
        rotated_epoch.manifest.tool_manifest_hash
    );
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn t11_dts_determinism_and_antiexplosion() {
    let mut enum_values: Vec<serde_json::Value> = (0..12)
        .map(|index| serde_json::Value::String(format!("e{index:02}")))
        .collect();
    enum_values.push(json!("never-shown"));
    let deep_schema = json!({
        "type": "object",
        "required": ["l1", "mode"],
        "properties": {
            "mode": { "type": "string", "enum": enum_values },
            "l1": {
                "type": "object",
                "properties": {
                    "l2": {
                        "type": "object",
                        "properties": {
                            "l3": {
                                "type": "object",
                                "properties": {
                                    "l4": {
                                        "type": "object",
                                        "properties": {
                                            "l5": {
                                                "type": "object",
                                                "properties": { "deep_leaf": { "type": "string" } }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    });
    let long_description = "d".repeat(200);
    let alpha = ToolDescriptor {
        plugin_id: "test.alpha".into(),
        wire_name: "alpha".into(),
        version: "1.0.0".into(),
        schema_digest: "alpha-digest".into(),
        description: long_description.clone(),
        json_schema: deep_schema.clone(),
        side_effect: SideEffectClass::ReadOnly,
        idempotent_hint: true,
    };
    let beta = ToolDescriptor {
        plugin_id: "test.beta".into(),
        wire_name: "beta".into(),
        version: "1.0.0".into(),
        schema_digest: "beta-digest".into(),
        description: "Beta tool".into(),
        json_schema: json!({
            "type": "object",
            "properties": { "value": { "type": "integer" } }
        }),
        side_effect: SideEffectClass::ProjectWrite,
        idempotent_hint: false,
    };
    let forward = generate_tools_dts(&[alpha.clone(), beta.clone()]);
    let reverse = generate_tools_dts(&[beta.clone(), alpha.clone()]);
    assert_eq!(forward.as_bytes(), reverse.as_bytes());
    assert!(forward.len() <= DTS_STATIC_BUDGET_BYTES);
    assert!(forward.contains("list(): Promise<"));
    assert!(forward.contains("describe(server: string): Promise<string>"));
    assert!(forward.contains("call(server: string, tool: string"));
    assert!(!forward.contains(&long_description));
    assert!(forward.contains('…'));
    assert!(forward.contains("/* +5 more */"));
    assert!(!forward.contains("e08"));
    assert!(forward.contains("Record<string, unknown>"));
    assert!(!forward.contains("deep_leaf"));

    let many: Vec<ToolDescriptor> = (0..200)
        .map(|index| ToolDescriptor {
            plugin_id: format!("test.tool{index}"),
            wire_name: format!("tool_{index}"),
            version: "1.0.0".into(),
            schema_digest: format!("digest-{index}"),
            description: format!("tool {index} description"),
            json_schema: deep_schema.clone(),
            side_effect: SideEffectClass::ReadOnly,
            idempotent_hint: true,
        })
        .collect();
    let budgeted = generate_tools_dts(&many);
    assert!(budgeted.len() <= DTS_STATIC_BUDGET_BYTES);
    assert!(budgeted.contains("omitted"));
    assert_eq!(
        budgeted,
        generate_tools_dts(&many.iter().rev().cloned().collect::<Vec<_>>())
    );

    let specs = vec![
        McpBridgeToolSpec {
            server_id: "zeta".into(),
            tool_name: "run".into(),
            description: long_description.clone(),
            input_schema: deep_schema.clone(),
        },
        McpBridgeToolSpec {
            server_id: "alpha".into(),
            tool_name: "ping".into(),
            description: "Ping".into(),
            input_schema: json!({ "type": "object" }),
        },
    ];
    let mcp_forward = generate_mcp_dts(&specs);
    let mcp_reverse = generate_mcp_dts(&specs.iter().rev().cloned().collect::<Vec<_>>());
    assert_eq!(mcp_forward.as_bytes(), mcp_reverse.as_bytes());
    assert!(mcp_forward.len() <= DTS_STATIC_BUDGET_BYTES);
    assert!(mcp_forward.find("alpha").unwrap() < mcp_forward.find("zeta").unwrap());
    assert!(!mcp_forward.contains(&long_description));
    assert_eq!(DEFAULT_INLINE_MCP_DTS_MAX_TOOLS, 0);
}

#[tokio::test]
async fn t11_mcp_reconnect_does_not_mutate_run_code_description() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let mcp = Arc::new(MockMcpBridge::new(
        vec![],
        vec![mcp_status("dynamic", McpServerPhase::Connecting, 0)],
    ));
    let mut cfg = isolated_runtime_config(dir.path().join("data"));
    let mcp_dyn: Arc<dyn McpHostBridge> = mcp.clone();
    cfg.extensions.mcp_bridge = Some(mcp_dyn);
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let initial_description = runtime
        .plugin_mount()
        .catalog()
        .into_iter()
        .find(|descriptor| descriptor.plugin_id == "xylitol.builtin.run_code")
        .expect("run_code catalog entry")
        .description;
    assert!(initial_description.contains("declare const tools"));
    assert!(initial_description.contains("declare const mcp"));
    assert!(!initial_description.contains("dynamic_tool"));

    mcp.reconnect_with(
        vec![McpBridgeToolSpec {
            server_id: "dynamic".into(),
            tool_name: "dynamic_tool".into(),
            description: "A dynamically connected tool.".into(),
            input_schema: json!({ "type": "object" }),
        }],
        vec![mcp_status("dynamic", McpServerPhase::Ready, 1)],
    );
    let thread_id = ThreadId::from("th_t11_desc");
    let _thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let config = runtime.engine().effective_config(&thread_id);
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
    let after = runtime
        .engine()
        .resolve_tool_for(&thread_id, "run_code")
        .expect("run_code resolved")
        .descriptor()
        .description
        .clone();
    assert_eq!(initial_description, after);
    assert!(!after.contains("dynamic_tool"));
    mcp.reconnect_with(
        vec![McpBridgeToolSpec {
            server_id: "dynamic".into(),
            tool_name: "other_tool".into(),
            description: "After reconnect.".into(),
            input_schema: json!({ "type": "object" }),
        }],
        vec![mcp_status("dynamic", McpServerPhase::Ready, 1)],
    );
    let again = runtime
        .engine()
        .resolve_tool_for(&thread_id, "run_code")
        .expect("run_code resolved")
        .descriptor()
        .description
        .clone();
    assert_eq!(initial_description, again);
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn t12_plugin_mount_and_per_thread_js_tool_isolation() {
    let dir = TempDir::new().unwrap();
    let project_a = dir.path().join("proj-a");
    let project_b = dir.path().join("proj-b");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();
    fs::write(project_a.join("a.txt"), "alpha\n").unwrap();
    fs::write(project_b.join("b.txt"), "beta\n").unwrap();
    let cfg = isolated_runtime_config(dir.path().join("data"));
    let runtime = Arc::new(HostRuntime::boot(cfg).await.expect("boot host"));
    let thread_a = ThreadId::from("th_t12_a");
    let thread_b = ThreadId::from("th_t12_b");
    let thread_a_proj = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_a.clone()),
            session_id: None,
            project_root: project_a.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let thread_b_proj = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_b.clone()),
            session_id: None,
            project_root: project_b.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let config_a_default = harness_config("t12-a");
    let config_b = harness_config("t12-b");
    runtime.set_thread_config(&thread_a, config_a_default.clone());
    runtime.set_thread_config(&thread_b, config_b.clone());
    for (thread, config) in [
        (&thread_a_proj, &config_a_default),
        (&thread_b_proj, &config_b),
    ] {
        runtime
            .plugin_mount()
            .sync_turn_boundary(thread, config, runtime.engine())
            .await
            .unwrap();
    }
    let b_snapshot_before = runtime.engine().build_tool_manifest_for(&thread_b);
    let b_hash_before = tool_manifest_hash(&b_snapshot_before);
    let a_hash_before = tool_manifest_hash(&runtime.engine().build_tool_manifest_for(&thread_a));

    let list_tool = PluginListTool::new(Arc::clone(runtime.plugin_mount()));
    let default_listed = list_tool
        .execute(runtime_tool_ctx(&runtime, &thread_a, &project_a), json!({}))
        .await
        .unwrap();
    let ToolExecOutput::Completed { output, .. } = default_listed else {
        panic!("expected plugin_list completed output");
    };
    let default_snapshot: serde_json::Value =
        serde_json::from_str(output.text_or_preview()).expect("plugin_list json");
    let guided_default_state = default_snapshot["effective"]
        .as_array()
        .unwrap()
        .iter()
        .find(|state| state["plugin_id"] == "xylitol.builtin.edit.guided")
        .expect("edit.guided effective state");
    assert_eq!(guided_default_state["enabled"], false);

    let mount_tool = PluginMountTool::new(Arc::clone(runtime.plugin_mount()));
    let mounted = mount_tool
        .execute(
            runtime_tool_ctx(&runtime, &thread_a, &project_a),
            json!({
                "plugin_id": "xylitol.builtin.edit.guided",
                "action": "enable",
                "scope": "thread"
            }),
        )
        .await
        .unwrap();
    assert!(matches!(
        mounted,
        ToolExecOutput::Completed {
            is_error: false,
            ..
        }
    ));
    assert_eq!(runtime.plugin_mount().pending_directive_count(&thread_a), 1);
    assert_eq!(
        runtime
            .engine()
            .resolve_tool_for(&thread_a, "edit")
            .expect("thread A edit")
            .descriptor()
            .plugin_id,
        "xylitol.builtin.edit"
    );
    let thread_a_fresh = runtime
        .engine()
        .store()
        .get_thread(&thread_a)
        .await
        .unwrap()
        .unwrap();
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread_a_fresh, &config_a_default, runtime.engine())
        .await
        .unwrap();
    let edit_a = runtime
        .engine()
        .resolve_tool_for(&thread_a, "edit")
        .expect("thread A edit")
        .descriptor()
        .plugin_id
        .clone();
    let edit_b = runtime
        .engine()
        .resolve_tool_for(&thread_b, "edit")
        .expect("thread B edit")
        .descriptor()
        .plugin_id
        .clone();
    assert_eq!(edit_a, "xylitol.builtin.edit.guided");
    assert_eq!(edit_b, "xylitol.builtin.edit");
    assert!(runtime.plugin_mount().is_plugin_enabled(
        &thread_a,
        &project_a,
        "xylitol.builtin.edit.guided",
        PluginCapabilityKind::Tool,
    ));
    assert!(!runtime.plugin_mount().is_plugin_enabled(
        &thread_b,
        &project_b,
        "xylitol.builtin.edit.guided",
        PluginCapabilityKind::Tool,
    ));
    let b_snapshot_after = runtime.engine().build_tool_manifest_for(&thread_b);
    assert_eq!(b_snapshot_before, b_snapshot_after);
    assert_eq!(b_hash_before, tool_manifest_hash(&b_snapshot_after));
    let a_hash_after = tool_manifest_hash(&runtime.engine().build_tool_manifest_for(&thread_a));
    assert_ne!(a_hash_before, a_hash_after);

    let script_a = r#"
        const r = await tools.edit({ path: 'a.txt', old_text: 'alpha', new_text: 'omega' });
        return r;
    "#;
    let script_b = r#"
        const r = await tools.edit({ path: 'b.txt', old_text: 'beta', new_text: 'omega' });
        return r;
    "#;
    let (is_error_a, envelope_a, _) =
        run_code_envelope(&runtime, &thread_a, &project_a, script_a).await;
    let (is_error_b, envelope_b, _) =
        run_code_envelope(&runtime, &thread_b, &project_b, script_b).await;
    assert!(!is_error_a, "thread A run_code failed: {envelope_a}");
    assert!(!is_error_b, "thread B run_code failed: {envelope_b}");
    assert_eq!(envelope_a["result"]["guided"], true);
    assert!(
        envelope_b["result"].get("guided").is_none(),
        "thread B must keep the default edit variant"
    );
    assert_eq!(
        fs::read_to_string(project_a.join("a.txt")).unwrap(),
        "omega\n"
    );
    assert_eq!(
        fs::read_to_string(project_b.join("b.txt")).unwrap(),
        "omega\n"
    );

    let listed = list_tool
        .execute(runtime_tool_ctx(&runtime, &thread_a, &project_a), json!({}))
        .await
        .unwrap();
    let ToolExecOutput::Completed { output, .. } = listed else {
        panic!("expected plugin_list completed output");
    };
    let snapshot: serde_json::Value =
        serde_json::from_str(output.text_or_preview()).expect("plugin_list json");
    let catalog_ids: Vec<&str> = snapshot["catalog"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|descriptor| descriptor["plugin_id"].as_str())
        .collect();
    for plugin_id in [
        "xylitol.builtin.read",
        "xylitol.builtin.write",
        "xylitol.builtin.edit",
        "xylitol.builtin.edit.guided",
        "xylitol.builtin.glob",
        "xylitol.builtin.grep",
        "xylitol.builtin.bash",
        "xylitol.builtin.run_code",
    ] {
        assert!(
            catalog_ids.contains(&plugin_id),
            "plugin_list catalog must expose `{plugin_id}`"
        );
    }
    assert!(snapshot["effective"].as_array().is_some_and(|states| {
        states.iter().any(|state| {
            state["plugin_id"] == "xylitol.builtin.edit.guided" && state["enabled"] == true
        })
    }));
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn reload_js_tools_preserves_boot_tool_precedence() {
    let data = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let mut cfg = HostConfig::new(data.path().to_path_buf());
    cfg.extensions.js_tools = Some(Arc::new(JsToolRegistry::new()));
    cfg.extensions
        .tools
        .push(Arc::new(xylitol_host::shell_tool::ShellTool::new()));
    let runtime = HostRuntime::boot(cfg).await.unwrap();

    let thread_id = ThreadId::from("thr_reload_precedence");
    let thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(thread_id.clone()),
            session_id: None,
            project_root: project.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    runtime.reload_js_tools(project.path()).unwrap();
    let config = harness_config("reload-precedence");
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config, runtime.engine())
        .await
        .unwrap();
    let bash = runtime
        .engine()
        .resolve_tool_for(&thread_id, "bash")
        .expect("bash tool present");
    assert_eq!(bash.descriptor().plugin_id, "xylitol.builtin.shell");
    runtime.shutdown().await.unwrap();
}

#[test]
fn js_tool_descriptors_prefer_default_variant_over_lexicographically_smaller_variant() {
    let project = TempDir::new().unwrap();
    let custom_dir = project
        .path()
        .join(".xylitol")
        .join("tools")
        .join("aaa.custom.edit")
        .join("1.0.0");
    fs::create_dir_all(&custom_dir).unwrap();
    fs::write(
        custom_dir.join("manifest.json"),
        serde_json::to_string_pretty(&json!({
            "schema_version": 1,
            "plugin_id": "aaa.custom.edit",
            "wire_name": "edit",
            "version": "1.0.0",
            "variant": "custom",
            "description": "lexicographically smaller non-default variant",
            "json_schema": { "type": "object", "properties": {} },
            "side_effect": "project_write",
            "idempotent_hint": false,
            "control_plane": "agent_togglable",
            "limits": { "timeout_ms": 5000, "heap_mb": 16 }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(custom_dir.join("entry.js"), "return { ok: true };").unwrap();

    let registry = JsToolRegistry::new();
    registry.reload_local(Some(project.path())).unwrap();
    let edit_descriptor = registry
        .descriptors()
        .into_iter()
        .find(|descriptor| descriptor.wire_name == "edit")
        .expect("edit descriptor");
    assert_eq!(edit_descriptor.plugin_id, "xylitol.builtin.edit");
}
