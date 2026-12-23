//! 宿主原语红队测试：路径越界、symlink 逃逸、影子根与文件漂移登记。

use async_trait::async_trait;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::{Barrier, Notify, mpsc};
use tokio_util::sync::CancellationToken;
use xylitol_core::{Clock, DirectLocalExecutor, ManualClock};
use xylitol_host::primitives::cas::{CasGetRequest, CasPutRequest};
use xylitol_host::primitives::exec::ExecArgs;
use xylitol_host::primitives::fs::{
    FsGlobRequest, FsListRequest, FsReadRequest, FsSearchRequest, FsStatRequest, FsWriteRequest,
};
use xylitol_host::*;
use xylitol_sdk::*;
use xylitol_storage::SqliteStorage;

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
