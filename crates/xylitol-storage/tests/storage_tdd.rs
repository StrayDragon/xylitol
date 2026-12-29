//! `xylitol-storage` TDD 集成测试：OCC 并发、外键与不可变约束、64 KiB CAS/GC、FTS5 8192 截断、Git 影子快照与因果失效。

use futures_util::stream;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use xylitol_sdk::*;
use xylitol_storage::{DefaultSnapshotDriver, FtsCatchUpProjector, SqliteStorage};

fn cmd_for(
    thread_id: &str,
    expected_seq: u64,
    fact_id: &str,
    corr: &str,
    idemp: Option<&str>,
    payload: Fact,
) -> AppendFactCommand {
    AppendFactCommand {
        thread_id: ThreadId::from(thread_id),
        expected_thread_seq: expected_seq,
        fact_id: FactId::from(fact_id),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from(corr),
        idempotency_key: idemp.map(IdempotencyKey::from),
        created_at_ms: 1_700_000_000_000,
        payload,
    }
}

#[tokio::test]
async fn thread_created_fk_order_idempotency_and_occ_rejection() {
    let dir = TempDir::new().expect("tempdir");
    let project_dir = dir.path().join("project");
    fs::create_dir_all(&project_dir).expect("mkdir project");
    let store = SqliteStorage::open(dir.path().join("store")).expect("open store");

    let create_cmd = cmd_for(
        "th_1",
        0,
        "f_1",
        "corr_1",
        Some("idem_create"),
        Fact::ThreadCreated {
            project_root: project_dir.clone(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            session_id: Some(SessionId::from("sess_1")),
            title: Some("demo".into()),
        },
    );
    let r1 = store
        .append(create_cmd.clone())
        .await
        .expect("create thread");
    assert!(!r1.was_duplicate);
    assert_eq!(r1.envelope.thread_seq, 1);

    // ~keep 同一幂等键重放必须短路，返回同一条记录且不推进序号。
    let r1_dup = store.append(create_cmd).await.expect("duplicate idemp");
    assert!(r1_dup.was_duplicate);
    assert_eq!(r1_dup.envelope.global_seq, r1.envelope.global_seq);

    let r2 = store
        .append(cmd_for(
            "th_1",
            1,
            "f_2",
            "corr_1",
            None,
            Fact::TurnStarted {
                initial_checkpoint_id: None,
            },
        ))
        .await
        .expect("append seq 2");
    assert_eq!(r2.envelope.thread_seq, 2);

    // ~keep 过期 expected_thread_seq 并发提交必须被存储层 OCC 硬拒绝。
    let conflict = store
        .append(cmd_for(
            "th_1",
            1,
            "f_3",
            "corr_2",
            None,
            Fact::TurnStarted {
                initial_checkpoint_id: None,
            },
        ))
        .await;
    assert!(matches!(
        conflict,
        Err(StorageError::ConcurrencyConflict {
            expected: 1,
            actual: 2,
            ..
        })
    ));
}

#[tokio::test]
async fn cas_64kib_threshold_stream_and_crash_orphan_mark_and_sweep_gc() {
    let dir = TempDir::new().expect("tempdir");
    let store = SqliteStorage::open(dir.path().join("store")).expect("open store");

    let small = vec![b'x'; CAS_INLINE_THRESHOLD_BYTES];
    let small_ref = store
        .put_bytes(&small, "text/plain")
        .await
        .expect("put small");
    assert_eq!(
        store
            .get_bytes(&small_ref.blake3)
            .await
            .expect("get small")
            .unwrap(),
        small
    );

    let large = vec![b'y'; CAS_INLINE_THRESHOLD_BYTES + 1234];
    let chunks = vec![Ok(large[..40_000].to_vec()), Ok(large[40_000..].to_vec())];
    let large_ref = store
        .put_stream(Box::pin(stream::iter(chunks)), "text/plain")
        .await
        .expect("put stream large");
    assert_eq!(large_ref.byte_len, large.len() as u64);
    assert_eq!(
        store
            .get_bytes(&large_ref.blake3)
            .await
            .expect("get large")
            .unwrap(),
        large
    );

    // ~keep 模拟场景 2：rename 落盘后、DB 事务提交前崩溃遗留的孤儿 .zst 与 .part 文件。
    let orphan_hash = "f".repeat(64);
    let orphan_dir = store.paths().blobs_dir.join("ff");
    fs::create_dir_all(&orphan_dir).expect("mkdir orphan");
    let orphan_blob = orphan_dir.join(format!("{orphan_hash}.zst"));
    fs::write(&orphan_blob, b"orphan-zst-bytes").expect("write orphan blob");
    let orphan_tmp = store.paths().tmp_dir.join("crashed.zst.part");
    fs::write(&orphan_tmp, b"partial-tmp").expect("write orphan tmp");

    // ~keep 把 small_ref 绑定到一条持久事实，large_ref 保持未引用（模拟提交失败）。
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).expect("mkdir proj");
    store
        .append(cmd_for(
            "th_gc",
            0,
            "f_gc_1",
            "c_gc",
            None,
            Fact::ThreadCreated {
                project_root: proj,
                worktree_path: None,
                parent_thread_id: None,
                fork_at_seq: None,
                session_id: None,
                title: None,
            },
        ))
        .await
        .expect("create thread");
    store
        .append(cmd_for(
            "th_gc",
            1,
            "f_gc_2",
            "c_gc",
            None,
            Fact::UserInputAccepted {
                content: PayloadOrCas::Cas(small_ref.clone()),
                attachments: vec![],
                source: "test".into(),
            },
        ))
        .await
        .expect("reference small_ref");

    // ~keep 在线宽限期（10 分钟）内，新建对象与刚落盘文件绝不被误删。
    let online_gc = store
        .mark_and_sweep_gc(Duration::from_secs(600))
        .await
        .expect("online gc");
    assert_eq!(online_gc.deleted_db_rows, 0);
    assert!(store.exists(&large_ref.blake3).await.expect("exists"));
    assert!(orphan_blob.exists());

    // ~keep 离线静态 GC（grace_period = 0）精准回收未引用行与崩溃残留文件，保留可达对象。
    let offline_gc = store
        .mark_and_sweep_gc(Duration::ZERO)
        .await
        .expect("offline gc");
    assert_eq!(offline_gc.deleted_db_rows, 1);
    assert!(offline_gc.deleted_disk_files >= 2);
    assert_eq!(offline_gc.deleted_orphan_tmp_files, 1);
    assert!(store.exists(&small_ref.blake3).await.expect("small kept"));
    assert!(!store.exists(&large_ref.blake3).await.expect("large swept"));
    assert!(!orphan_blob.exists());
    assert!(!orphan_tmp.exists());
}

#[tokio::test]
async fn context_epoch_rollup_causal_invalidation_and_fts_truncation() {
    let dir = TempDir::new().expect("tempdir");
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).expect("mkdir proj");
    let store = Arc::new(SqliteStorage::open(dir.path().join("store")).expect("open store"));

    let cfg_ref = store
        .put_bytes(b"{}", "application/json")
        .await
        .expect("cfg");
    let tool_ref = store
        .put_bytes(b"{\"tools\":[]}", "application/json")
        .await
        .expect("tools");

    store
        .append(cmd_for(
            "th_e",
            0,
            "f_e1",
            "c_e",
            None,
            Fact::ThreadCreated {
                project_root: proj,
                worktree_path: None,
                parent_thread_id: None,
                fork_at_seq: None,
                session_id: None,
                title: None,
            },
        ))
        .await
        .expect("create thread");

    let rollup = EpochRollup {
        goal: "verify rewind invalidation".into(),
        verifications: vec![VerificationEvidence {
            id: "v_cargo_test".into(),
            command_or_source: "cargo test".into(),
            summary: "all green".into(),
            fact_id: FactId::from("f_e1"),
            checkpoint_id: Some(CheckpointId::from("ckpt_2")),
            status: VerificationStatus::Valid,
            recorded_at_ms: 1_700_000_000_000,
        }],
        ..Default::default()
    };

    store
        .append(cmd_for(
            "th_e",
            1,
            "f_e2",
            "c_e",
            None,
            Fact::ContextEpochOpened {
                epoch_id: EpochId::from("ep_1"),
                epoch_index: 1,
                model_id: "test-model".into(),
                manifest: EpochManifest {
                    harness_config_hash: cfg_ref.blake3.clone(),
                    tool_manifest_hash: tool_ref.blake3.clone(),
                },
                start_seq: 1,
                handoff_cas_ref: None,
                rollup,
                open_reason: EpochOpenReason::Initial,
            },
        ))
        .await
        .expect("open epoch");

    store
        .append(cmd_for(
            "th_e",
            2,
            "f_e3",
            "c_e",
            None,
            Fact::ProjectRewound {
                from_checkpoint_id: CheckpointId::from("ckpt_2"),
                to_checkpoint_id: CheckpointId::from("ckpt_1"),
                scope: RewindScope::FullProject,
                invalidated_verification_ids: vec!["v_cargo_test".into()],
                diff_summary: ProjectDiffSummary::default(),
            },
        ))
        .await
        .expect("rewind fact");

    let active = store
        .get_active_epoch(&ThreadId::from("th_e"))
        .await
        .expect("get epoch")
        .expect("active epoch");
    assert!(matches!(
        active.rollup.verifications[0].status,
        VerificationStatus::Invalidated { .. }
    ));

    // ~keep FTS5 写入前硬截断至 8,192 字符：前部关键词可命中，超过 8,192 字符的尾部词必须被截掉。
    let long_text = format!("alpha_token {} omega_tail_token", "中".repeat(9_000));
    store
        .append(cmd_for(
            "th_e",
            3,
            "f_e4",
            "c_e",
            None,
            Fact::UserInputAccepted {
                content: PayloadOrCas::Inline { text: long_text },
                attachments: vec![],
                source: "test".into(),
            },
        ))
        .await
        .expect("append user input");

    let projector = FtsCatchUpProjector::new(store.clone());
    let indexed = projector.catch_up_once().await.expect("fts catch up");
    assert_eq!(indexed, 4);

    let alpha_hits = store
        .search_fts(&FtsQuery {
            thread_id: Some(ThreadId::from("th_e")),
            query: "alpha_token".into(),
            limit: 10,
        })
        .await
        .expect("search alpha");
    assert_eq!(alpha_hits.len(), 1);

    let omega_hits = store
        .search_fts(&FtsQuery {
            thread_id: Some(ThreadId::from("th_e")),
            query: "omega_tail_token".into(),
            limit: 10,
        })
        .await
        .expect("search omega");
    assert!(omega_hits.is_empty());
}

fn zero_meter() -> ResourceMeter {
    ResourceMeter {
        total_input_tokens: 0,
        total_output_tokens: 0,
        total_cached_tokens: 0,
        total_cost_micros: 0,
        active_context_tokens_est: 0,
        context_window_limit: None,
        elapsed_ms: 0,
        remaining_cost_micros: None,
        remaining_tokens: None,
    }
}

#[tokio::test]
async fn budget_exhausted_thread_resets_to_idle_on_epoch_compact_and_open() {
    let dir = TempDir::new().expect("tempdir");
    let proj = dir.path().join("proj");
    fs::create_dir_all(&proj).expect("mkdir proj");
    let store = SqliteStorage::open(dir.path().join("store")).expect("open store");

    // ~keep 熔断态线程收到压缩纪元事实后必须复位为 idle 且清零连续失败，避免 /compact 后死锁。
    store
        .append(cmd_for(
            "th_compact",
            0,
            "f_c1",
            "c_c",
            None,
            Fact::ThreadCreated {
                project_root: proj.clone(),
                worktree_path: None,
                parent_thread_id: None,
                fork_at_seq: None,
                session_id: None,
                title: None,
            },
        ))
        .await
        .expect("create th_compact");
    store
        .append(cmd_for(
            "th_compact",
            1,
            "f_c2",
            "c_c",
            None,
            Fact::TurnStarted {
                initial_checkpoint_id: None,
            },
        ))
        .await
        .expect("turn started th_compact");
    store
        .append(cmd_for(
            "th_compact",
            2,
            "f_c3",
            "c_c",
            None,
            Fact::ToolCallCompleted {
                tool_call_id: ToolCallId::from("tc_c"),
                wire_name: "bash".into(),
                is_error: true,
                output: PayloadOrCas::try_inline("boom").expect("inline"),
                exit_code: Some(1),
                duration_ms: 1,
                recovered: false,
            },
        ))
        .await
        .expect("failed tool th_compact");
    store
        .append(cmd_for(
            "th_compact",
            3,
            "f_c4",
            "c_c",
            None,
            Fact::BudgetExhausted {
                reason: FuseTripReason::TokenBudgetExceeded,
                meter: zero_meter(),
            },
        ))
        .await
        .expect("budget exhausted th_compact");
    let exhausted = store
        .get_thread(&ThreadId::from("th_compact"))
        .await
        .expect("get thread")
        .expect("thread exists");
    assert_eq!(exhausted.status, ThreadStatus::BudgetExhausted);
    assert_eq!(exhausted.consecutive_failures, 1);
    store
        .append(cmd_for(
            "th_compact",
            4,
            "f_c5",
            "c_c",
            None,
            Fact::ContextEpochCompacted {
                closed_epoch_id: EpochId::from("ep_closed"),
                end_seq: 4,
                strategy: CompactionStrategy::SummaryAndRehydrate,
                handoff_cas_ref: CasRef {
                    blake3: "0".repeat(64),
                    byte_len: 0,
                    preview: String::new(),
                    content_type: "text/markdown".into(),
                    truncated: false,
                },
                tokens_before: 10,
                tokens_after: 2,
            },
        ))
        .await
        .expect("compact epoch");
    let reset = store
        .get_thread(&ThreadId::from("th_compact"))
        .await
        .expect("get thread")
        .expect("thread exists");
    assert_eq!(reset.status, ThreadStatus::Idle);
    assert_eq!(reset.consecutive_failures, 0);

    store
        .append(cmd_for(
            "th_open",
            0,
            "f_o1",
            "c_o",
            None,
            Fact::ThreadCreated {
                project_root: proj,
                worktree_path: None,
                parent_thread_id: None,
                fork_at_seq: None,
                session_id: None,
                title: None,
            },
        ))
        .await
        .expect("create th_open");
    store
        .append(cmd_for(
            "th_open",
            1,
            "f_o2",
            "c_o",
            None,
            Fact::TurnStarted {
                initial_checkpoint_id: None,
            },
        ))
        .await
        .expect("turn started th_open");
    store
        .append(cmd_for(
            "th_open",
            2,
            "f_o3",
            "c_o",
            None,
            Fact::ToolCallCompleted {
                tool_call_id: ToolCallId::from("tc_o"),
                wire_name: "bash".into(),
                is_error: true,
                output: PayloadOrCas::try_inline("boom").expect("inline"),
                exit_code: Some(1),
                duration_ms: 1,
                recovered: false,
            },
        ))
        .await
        .expect("failed tool th_open");
    store
        .append(cmd_for(
            "th_open",
            3,
            "f_o4",
            "c_o",
            None,
            Fact::BudgetExhausted {
                reason: FuseTripReason::TokenBudgetExceeded,
                meter: zero_meter(),
            },
        ))
        .await
        .expect("budget exhausted th_open");
    let cfg_ref = store
        .put_bytes(b"{}", "application/json")
        .await
        .expect("cfg ref");
    let tool_ref = store
        .put_bytes(b"{\"tools\":[]}", "application/json")
        .await
        .expect("tool ref");
    store
        .append(cmd_for(
            "th_open",
            4,
            "f_o5",
            "c_o",
            None,
            Fact::ContextEpochOpened {
                epoch_id: EpochId::from("ep_opened"),
                epoch_index: 1,
                model_id: "test-model".into(),
                manifest: EpochManifest {
                    harness_config_hash: cfg_ref.blake3.clone(),
                    tool_manifest_hash: tool_ref.blake3.clone(),
                },
                start_seq: 1,
                handoff_cas_ref: None,
                rollup: EpochRollup::default(),
                open_reason: EpochOpenReason::Initial,
            },
        ))
        .await
        .expect("open epoch");
    let opened = store
        .get_thread(&ThreadId::from("th_open"))
        .await
        .expect("get thread")
        .expect("thread exists");
    assert_eq!(opened.status, ThreadStatus::Idle);
    assert_eq!(opened.consecutive_failures, 0);
}

fn init_git_repo(path: &Path) {
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(path)
            .env("GIT_AUTHOR_NAME", "tester")
            .env("GIT_AUTHOR_EMAIL", "tester@local")
            .env("GIT_COMMITTER_NAME", "tester")
            .env("GIT_COMMITTER_EMAIL", "tester@local")
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-q"]);
    fs::write(path.join("a.txt"), "v1\n").expect("write a.txt");
    run(&["add", "a.txt"]);
    run(&["commit", "-q", "-m", "init"]);
}

#[tokio::test]
async fn git_shadow_snapshot_does_not_touch_user_staging_or_head_and_rewinds_cleanly() {
    let dir = TempDir::new().expect("tempdir");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");
    init_git_repo(&repo);

    // ~keep 模拟用户暂存区里已有未提交修改，验证影子快照绝不污染用户暂存区与 HEAD。
    fs::write(repo.join("staged.txt"), "user staged\n").expect("write staged");
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["add", "staged.txt"])
            .status()
            .expect("git add")
            .success()
    );
    let head_before = String::from_utf8_lossy(
        &Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("rev-parse")
            .stdout,
    )
    .trim()
    .to_owned();

    let store = Arc::new(SqliteStorage::open(dir.path().join("store")).expect("open store"));
    let driver = DefaultSnapshotDriver::new(store.clone(), store.paths().tmp_dir.clone());

    let snap1 = driver
        .capture(SnapshotCaptureRequest {
            thread_id: ThreadId::from("th_git"),
            effective_project_root: repo.clone(),
            thread_seq: 1,
            parent_anchor: None,
        })
        .await
        .expect("capture snap1");
    assert_eq!(snap1.backend, SnapshotBackend::GitShadowIndex);

    fs::write(repo.join("a.txt"), "v2 modified\n").expect("modify a");
    fs::write(repo.join("extra.txt"), "created later\n").expect("create extra");

    let snap2 = driver
        .capture(SnapshotCaptureRequest {
            thread_id: ThreadId::from("th_git"),
            effective_project_root: repo.clone(),
            thread_seq: 2,
            parent_anchor: Some(snap1.clone()),
        })
        .await
        .expect("capture snap2");

    let diff = driver
        .diff_summary(&repo, &snap1, &snap2)
        .await
        .expect("diff summary");
    assert!(diff.modified.contains(&Path::new("a.txt").to_path_buf()));
    assert!(diff.added.contains(&Path::new("extra.txt").to_path_buf()));

    driver
        .rewind(SnapshotRewindRequest {
            thread_id: ThreadId::from("th_git"),
            effective_project_root: repo.clone(),
            target_anchor: snap1,
            scope: RewindScope::FullProject,
        })
        .await
        .expect("rewind to snap1");

    assert_eq!(
        fs::read_to_string(repo.join("a.txt")).expect("read a"),
        "v1\n"
    );
    assert!(!repo.join("extra.txt").exists());

    // ~keep 验证用户 HEAD 与暂存区原封不动。
    let head_after = String::from_utf8_lossy(
        &Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("rev-parse")
            .stdout,
    )
    .trim()
    .to_owned();
    assert_eq!(head_before, head_after);
    let cached = String::from_utf8_lossy(
        &Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["diff", "--cached", "--name-only"])
            .output()
            .expect("diff cached")
            .stdout,
    )
    .trim()
    .to_owned();
    assert_eq!(cached, "staged.txt");
}

#[tokio::test]
async fn non_git_directory_gracefully_falls_back_to_cas_manifest_snapshot() {
    let dir = TempDir::new().expect("tempdir");
    let plain_dir = dir.path().join("plain");
    fs::create_dir_all(&plain_dir).expect("mkdir plain");
    fs::write(plain_dir.join("hello.txt"), "initial").expect("write hello");

    let store = Arc::new(SqliteStorage::open(dir.path().join("store")).expect("open store"));
    let driver = DefaultSnapshotDriver::new(store.clone(), store.paths().tmp_dir.clone());

    let s1 = driver
        .capture(SnapshotCaptureRequest {
            thread_id: ThreadId::from("th_plain"),
            effective_project_root: plain_dir.clone(),
            thread_seq: 1,
            parent_anchor: None,
        })
        .await
        .expect("capture plain s1");
    assert_eq!(s1.backend, SnapshotBackend::CasManifest);

    fs::write(plain_dir.join("hello.txt"), "mutated").expect("mutate");
    fs::write(plain_dir.join("new.txt"), "extra").expect("extra");

    driver
        .rewind(SnapshotRewindRequest {
            thread_id: ThreadId::from("th_plain"),
            effective_project_root: plain_dir.clone(),
            target_anchor: s1,
            scope: RewindScope::FullProject,
        })
        .await
        .expect("rewind plain");

    assert_eq!(
        fs::read_to_string(plain_dir.join("hello.txt")).expect("read hello"),
        "initial"
    );
    assert!(!plain_dir.join("new.txt").exists());
}
