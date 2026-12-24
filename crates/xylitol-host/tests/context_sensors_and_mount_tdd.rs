//! Host 侧 `ContextSensor` 与 `PluginMount` 单元/组件测试（覆盖 U3–U8）。

use async_trait::async_trait;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::{Clock, CreateThreadRequest, ManualClock};
use xylitol_host::*;
use xylitol_providers::ProfileToolsConfig;
use xylitol_sdk::*;
use xylitol_storage::SqliteStorage;

fn test_thread(root: &Path) -> ThreadProjection {
    ThreadProjection {
        thread_id: ThreadId::from("th_sensor"),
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
        profile_name: "test".into(),
        model_id: "test-model".into(),
        context_mode: ContextEvolutionMode::Neutral,
        budget: BudgetPolicy::default(),
        hooks: vec![],
        extensions: BTreeMap::new(),
    }
}

fn test_cas(dir: &TempDir) -> Arc<dyn CasStore> {
    let data_dir = dir.path().join("cas-data");
    fs::create_dir_all(&data_dir).unwrap();
    let storage = SqliteStorage::open(data_dir).expect("open storage");
    Arc::new(storage)
}

fn test_clock(now_ms: i64) -> (Arc<ManualClock>, Arc<dyn Clock>) {
    let manual = Arc::new(ManualClock::new(now_ms));
    let clock: Arc<dyn Clock> = manual.clone();
    (manual, clock)
}

async fn sample_sensor(
    sensor: &dyn ContextSensor,
    thread: &ThreadProjection,
    root: &Path,
    facts: &[FactEnvelope],
    cas: &Arc<dyn CasStore>,
    clock: &Arc<dyn Clock>,
    config: &HarnessConfigSnapshot,
) -> Vec<ContextDeltaEnvelope> {
    sample_sensor_with_epoch(sensor, thread, root, None, facts, cas, clock, config).await
}

#[allow(clippy::too_many_arguments)]
async fn sample_sensor_with_epoch(
    sensor: &dyn ContextSensor,
    thread: &ThreadProjection,
    root: &Path,
    active_epoch: Option<&ContextEpochProjection>,
    facts: &[FactEnvelope],
    cas: &Arc<dyn CasStore>,
    clock: &Arc<dyn Clock>,
    config: &HarnessConfigSnapshot,
) -> Vec<ContextDeltaEnvelope> {
    let ctx = SensorContext {
        thread,
        active_epoch,
        effective_project_root: root,
        epoch_facts: facts,
        user_input: "test",
        cas,
        clock,
        config,
    };
    sensor.sample(&ctx).await.expect("sensor sample")
}

fn envelope_fact(seq: u64, ext_type: &str, envelope: &ContextDeltaEnvelope) -> FactEnvelope {
    FactEnvelope {
        global_seq: seq,
        thread_id: ThreadId::from("th_sensor"),
        thread_seq: seq,
        fact_id: FactId::from(format!("f_{seq}")),
        fact_type: "extension.fact".into(),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from("corr_test"),
        idempotency_key: None,
        created_at_ms: 1_000 + seq as i64,
        payload: Fact::ExtensionFact {
            namespace: "context.delta".into(),
            ext_type: ext_type.into(),
            critical: false,
            cas_refs: vec![],
            data: serde_json::to_value(envelope).unwrap(),
        },
    }
}

fn test_epoch(rollup: EpochRollup) -> ContextEpochProjection {
    ContextEpochProjection {
        epoch_id: EpochId::from("ep_sensor_test"),
        thread_id: ThreadId::from("th_sensor"),
        epoch_index: 2,
        model_id: "test-model".into(),
        manifest: EpochManifest {
            harness_config_hash: "a".repeat(64),
            tool_manifest_hash: "b".repeat(64),
        },
        handoff_cas_hash: None,
        rollup,
        start_seq: 10,
        end_seq: None,
        status: "active".into(),
        created_at_ms: 1_000,
        closed_at_ms: None,
    }
}

fn stat_ns(path: &Path) -> (i128, u64) {
    let meta = fs::metadata(path).unwrap();
    let mtime = meta
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i128;
    (mtime, meta.len())
}

fn set_mtime(path: &Path, secs: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

#[tokio::test]
async fn u3_file_drift_short_circuits_diffs_truncates_and_removes_deleted_file() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path().join("proj");
    fs::create_dir_all(root.join("src")).unwrap();
    let file = root.join("src/lib.rs");
    fs::write(&file, "line1\nline2\nline3\n").unwrap();
    let (mtime, len) = stat_ns(&file);
    let baseline_bytes = fs::read(&file).unwrap();
    let hash = blake3::hash(&baseline_bytes).to_hex().to_string();
    let baseline_ref = cas.put_bytes(&baseline_bytes, "text/plain").await.unwrap();
    let thread = test_thread(&root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let sensor = FileDriftSensor::new();
    sensor.record_touched_file(
        &thread.thread_id,
        PathBuf::from("src/lib.rs"),
        Some(baseline_ref),
        mtime,
        len,
        hash,
    );

    assert!(
        sample_sensor(&sensor, &thread, &root, &[], &cas, &clock, &config)
            .await
            .is_empty()
    );

    set_mtime(&file, 1_000_001);
    assert!(
        sample_sensor(&sensor, &thread, &root, &[], &cas, &clock, &config)
            .await
            .is_empty(),
        "touch with unchanged content must be filtered by blake3"
    );

    fs::write(&file, "line1\nline2 changed\nline3\n").unwrap();
    set_mtime(&file, 1_000_002);
    let first = sample_sensor(&sensor, &thread, &root, &[], &cas, &clock, &config).await;
    assert_eq!(first.len(), 1);
    let first_env = &first[0];
    assert_eq!(first_env.key, "file:src/lib.rs");
    assert_eq!(first_env.action, DeltaAction::Update);
    assert!(first_env.rendered_text.contains("--- a/src/lib.rs"));
    assert!(first_env.rendered_text.contains("+++ b/src/lib.rs"));
    assert!(first_env.rendered_text.contains("-line2"));
    assert!(first_env.rendered_text.contains("+line2 changed"));
    let previous = vec![envelope_fact(1, "file_drift", first_env)];

    fs::write(&file, "line1\nline2 changed\nline3\nline4\n").unwrap();
    set_mtime(&file, 1_000_003);
    let second = sample_sensor(&sensor, &thread, &root, &previous, &cas, &clock, &config).await;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].action, DeltaAction::Supersede);
    assert!(second[0].rendered_text.contains("+line4"));

    let previous = vec![
        previous[0].clone(),
        envelope_fact(2, "file_drift", &second[0]),
    ];
    fs::remove_file(&file).unwrap();
    let deleted = sample_sensor(&sensor, &thread, &root, &previous, &cas, &clock, &config).await;
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].action, DeltaAction::Remove);
    assert_eq!(
        deleted[0].rendered_text,
        "File 'src/lib.rs' was deleted externally."
    );

    let root2 = dir.path().join("proj2");
    fs::create_dir_all(&root2).unwrap();
    let big = root2.join("big.txt");
    fs::write(&big, "a\n").unwrap();
    let (mtime, len) = stat_ns(&big);
    let base = fs::read(&big).unwrap();
    let base_ref = cas.put_bytes(&base, "text/plain").await.unwrap();
    let sensor_small = FileDriftSensor::with_config(FileDriftConfig {
        max_diff_bytes: 64,
        ..FileDriftConfig::default()
    });
    let thread2 = test_thread(&root2);
    sensor_small.record_touched_file(
        &thread2.thread_id,
        PathBuf::from("big.txt"),
        Some(base_ref),
        mtime,
        len,
        blake3::hash(&base).to_hex().to_string(),
    );
    fs::write(&big, "changed\n".repeat(80)).unwrap();
    set_mtime(&big, 2_000_000);
    let truncated =
        sample_sensor(&sensor_small, &thread2, &root2, &[], &cas, &clock, &config).await;
    assert_eq!(truncated.len(), 1);
    assert!(
        truncated[0]
            .rendered_text
            .contains("diff truncated; re-read 'big.txt' if needed")
    );
    assert!(truncated[0].rendered_text.starts_with('+'));
}

#[tokio::test]
async fn u3_file_drift_scans_closed_tool_calls_and_enforces_turn_budget() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path().join("proj");
    fs::create_dir_all(root.join("src")).unwrap();
    let file = root.join("src/lib.rs");
    fs::write(&file, "one\n").unwrap();
    let thread = test_thread(&root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let facts = vec![
        FactEnvelope {
            global_seq: 1,
            thread_id: thread.thread_id.clone(),
            thread_seq: 1,
            fact_id: FactId::from("f_plan"),
            fact_type: "tool.call_planned".into(),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from("corr_test"),
            idempotency_key: None,
            created_at_ms: 1_000,
            payload: Fact::ToolCallPlanned {
                step_index: 0,
                tool_call_id: ToolCallId::from("tc_read"),
                wire_name: "read".into(),
                plugin_id: "builtin".into(),
                tool_version: "1.0.0".into(),
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
                arguments: PayloadOrCas::try_inline(r#"{"path":"src/lib.rs"}"#).unwrap(),
            },
        },
        FactEnvelope {
            global_seq: 2,
            thread_id: thread.thread_id.clone(),
            thread_seq: 2,
            fact_id: FactId::from("f_done"),
            fact_type: "tool.call_completed".into(),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from("corr_test"),
            idempotency_key: None,
            created_at_ms: 1_001,
            payload: Fact::ToolCallCompleted {
                tool_call_id: ToolCallId::from("tc_read"),
                wire_name: "read".into(),
                is_error: false,
                output: PayloadOrCas::try_inline("one\n").unwrap(),
                exit_code: Some(0),
                duration_ms: 1,
                recovered: false,
            },
        },
    ];
    let sensor = FileDriftSensor::new();
    assert!(
        sample_sensor(&sensor, &thread, &root, &facts, &cas, &clock, &config)
            .await
            .is_empty()
    );
    fs::write(&file, "two\n").unwrap();
    set_mtime(&file, 1_000_001);
    let envelopes = sample_sensor(&sensor, &thread, &root, &facts, &cas, &clock, &config).await;
    assert_eq!(envelopes.len(), 1);
    assert!(envelopes[0].rendered_text.contains("+two"));

    let budget_root = dir.path().join("budget");
    fs::create_dir_all(&budget_root).unwrap();
    let budget_sensor = FileDriftSensor::new();
    let budget_thread = test_thread(&budget_root);
    let mut baseline = Vec::new();
    for index in 0..8 {
        let name = format!("f{index}.txt");
        let path = budget_root.join(&name);
        fs::write(&path, "base\n").unwrap();
        let (mtime, len) = stat_ns(&path);
        let bytes = fs::read(&path).unwrap();
        let cas_ref = cas.put_bytes(&bytes, "text/plain").await.unwrap();
        baseline.push((
            name,
            cas_ref,
            mtime,
            len,
            blake3::hash(&bytes).to_hex().to_string(),
        ));
    }
    for (name, cas_ref, mtime, len, hash) in baseline {
        budget_sensor.record_touched_file(
            &budget_thread.thread_id,
            PathBuf::from(name),
            Some(cas_ref),
            mtime,
            len,
            hash,
        );
    }
    let new_content = (0..40)
        .map(|index| format!("line {index} {}", "x".repeat(30)))
        .collect::<Vec<_>>()
        .join("\n");
    for index in 0..8 {
        let path = budget_root.join(format!("f{index}.txt"));
        fs::write(&path, &new_content).unwrap();
        set_mtime(&path, 3_000_000 + index);
    }
    let budget_envelopes = sample_sensor(
        &budget_sensor,
        &budget_thread,
        &budget_root,
        &[],
        &cas,
        &clock,
        &config,
    )
    .await;
    let total_bytes: usize = budget_envelopes
        .iter()
        .map(|envelope| envelope.rendered_text.len())
        .sum();
    assert!(
        total_bytes <= 8 * 1024,
        "turn budget must cap total rendered bytes, got {total_bytes}"
    );
    assert!(
        budget_envelopes
            .iter()
            .any(|envelope| envelope.rendered_text.contains("turn budget")),
        "overflowing files must degrade to a one-line budget summary"
    );
}

#[tokio::test]
async fn u4_git_state_reads_loose_worktree_packed_and_detached_heads_without_fork() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let thread = test_thread(dir.path());
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let sensor = GitStateSensor::new();

    assert!(
        sample_sensor(&sensor, &thread, dir.path(), &[], &cas, &clock, &config)
            .await
            .is_empty()
    );

    let loose = dir.path().join("loose");
    fs::create_dir_all(loose.join(".git/refs/heads")).unwrap();
    fs::write(loose.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(loose.join(".git/refs/heads/main"), "1111111\n").unwrap();
    let loose_thread = test_thread(&loose);
    let first = sample_sensor(&sensor, &loose_thread, &loose, &[], &cas, &clock, &config).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].action, DeltaAction::Update);
    assert!(first[0].rendered_text.contains("branch 'main'"));
    assert!(first[0].rendered_text.contains("1111111"));
    let previous = vec![envelope_fact(1, "git_state", &first[0])];
    assert!(
        sample_sensor(
            &sensor,
            &loose_thread,
            &loose,
            &previous,
            &cas,
            &clock,
            &config,
        )
        .await
        .is_empty(),
        "unchanged branch/oid must stay silent"
    );
    fs::write(loose.join(".git/refs/heads/main"), "2222222\n").unwrap();
    let changed = sample_sensor(
        &sensor,
        &loose_thread,
        &loose,
        &previous,
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].action, DeltaAction::Supersede);
    assert!(changed[0].rendered_text.contains("2222222"));

    let worktree_main = dir.path().join("main");
    let git_dir = worktree_main.join(".git");
    fs::create_dir_all(git_dir.join("refs/heads")).unwrap();
    fs::create_dir_all(git_dir.join("worktrees/wt")).unwrap();
    fs::write(git_dir.join("worktrees/wt/HEAD"), "ref: refs/heads/wt\n").unwrap();
    fs::write(git_dir.join("worktrees/wt/commondir"), "../..\n").unwrap();
    fs::write(git_dir.join("refs/heads/wt"), "wt12345\n").unwrap();
    let worktree = dir.path().join("worktree");
    fs::create_dir_all(&worktree).unwrap();
    fs::write(
        worktree.join(".git"),
        format!("gitdir: {}\n", git_dir.join("worktrees/wt").display()),
    )
    .unwrap();
    let worktree_thread = test_thread(&worktree);
    let worktree_env = sample_sensor(
        &sensor,
        &worktree_thread,
        &worktree,
        &[],
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(worktree_env.len(), 1);
    assert!(worktree_env[0].rendered_text.contains("branch 'wt'"));
    assert!(worktree_env[0].rendered_text.contains("wt12345"));

    let packed = dir.path().join("packed");
    fs::create_dir_all(packed.join(".git")).unwrap();
    fs::write(packed.join(".git/HEAD"), "ref: refs/heads/packed\n").unwrap();
    fs::write(
        packed.join(".git/packed-refs"),
        "# pack-refs with: peeled fully-peeled sorted\n3333333 refs/heads/packed\n4444444 refs/tags/demo\n",
    )
    .unwrap();
    let packed_thread = test_thread(&packed);
    let packed_env =
        sample_sensor(&sensor, &packed_thread, &packed, &[], &cas, &clock, &config).await;
    assert_eq!(packed_env.len(), 1);
    assert!(packed_env[0].rendered_text.contains("branch 'packed'"));
    assert!(packed_env[0].rendered_text.contains("3333333"));

    let detached = dir.path().join("detached");
    fs::create_dir_all(detached.join(".git")).unwrap();
    fs::write(detached.join(".git/HEAD"), "5555555\n").unwrap();
    let detached_thread = test_thread(&detached);
    let detached_env = sample_sensor(
        &sensor,
        &detached_thread,
        &detached,
        &[],
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(detached_env.len(), 1);
    assert!(
        detached_env[0]
            .rendered_text
            .contains("detached at 5555555")
    );
}

#[tokio::test]
async fn u5_time_context_first_observation_quiet_threshold_and_midnight_supersede() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path();
    let thread = test_thread(root);
    let config = test_config();
    let base = 1_704_067_200_000i64;
    let (manual, clock) = test_clock(base + 10 * 3_600_000);
    let sensor = TimeContextSensor::new();

    let first = sample_sensor(&sensor, &thread, root, &[], &cas, &clock, &config).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].action, DeltaAction::Update);
    assert_eq!(first[0].key, "time:clock");
    assert!(first[0].rendered_text.contains("2024-01-01T10:00:00+00:00"));
    let previous = vec![envelope_fact(1, "time_context", &first[0])];

    manual.advance_ms(10 * 60_000);
    assert!(
        sample_sensor(&sensor, &thread, root, &previous, &cas, &clock, &config)
            .await
            .is_empty(),
        "same day under 15 minutes must stay silent"
    );
    manual.advance_ms(6 * 60_000);
    let later = sample_sensor(&sensor, &thread, root, &previous, &cas, &clock, &config).await;
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].action, DeltaAction::Supersede);
    assert!(later[0].rendered_text.contains("elapsed 16m"));

    let (midnight_manual, midnight_clock) = test_clock(base + 23 * 3_600_000 + 58 * 60_000);
    let night = sample_sensor(&sensor, &thread, root, &[], &cas, &midnight_clock, &config).await;
    assert_eq!(night.len(), 1);
    assert!(night[0].rendered_text.contains("2024-01-01T23:58:00+00:00"));
    let night_previous = vec![envelope_fact(2, "time_context", &night[0])];
    midnight_manual.advance_ms(5 * 60_000);
    let after_midnight = sample_sensor(
        &sensor,
        &thread,
        root,
        &night_previous,
        &cas,
        &midnight_clock,
        &config,
    )
    .await;
    assert_eq!(after_midnight.len(), 1);
    assert_eq!(after_midnight[0].action, DeltaAction::Supersede);
    assert!(
        after_midnight[0]
            .rendered_text
            .contains("2024-01-02T00:03:00+00:00")
    );
    assert!(after_midnight[0].rendered_text.contains("elapsed 5m"));

    let offset_sensor = TimeContextSensor::with_config(TimeContextConfig {
        min_elapsed_ms: 900_000,
        tz_offset_secs: 8 * 3600,
    });
    let offset = sample_sensor(&offset_sensor, &thread, root, &[], &cas, &clock, &config).await;
    assert!(
        offset[0]
            .rendered_text
            .contains("2024-01-01T18:16:00+08:00")
    );
}

#[tokio::test]
async fn u6_rules_delta_supersedes_truncates_and_removes_deleted_rules() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    let rules_file = root.join("AGENTS.md");
    fs::write(&rules_file, "rule one\n").unwrap();
    let thread = test_thread(&root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let sensor = RulesDeltaSensor::new();

    let first = sample_sensor(&sensor, &thread, &root, &[], &cas, &clock, &config).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].key, "rules:AGENTS.md");
    assert_eq!(first[0].action, DeltaAction::Update);
    assert!(first[0].rendered_text.contains("rule one"));
    let first_fact = envelope_fact(1, "rules_delta", &first[0]);

    set_mtime(&rules_file, 1_100_000);
    assert!(
        sample_sensor(
            &sensor,
            &thread,
            &root,
            std::slice::from_ref(&first_fact),
            &cas,
            &clock,
            &config,
        )
        .await
        .is_empty(),
        "touch without content change must stay silent"
    );

    fs::write(&rules_file, "rule two\n").unwrap();
    set_mtime(&rules_file, 1_200_000);
    let second = sample_sensor(
        &sensor,
        &thread,
        &root,
        std::slice::from_ref(&first_fact),
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].action, DeltaAction::Supersede);
    assert!(second[0].rendered_text.contains("rule two"));
    let second_fact = envelope_fact(2, "rules_delta", &second[0]);

    fs::remove_file(&rules_file).unwrap();
    let deleted = sample_sensor(
        &sensor,
        &thread,
        &root,
        &[first_fact, second_fact],
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].action, DeltaAction::Remove);
    assert_eq!(
        deleted[0].rendered_text,
        "Earlier instructions from 'AGENTS.md' no longer apply."
    );

    fs::write(&rules_file, "0123456789abcdef").unwrap();
    let truncated_sensor = RulesDeltaSensor::with_config(RulesDeltaConfig {
        paths: vec![PathBuf::from("AGENTS.md")],
        max_bytes: 8,
    });
    let truncated = sample_sensor(
        &truncated_sensor,
        &thread,
        &root,
        &[],
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(truncated.len(), 1);
    assert!(truncated[0].rendered_text.contains("01234567"));
    assert!(!truncated[0].rendered_text.contains("89abcdef"));
    assert!(truncated[0].rendered_text.contains("truncated"));
}

#[tokio::test]
async fn u6_surface_state_upserts_dedups_truncates_and_closes() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path();
    let thread = test_thread(root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let sensor = SurfaceStateSensor::new();
    let surface_fact = |seq: u64, ext_type: &str, data: serde_json::Value| FactEnvelope {
        global_seq: seq,
        thread_id: thread.thread_id.clone(),
        thread_seq: seq,
        fact_id: FactId::from(format!("f_surface_{seq}")),
        fact_type: "extension.fact".into(),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from("corr_test"),
        idempotency_key: None,
        created_at_ms: 1_000 + seq as i64,
        payload: Fact::ExtensionFact {
            namespace: "ui.surface".into(),
            ext_type: ext_type.into(),
            critical: false,
            cas_refs: vec![],
            data,
        },
    };

    let first_facts = vec![surface_fact(
        1,
        "surface.present",
        serde_json::json!({"surface_id": "board", "state_text": "state one"}),
    )];
    let first = sample_sensor(&sensor, &thread, root, &first_facts, &cas, &clock, &config).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].key, "surface:board");
    assert_eq!(first[0].action, DeltaAction::Update);
    assert!(first[0].rendered_text.contains("state one"));
    let first_delta = envelope_fact(2, "surface_state", &first[0]);

    let second_facts = vec![
        first_facts[0].clone(),
        first_delta.clone(),
        surface_fact(
            3,
            "upsert",
            serde_json::json!({"surface_id": "board", "state_text": "state two"}),
        ),
    ];
    let second = sample_sensor(&sensor, &thread, root, &second_facts, &cas, &clock, &config).await;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].action, DeltaAction::Supersede);
    assert!(second[0].rendered_text.contains("state two"));
    let second_delta = envelope_fact(4, "surface_state", &second[0]);

    let mut third_facts = second_facts.clone();
    third_facts.push(second_delta);
    third_facts.push(surface_fact(
        5,
        "patch",
        serde_json::json!({"surface_id": "board", "state_text": "state two"}),
    ));
    assert!(
        sample_sensor(&sensor, &thread, root, &third_facts, &cas, &clock, &config)
            .await
            .is_empty(),
        "same blake3(state_text) must be deduplicated"
    );

    third_facts.push(surface_fact(
        6,
        "close",
        serde_json::json!({"surface_id": "board"}),
    ));
    let closed = sample_sensor(&sensor, &thread, root, &third_facts, &cas, &clock, &config).await;
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].action, DeltaAction::Remove);
    assert_eq!(closed[0].key, "surface:board");

    let truncated_sensor = SurfaceStateSensor::with_config(SurfaceStateConfig { max_bytes: 10 });
    let long_facts = vec![surface_fact(
        1,
        "upsert",
        serde_json::json!({"surface_id": "long", "state_text": "0123456789abcdef"}),
    )];
    let truncated = sample_sensor(
        &truncated_sensor,
        &thread,
        root,
        &long_facts,
        &cas,
        &clock,
        &config,
    )
    .await;
    assert!(truncated[0].rendered_text.contains("0123456789"));
    assert!(!truncated[0].rendered_text.contains("abcdef"));
    assert!(truncated[0].rendered_text.contains("truncated"));
}

struct StubMcpBridge {
    responses: Mutex<VecDeque<Option<serde_json::Value>>>,
    calls: Mutex<Vec<(u64, Option<String>, String)>>,
}

impl StubMcpBridge {
    fn new(responses: Vec<Option<serde_json::Value>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl McpHostBridge for StubMcpBridge {
    fn statuses(&self) -> Vec<McpServerStatus> {
        Vec::new()
    }

    fn next_context_delta(
        &self,
        last_injected_rev: u64,
        last_injected_hash: Option<&str>,
        user_input: &str,
    ) -> Option<serde_json::Value> {
        self.calls.lock().unwrap().push((
            last_injected_rev,
            last_injected_hash.map(ToOwned::to_owned),
            user_input.to_owned(),
        ));
        self.responses.lock().unwrap().pop_front().flatten()
    }
}

#[tokio::test]
async fn u7_mcp_sensor_wraps_delta_without_duplication_and_adds_withdrawal_lines() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path();
    let thread = test_thread(root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let raw_one = serde_json::json!({
        "revision": 1,
        "content_hash": "hash-one",
        "servers": [
            {
                "server_id": "docs",
                "phase": "ready",
                "instructions_excerpt": "read docs first",
                "tool_index": [{"name": "search", "summary": "search docs"}]
            },
            {
                "server_id": "code",
                "phase": "ready",
                "instructions_excerpt": "code tools"
            }
        ]
    });
    let raw_two = serde_json::json!({
        "revision": 2,
        "content_hash": "hash-two",
        "servers": [
            {"server_id": "code", "phase": "ready", "instructions_excerpt": "code tools"}
        ]
    });
    let raw_three = serde_json::json!({
        "revision": 3,
        "content_hash": "hash-three",
        "servers": []
    });
    let bridge = Arc::new(StubMcpBridge::new(vec![
        Some(raw_one.clone()),
        Some(raw_two.clone()),
        Some(raw_three.clone()),
    ]));
    let sensor = McpContextSensor::new(bridge.clone());

    let first = sample_sensor(&sensor, &thread, root, &[], &cas, &clock, &config).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].key, "mcp:hub");
    assert_eq!(first[0].action, DeltaAction::Update);
    assert_eq!(first[0].meta, Some(raw_one.clone()));
    assert!(first[0].rendered_text.contains("MCP server 'docs'"));
    assert!(first[0].rendered_text.contains("search: search docs"));
    assert!(first[0].rendered_text.contains("read docs first"));
    let previous = vec![envelope_fact(1, "mcp", &first[0])];
    assert_eq!(
        bridge.calls.lock().unwrap()[0],
        (0, None, "test".to_owned())
    );

    let second = sample_sensor(&sensor, &thread, root, &previous, &cas, &clock, &config).await;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].action, DeltaAction::Supersede);
    assert_eq!(second[0].meta, Some(raw_two.clone()));
    assert!(
        second[0]
            .rendered_text
            .contains("The earlier instructions supplied by MCP server 'docs' no longer apply.")
    );
    assert_eq!(
        bridge.calls.lock().unwrap()[1],
        (1, Some("hash-one".to_owned()), "test".to_owned())
    );

    let previous_two = vec![envelope_fact(2, "mcp", &second[0])];
    let third = sample_sensor(&sensor, &thread, root, &previous_two, &cas, &clock, &config).await;
    assert_eq!(third.len(), 1);
    assert_eq!(third[0].action, DeltaAction::Remove);
    assert!(
        third[0]
            .rendered_text
            .contains("The earlier instructions supplied by MCP server 'code' no longer apply.")
    );

    let legacy = FactEnvelope {
        global_seq: 10,
        thread_id: thread.thread_id.clone(),
        thread_seq: 10,
        fact_id: FactId::from("f_legacy_mcp"),
        fact_type: "extension.fact".into(),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from("corr_test"),
        idempotency_key: None,
        created_at_ms: 1_000,
        payload: Fact::ExtensionFact {
            namespace: "context.delta".into(),
            ext_type: "mcp".into(),
            critical: false,
            cas_refs: vec![],
            data: serde_json::json!({
                "revision": 7,
                "content_hash": "legacy-hash",
                "servers": [{"server_id": "docs", "phase": "ready"}]
            }),
        },
    };
    let legacy_bridge = Arc::new(StubMcpBridge::new(vec![None]));
    let legacy_sensor = McpContextSensor::new(legacy_bridge.clone());
    assert!(
        sample_sensor(
            &legacy_sensor,
            &thread,
            root,
            &[legacy],
            &cas,
            &clock,
            &config,
        )
        .await
        .is_empty()
    );
    assert_eq!(
        legacy_bridge.calls.lock().unwrap()[0],
        (7, Some("legacy-hash".to_owned()), "test".to_owned())
    );
}

struct DummyTool {
    descriptor: ToolDescriptor,
}

#[async_trait]
impl Tool for DummyTool {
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
            output: PayloadOrCas::try_inline("ok").unwrap(),
            exit_code: Some(0),
        })
    }
}

fn register_dummy_tool(
    manager: &PluginMountManager,
    plugin_id: &str,
    version: &str,
    wire_name: &str,
    control_plane: ControlPlane,
    default_enabled: bool,
) {
    let tool = Arc::new(DummyTool {
        descriptor: ToolDescriptor {
            plugin_id: plugin_id.into(),
            wire_name: wire_name.into(),
            version: version.into(),
            schema_digest: "digest".into(),
            description: "dummy tool".into(),
            json_schema: serde_json::json!({"type": "object"}),
            side_effect: SideEffectClass::ReadOnly,
            idempotent_hint: true,
        },
    });
    manager
        .register_tool(
            PluginMountDescriptor {
                plugin_id: plugin_id.into(),
                version: version.into(),
                kind: PluginCapabilityKind::Tool,
                control_plane,
                default_enabled,
                description: "dummy tool".into(),
            },
            tool,
        )
        .unwrap();
}

#[test]
fn u8_plugin_mount_layers_version_selection_and_profile_tool_resolution() {
    let manager = PluginMountManager::new();
    register_dummy_tool(
        &manager,
        "alpha",
        "1.0.0",
        "alpha",
        ControlPlane::AgentTogglable,
        false,
    );
    register_dummy_tool(
        &manager,
        "alpha",
        "2.0.0",
        "alpha",
        ControlPlane::AgentTogglable,
        false,
    );
    register_dummy_tool(
        &manager,
        "beta",
        "1.0.0",
        "beta",
        ControlPlane::HumanOnly,
        true,
    );
    let thread_a = ThreadId::from("th_a");
    let thread_b = ThreadId::from("th_b");
    let root_a = PathBuf::from("/workspace/proj-a");
    let root_b = PathBuf::from("/workspace/proj-b");
    let profile = ProfileToolsConfig::default();

    assert!(!manager.is_plugin_enabled(&thread_a, &root_a, "alpha", PluginCapabilityKind::Tool));
    manager
        .apply_directive(MountDirective {
            plugin_id: "alpha".into(),
            version_req: None,
            enabled: true,
            scope: MountScope::Global,
        })
        .unwrap();
    assert!(manager.is_plugin_enabled(&thread_a, &root_a, "alpha", PluginCapabilityKind::Tool));
    let alpha_latest = manager
        .resolve_tools_for(&thread_a, &root_a, &profile)
        .unwrap();
    let alpha_tool = alpha_latest
        .iter()
        .find(|tool| tool.descriptor().wire_name == "alpha")
        .expect("alpha tool resolved");
    assert_eq!(alpha_tool.descriptor().version, "2.0.0");

    manager
        .apply_directive(MountDirective {
            plugin_id: "alpha".into(),
            version_req: None,
            enabled: false,
            scope: MountScope::Project {
                project_root: root_a.clone(),
            },
        })
        .unwrap();
    assert!(!manager.is_plugin_enabled(&thread_a, &root_a, "alpha", PluginCapabilityKind::Tool));
    assert!(manager.is_plugin_enabled(&thread_a, &root_b, "alpha", PluginCapabilityKind::Tool));

    manager
        .apply_directive(MountDirective {
            plugin_id: "alpha".into(),
            version_req: None,
            enabled: true,
            scope: MountScope::Thread {
                thread_id: thread_a.clone(),
            },
        })
        .unwrap();
    assert!(manager.is_plugin_enabled(&thread_a, &root_a, "alpha", PluginCapabilityKind::Tool));
    manager
        .apply_directive(MountDirective {
            plugin_id: "alpha".into(),
            version_req: None,
            enabled: false,
            scope: MountScope::Ephemeral {
                thread_id: thread_a.clone(),
                ttl_turns: 2,
            },
        })
        .unwrap();
    assert!(!manager.is_plugin_enabled(&thread_a, &root_a, "alpha", PluginCapabilityKind::Tool));

    manager
        .apply_directive(MountDirective {
            plugin_id: "alpha".into(),
            version_req: Some("1.0.0".into()),
            enabled: true,
            scope: MountScope::Thread {
                thread_id: thread_b.clone(),
            },
        })
        .unwrap();
    let states = manager.effective_states(&thread_b, &root_b);
    let alpha_state = states
        .iter()
        .find(|state| state.plugin_id == "alpha")
        .expect("alpha effective state");
    assert_eq!(alpha_state.version, "1.0.0");
    assert_eq!(alpha_state.versions, vec!["1.0.0", "2.0.0"]);
    assert!(alpha_state.enabled);
    let selected = manager
        .resolve_tools_for(&thread_b, &root_b, &profile)
        .unwrap();
    assert_eq!(
        selected
            .iter()
            .find(|tool| tool.descriptor().wire_name == "alpha")
            .unwrap()
            .descriptor()
            .version,
        "1.0.0"
    );

    let mapped_profile = ProfileToolsConfig {
        include: vec!["gamma".into(), "beta".into()],
        exclude: vec!["beta".into()],
        wire_map: BTreeMap::from([("gamma".into(), "alpha@1.0.0".into())]),
        ..ProfileToolsConfig::default()
    };
    let mapped = manager
        .resolve_tools_for(&thread_b, &root_b, &mapped_profile)
        .unwrap();
    assert_eq!(mapped.len(), 1);
    assert_eq!(mapped[0].descriptor().wire_name, "gamma");
    assert_eq!(mapped[0].descriptor().version, "1.0.0");
}

#[test]
fn u8_plugin_mount_rejects_privilege_escalation_and_human_only_plugins() {
    let manager = PluginMountManager::new();
    register_dummy_tool(
        &manager,
        "agent.echo",
        "1.0.0",
        "echo",
        ControlPlane::AgentTogglable,
        false,
    );
    register_dummy_tool(
        &manager,
        "core.critical",
        "1.0.0",
        "critical",
        ControlPlane::HumanOnly,
        true,
    );
    let thread = ThreadId::from("th_agent");
    let root = PathBuf::from("/workspace/proj");
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "agent.echo".into(),
                    version_req: None,
                    enabled: false,
                    scope: MountScope::Global,
                },
            )
            .is_err()
    );
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "agent.echo".into(),
                    version_req: None,
                    enabled: false,
                    scope: MountScope::Project {
                        project_root: root.clone(),
                    },
                },
            )
            .is_err()
    );
    let human_err = manager
        .schedule_agent_directive(
            &thread,
            MountDirective {
                plugin_id: "core.critical".into(),
                version_req: None,
                enabled: false,
                scope: MountScope::Thread {
                    thread_id: thread.clone(),
                },
            },
        )
        .unwrap_err();
    assert!(human_err.to_string().contains("HumanOnly"));
    manager
        .schedule_agent_directive(
            &thread,
            MountDirective {
                plugin_id: "agent.echo".into(),
                version_req: None,
                enabled: true,
                scope: MountScope::Ephemeral {
                    thread_id: thread.clone(),
                    ttl_turns: 2,
                },
            },
        )
        .unwrap();
    assert_eq!(manager.pending_directive_count(&thread), 1);
    assert!(
        !manager.is_plugin_enabled(&thread, &root, "agent.echo", PluginCapabilityKind::Tool),
        "agent directive must only queue until the next turn boundary"
    );
}

fn make_tool_ctx(
    runtime: &HostRuntime,
    thread_id: &ThreadId,
    project_root: &Path,
) -> ToolExecContext {
    let (delta_tx, _rx) = mpsc::channel(8);
    ToolExecContext {
        thread_id: thread_id.clone(),
        correlation_id: CorrelationId::from("corr_u8_tool"),
        tool_call_id: ToolCallId::from("tc_u8"),
        exec_idempotency_key: IdempotencyKey::from("attempt:1"),
        effective_project_root: project_root.to_path_buf(),
        exec_driver: runtime.engine().exec_driver().clone(),
        cas: runtime.engine().cas().clone(),
        delta_tx,
        cancel: CancellationToken::new(),
    }
}

#[tokio::test]
async fn u8_plugin_tools_and_ephemeral_ttl_sync_at_turn_boundary() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let mut cfg = HostConfig::new(dir.path().join("data"));
    cfg.extensions.clock = Some(clock);
    let runtime = HostRuntime::boot(cfg).await.expect("boot host");
    register_dummy_tool(
        runtime.plugin_mount(),
        "agent.echo",
        "1.0.0",
        "echo",
        ControlPlane::AgentTogglable,
        false,
    );
    let echo = Arc::new(DummyTool {
        descriptor: ToolDescriptor {
            plugin_id: "agent.echo".into(),
            wire_name: "echo".into(),
            version: "1.0.0".into(),
            schema_digest: "digest".into(),
            description: "dummy echo".into(),
            json_schema: serde_json::json!({"type": "object"}),
            side_effect: SideEffectClass::ReadOnly,
            idempotent_hint: true,
        },
    });
    runtime
        .register_tool(
            PluginMountDescriptor {
                plugin_id: "agent.echo".into(),
                version: "1.0.0".into(),
                kind: PluginCapabilityKind::Tool,
                control_plane: ControlPlane::AgentTogglable,
                default_enabled: false,
                description: "dummy echo".into(),
            },
            echo,
        )
        .unwrap();
    let thread = runtime
        .engine()
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_u8")),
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
    let config = runtime.engine().effective_config(&thread.thread_id);
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config, runtime.engine())
        .await
        .unwrap();
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread.thread_id, "echo")
            .is_none()
    );

    let mount_tool = PluginMountTool::new(Arc::clone(runtime.plugin_mount()));
    let arguments = serde_json::json!({
        "plugin_id": "agent.echo",
        "action": "enable",
        "scope": "ephemeral",
        "ttl_turns": 2
    });
    let outcome = mount_tool
        .execute(
            make_tool_ctx(&runtime, &thread.thread_id, &project),
            arguments.clone(),
        )
        .await
        .expect("plugin_mount succeeds");
    assert!(matches!(
        outcome,
        ToolExecOutput::Completed {
            is_error: false,
            ..
        }
    ));
    assert_eq!(
        runtime
            .plugin_mount()
            .pending_directive_count(&thread.thread_id),
        1
    );
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread.thread_id, "echo")
            .is_none(),
        "mid-turn mount must not change the active tool table"
    );
    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&thread.thread_id, 0, 200)
        .await
        .unwrap();
    assert!(facts.iter().any(|fact| {
        fact.fact_type == "extension.fact"
            && fact.payload_json["namespace"] == "plugin.mount"
            && fact.payload_json["ext_type"] == "scheduled"
    }));

    let list_tool = PluginListTool::new(Arc::clone(runtime.plugin_mount()));
    let listed = list_tool
        .execute(
            make_tool_ctx(&runtime, &thread.thread_id, &project),
            serde_json::json!({}),
        )
        .await
        .expect("plugin_list succeeds");
    let ToolExecOutput::Completed { output, .. } = listed else {
        panic!("expected completed plugin_list output");
    };
    let snapshot: serde_json::Value =
        serde_json::from_str(output.text_or_preview()).expect("plugin_list json");
    assert!(
        snapshot["fibers"]
            .as_array()
            .is_some_and(|fibers| !fibers.is_empty()),
        "plugin_list must expose rutis fiber summaries"
    );
    assert!(snapshot["catalog"].as_array().is_some_and(|catalog| {
        catalog
            .iter()
            .any(|descriptor| descriptor["plugin_id"] == "agent.echo")
    }));
    assert!(snapshot["effective"].as_array().is_some_and(|states| {
        states
            .iter()
            .any(|state| state["plugin_id"] == "agent.echo" && state["enabled"] == false)
    }));

    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config, runtime.engine())
        .await
        .unwrap();
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread.thread_id, "echo")
            .is_some()
    );
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config, runtime.engine())
        .await
        .unwrap();
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread.thread_id, "echo")
            .is_some()
    );
    runtime
        .plugin_mount()
        .sync_turn_boundary(&thread, &config, runtime.engine())
        .await
        .unwrap();
    assert!(
        runtime
            .engine()
            .resolve_tool_for(&thread.thread_id, "echo")
            .is_none(),
        "ephemeral mount must expire after ttl_turns"
    );
    let facts = runtime
        .engine()
        .store()
        .read_thread_facts(&thread.thread_id, 0, 200)
        .await
        .unwrap();
    assert!(facts.iter().any(|fact| {
        fact.fact_type == "extension.fact"
            && fact.payload_json["namespace"] == "plugin.mount"
            && fact.payload_json["ext_type"] == "expired"
            && fact.payload_json["data"]["plugin_id"] == "agent.echo"
    }));

    for invalid in [
        serde_json::json!({
            "plugin_id": "agent.echo",
            "action": "disable",
            "scope": "global"
        }),
        serde_json::json!({
            "plugin_id": "agent.echo",
            "action": "disable",
            "scope": {"scope": "project"}
        }),
        serde_json::json!({
            "plugin_id": "xylitol.builtin.plugin_list",
            "action": "disable",
            "scope": "thread"
        }),
    ] {
        assert!(
            mount_tool
                .execute(
                    make_tool_ctx(&runtime, &thread.thread_id, &project),
                    invalid,
                )
                .await
                .is_err(),
            "privilege or HumanOnly violation must be a hard error"
        );
    }

    runtime
        .plugin_mount()
        .set_diagnostics_provider(Arc::new(|| {
            (0..1_200)
                .map(|index| FiberSummary {
                    name: format!("fiber-{index}-{}", "x".repeat(64)),
                    state: "active".into(),
                })
                .collect()
        }));
    let large_listed = list_tool
        .execute(
            make_tool_ctx(&runtime, &thread.thread_id, &project),
            serde_json::json!({}),
        )
        .await
        .expect("plugin_list spills large output");
    let ToolExecOutput::Completed { output, .. } = large_listed else {
        panic!("expected completed plugin_list output");
    };
    let PayloadOrCas::Cas(cas_ref) = output else {
        panic!("large plugin_list output must spill into CAS");
    };
    let bytes = runtime
        .engine()
        .cas()
        .get_bytes(&cas_ref.blake3)
        .await
        .unwrap()
        .unwrap();
    assert!(bytes.len() > CAS_INLINE_THRESHOLD_BYTES);
    let snapshot: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(snapshot["fibers"].as_array().unwrap().len(), 1_200);
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn u3_file_drift_reports_changes_made_while_offline() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path().join("proj");
    fs::create_dir_all(root.join("src")).unwrap();
    let file = root.join("src/lib.rs");
    fs::write(&file, "one\n").unwrap();
    let thread = test_thread(&root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let (mtime, len) = stat_ns(&file);
    let baseline = fs::read(&file).unwrap();
    let baseline_ref = cas.put_bytes(&baseline, "text/plain").await.unwrap();
    let sensor = FileDriftSensor::new();
    sensor.record_touched_file(
        &thread.thread_id,
        PathBuf::from("src/lib.rs"),
        Some(baseline_ref),
        mtime,
        len,
        blake3::hash(&baseline).to_hex().to_string(),
    );
    assert!(
        sample_sensor(&sensor, &thread, &root, &[], &cas, &clock, &config)
            .await
            .is_empty()
    );
    fs::write(&file, "two\n").unwrap();
    set_mtime(&file, 1_000_001);
    let first = sample_sensor(&sensor, &thread, &root, &[], &cas, &clock, &config).await;
    assert_eq!(first.len(), 1);
    let previous = envelope_fact(1, "file_drift", &first[0]);

    fs::write(&file, "three\n").unwrap();
    set_mtime(&file, 1_000_002);
    let restarted = FileDriftSensor::new();
    let changed = sample_sensor(
        &restarted,
        &thread,
        &root,
        std::slice::from_ref(&previous),
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].action, DeltaAction::Supersede);
    assert!(changed[0].rendered_text.contains("+three"));
    assert_eq!(
        changed[0].meta.as_ref().unwrap()["content_cas"]["blake3"],
        changed[0].content_hash
    );

    let changed_fact = envelope_fact(2, "file_drift", &changed[0]);
    let restarted_quiet = FileDriftSensor::new();
    assert!(
        sample_sensor(
            &restarted_quiet,
            &thread,
            &root,
            std::slice::from_ref(&changed_fact),
            &cas,
            &clock,
            &config,
        )
        .await
        .is_empty()
    );
}

#[tokio::test]
async fn u6_rules_and_surface_sensors_do_not_replay_after_restart() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path().join("proj");
    fs::create_dir_all(&root).unwrap();
    let rules_file = root.join("AGENTS.md");
    fs::write(&rules_file, "rule one\n").unwrap();
    let thread = test_thread(&root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let sensor = RulesDeltaSensor::new();
    let first = sample_sensor(&sensor, &thread, &root, &[], &cas, &clock, &config).await;
    assert_eq!(first.len(), 1);
    let first_fact = envelope_fact(1, "rules_delta", &first[0]);

    let restarted = RulesDeltaSensor::new();
    assert!(
        sample_sensor(
            &restarted,
            &thread,
            &root,
            std::slice::from_ref(&first_fact),
            &cas,
            &clock,
            &config,
        )
        .await
        .is_empty(),
        "unchanged rules must not be re-emitted after restart"
    );

    fs::write(&rules_file, "rule two\n").unwrap();
    set_mtime(&rules_file, 1_200_000);
    let restarted_after_change = RulesDeltaSensor::new();
    let changed = sample_sensor(
        &restarted_after_change,
        &thread,
        &root,
        std::slice::from_ref(&first_fact),
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].action, DeltaAction::Supersede);
    assert!(changed[0].rendered_text.contains("rule two"));

    let surface_fact = |seq: u64, ext_type: &str, data: serde_json::Value| FactEnvelope {
        global_seq: seq,
        thread_id: thread.thread_id.clone(),
        thread_seq: seq,
        fact_id: FactId::from(format!("f_surface_restart_{seq}")),
        fact_type: "extension.fact".into(),
        schema_version: CURRENT_FACT_SCHEMA_VERSION,
        causation_id: None,
        correlation_id: CorrelationId::from("corr_test"),
        idempotency_key: None,
        created_at_ms: 1_000 + seq as i64,
        payload: Fact::ExtensionFact {
            namespace: "ui.surface".into(),
            ext_type: ext_type.into(),
            critical: false,
            cas_refs: vec![],
            data,
        },
    };
    let first_env = ContextDeltaEnvelope {
        key: "surface:board".into(),
        action: DeltaAction::Update,
        content_hash: blake3::hash(b"state one").to_hex().to_string(),
        rendered_text: "Surface 'board':\nstate one".into(),
        meta: Some(serde_json::json!({"surface_id": "board"})),
    };
    let second_env = ContextDeltaEnvelope {
        key: "surface:board".into(),
        action: DeltaAction::Supersede,
        content_hash: blake3::hash(b"state two").to_hex().to_string(),
        rendered_text: "Surface 'board':\nstate two".into(),
        meta: Some(serde_json::json!({"surface_id": "board"})),
    };
    let facts = vec![
        surface_fact(
            1,
            "upsert",
            serde_json::json!({"surface_id": "board", "state_text": "state one"}),
        ),
        envelope_fact(2, "surface_state", &first_env),
        surface_fact(
            3,
            "upsert",
            serde_json::json!({"surface_id": "board", "state_text": "state two"}),
        ),
        envelope_fact(4, "surface_state", &second_env),
    ];
    let restarted_surface = SurfaceStateSensor::new();
    assert!(
        sample_sensor(
            &restarted_surface,
            &thread,
            &root,
            &facts,
            &cas,
            &clock,
            &config
        )
        .await
        .is_empty(),
        "fresh surface sensor must not replay already persisted ledger facts"
    );
    let mut more = facts.clone();
    more.push(surface_fact(
        5,
        "patch",
        serde_json::json!({"surface_id": "board", "state_text": "state three"}),
    ));
    let new_env = sample_sensor(
        &restarted_surface,
        &thread,
        &root,
        &more,
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(new_env.len(), 1);
    assert_eq!(new_env[0].action, DeltaAction::Supersede);
    assert!(new_env[0].rendered_text.contains("state three"));

    let snapshot = serde_json::json!([{
        "key": "surface:board",
        "rendered_text": "Surface 'board':\nstate four",
        "content_hash": blake3::hash(b"state four").to_hex().to_string()
    }]);
    let epoch = test_epoch(EpochRollup {
        extensions: BTreeMap::from([("context.delta.snapshot".into(), snapshot)]),
        ..Default::default()
    });
    let snapshot_fact = surface_fact(
        10,
        "upsert",
        serde_json::json!({"surface_id": "board", "state_text": "state four"}),
    );
    let dedup_sensor = SurfaceStateSensor::new();
    assert!(
        sample_sensor_with_epoch(
            &dedup_sensor,
            &thread,
            &root,
            Some(&epoch),
            std::slice::from_ref(&snapshot_fact),
            &cas,
            &clock,
            &config,
        )
        .await
        .is_empty(),
        "surface restored from rollup snapshot must not be re-emitted"
    );
}

#[tokio::test]
async fn u7_mcp_sensor_seeds_revision_from_rehydrated_rollup_snapshot() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path();
    let thread = test_thread(root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let raw_two = serde_json::json!({
        "revision": 2,
        "content_hash": "hash-two",
        "servers": [{"server_id": "code", "phase": "ready", "instructions_excerpt": "code tools"}]
    });
    let raw_three = serde_json::json!({
        "revision": 3,
        "content_hash": "hash-three",
        "servers": []
    });
    let epoch = test_epoch(EpochRollup {
        extensions: BTreeMap::from([(
            "context.delta.snapshot".into(),
            serde_json::json!([{
                "key": "mcp:hub",
                "rendered_text": "- MCP server 'code' phase=ready",
                "content_hash": "hash-two",
                "meta": raw_two.clone()
            }]),
        )]),
        ..Default::default()
    });
    let bridge = Arc::new(StubMcpBridge::new(vec![Some(raw_three.clone())]));
    let sensor = McpContextSensor::new(bridge.clone());
    let envelopes = sample_sensor_with_epoch(
        &sensor,
        &thread,
        root,
        Some(&epoch),
        &[],
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(
        bridge.calls.lock().unwrap()[0],
        (2, Some("hash-two".to_owned()), "test".to_owned())
    );
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].action, DeltaAction::Remove);
    assert!(
        envelopes[0]
            .rendered_text
            .contains("The earlier instructions supplied by MCP server 'code' no longer apply.")
    );
}

#[test]
fn u8_plugin_mount_rejects_human_only_version_selection_in_mixed_catalog() {
    let manager = PluginMountManager::new();
    register_dummy_tool(
        &manager,
        "mixed",
        "1.0.0",
        "mixed",
        ControlPlane::AgentTogglable,
        false,
    );
    register_dummy_tool(
        &manager,
        "mixed",
        "2.0.0",
        "mixed",
        ControlPlane::HumanOnly,
        false,
    );
    register_dummy_tool(
        &manager,
        "inverse",
        "1.0.0",
        "inverse",
        ControlPlane::HumanOnly,
        false,
    );
    register_dummy_tool(
        &manager,
        "inverse",
        "2.0.0",
        "inverse",
        ControlPlane::AgentTogglable,
        false,
    );
    let thread = ThreadId::from("th_mixed");
    let thread_scope = MountScope::Thread {
        thread_id: thread.clone(),
    };
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "mixed".into(),
                    version_req: Some("2.0.0".into()),
                    enabled: true,
                    scope: thread_scope.clone(),
                },
            )
            .is_err(),
        "selecting the HumanOnly version must be rejected"
    );
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "mixed".into(),
                    version_req: None,
                    enabled: true,
                    scope: thread_scope.clone(),
                },
            )
            .is_err(),
        "latest version is HumanOnly and must be rejected"
    );
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "inverse".into(),
                    version_req: Some("1.0.0".into()),
                    enabled: true,
                    scope: thread_scope.clone(),
                },
            )
            .is_err(),
        "explicit version_req must be checked against its own control plane"
    );
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "inverse".into(),
                    version_req: Some("2.0.0".into()),
                    enabled: true,
                    scope: thread_scope.clone(),
                },
            )
            .is_ok()
    );
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "inverse".into(),
                    version_req: None,
                    enabled: true,
                    scope: thread_scope,
                },
            )
            .is_ok()
    );
    assert_eq!(manager.pending_directive_count(&thread), 2);
}

#[tokio::test]
async fn u5_time_context_snapshot_without_timestamp_emits_update() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path();
    let thread = test_thread(root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_704_067_200_000);
    let epoch = test_epoch(EpochRollup {
        extensions: BTreeMap::from([(
            "context.delta.snapshot".into(),
            serde_json::json!([{
                "key": "time:clock",
                "rendered_text": "stale clock",
                "content_hash": "old-hash"
            }]),
        )]),
        ..Default::default()
    });
    let sensor = TimeContextSensor::new();
    let envelopes = sample_sensor_with_epoch(
        &sensor,
        &thread,
        root,
        Some(&epoch),
        &[],
        &cas,
        &clock,
        &config,
    )
    .await;
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0].action, DeltaAction::Update);
    assert!(envelopes[0].rendered_text.contains("Current time:"));
}

#[tokio::test]
async fn u7_mcp_sensor_dedups_same_content_hash_without_snapshot_meta() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path();
    let thread = test_thread(root);
    let config = test_config();
    let (_manual, clock) = test_clock(1_000_000);
    let raw = serde_json::json!({
        "revision": 2,
        "content_hash": "hash-two",
        "servers": [{"server_id": "code", "phase": "ready"}]
    });
    let epoch = test_epoch(EpochRollup {
        extensions: BTreeMap::from([(
            "context.delta.snapshot".into(),
            serde_json::json!([{
                "key": "mcp:hub",
                "rendered_text": "- MCP server 'code' phase=ready",
                "content_hash": "hash-two"
            }]),
        )]),
        ..Default::default()
    });
    let bridge = Arc::new(StubMcpBridge::new(vec![Some(raw)]));
    let sensor = McpContextSensor::new(bridge.clone());
    let envelopes = sample_sensor_with_epoch(
        &sensor,
        &thread,
        root,
        Some(&epoch),
        &[],
        &cas,
        &clock,
        &config,
    )
    .await;
    assert!(envelopes.is_empty());
    assert_eq!(
        bridge.calls.lock().unwrap()[0],
        (0, Some("hash-two".to_owned()), "test".to_owned())
    );
}

#[test]
fn u8_plugin_mount_rejects_human_only_when_same_plugin_id_spans_kinds() {
    let manager = PluginMountManager::new();
    manager
        .register_sensor(PluginMountDescriptor {
            plugin_id: "dual".into(),
            version: "1.0.0".into(),
            kind: PluginCapabilityKind::Sensor,
            control_plane: ControlPlane::AgentTogglable,
            default_enabled: false,
            description: "dual sensor".into(),
        })
        .unwrap();
    register_dummy_tool(
        &manager,
        "dual",
        "1.0.0",
        "dual",
        ControlPlane::HumanOnly,
        false,
    );
    manager
        .register_sensor(PluginMountDescriptor {
            plugin_id: "cross".into(),
            version: "1.0.0".into(),
            kind: PluginCapabilityKind::Sensor,
            control_plane: ControlPlane::AgentTogglable,
            default_enabled: false,
            description: "cross sensor".into(),
        })
        .unwrap();
    register_dummy_tool(
        &manager,
        "cross",
        "2.0.0",
        "cross",
        ControlPlane::HumanOnly,
        false,
    );
    let thread = ThreadId::from("th_dual");
    let scope = MountScope::Thread {
        thread_id: thread.clone(),
    };
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "dual".into(),
                    version_req: Some("1.0.0".into()),
                    enabled: true,
                    scope: scope.clone(),
                },
            )
            .is_err(),
        "any HumanOnly descriptor at the targeted version must block the directive"
    );
    assert!(
        manager
            .schedule_agent_directive(
                &thread,
                MountDirective {
                    plugin_id: "cross".into(),
                    version_req: None,
                    enabled: true,
                    scope,
                },
            )
            .is_err(),
        "latest selection must reject when any kind resolves to a HumanOnly descriptor"
    );
    assert_eq!(manager.pending_directive_count(&thread), 0);
}

#[tokio::test]
async fn u3_file_drift_reports_update_when_deleted_file_reappears() {
    let dir = TempDir::new().unwrap();
    let cas = test_cas(&dir);
    let root = dir.path();
    let file = root.join("src/reappear.rs");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "fn v1() {}\n").unwrap();
    let meta = fs::metadata(&file).unwrap();
    let mtime_ns = meta
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i128;

    let thread = test_thread(root);
    let config = test_config();
    let (_manual, clock) = test_clock(10_000);

    let sensor = FileDriftSensor::new();
    let initial_hash = blake3::hash(b"fn v1() {}\n").to_hex().to_string();
    sensor.record_touched_file(
        &thread.thread_id,
        PathBuf::from("src/reappear.rs"),
        None,
        mtime_ns,
        meta.len(),
        initial_hash,
    );

    fs::remove_file(&file).unwrap();
    let deleted = sample_sensor(&sensor, &thread, root, &[], &cas, &clock, &config).await;
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].action, DeltaAction::Remove);

    let facts = vec![envelope_fact(2, "file_drift", &deleted[0])];
    fs::write(&file, "fn v2() {}\n").unwrap();
    let reappeared = sample_sensor(&sensor, &thread, root, &facts, &cas, &clock, &config).await;
    assert_eq!(reappeared.len(), 1);
    assert_eq!(reappeared[0].key, "file:src/reappear.rs");
    assert_eq!(reappeared[0].action, DeltaAction::Update);
    assert!(
        reappeared[0]
            .rendered_text
            .contains("reappeared externally")
    );
    assert!(reappeared[0].rendered_text.contains("+fn v2() {}"));
    assert_eq!(
        reappeared[0]
            .meta
            .as_ref()
            .and_then(|meta| meta.get("reappeared"))
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    let cas_hash = reappeared[0]
        .meta
        .as_ref()
        .and_then(|meta| meta.get("content_cas"))
        .and_then(|v| v.get("blake3"))
        .and_then(|v| v.as_str())
        .expect("reappeared file must persist CAS baseline");
    assert_eq!(
        cas.get_bytes(cas_hash).await.unwrap().as_deref(),
        Some(b"fn v2() {}\n".as_slice())
    );

    let facts_after = vec![
        envelope_fact(2, "file_drift", &deleted[0]),
        envelope_fact(3, "file_drift", &reappeared[0]),
    ];
    let stable = sample_sensor(&sensor, &thread, root, &facts_after, &cas, &clock, &config).await;
    assert!(
        stable.is_empty(),
        "unchanged reappeared file must stay quiet"
    );
}

#[tokio::test]
async fn u8_host_boot_preserves_preregistered_agent_togglable_tool_descriptor() {
    let dir = TempDir::new().unwrap();
    let manager = Arc::new(PluginMountManager::new());
    let custom_tool: Arc<dyn Tool> = Arc::new(DummyTool {
        descriptor: ToolDescriptor {
            plugin_id: "custom.optional".into(),
            wire_name: "custom_optional".into(),
            version: "1.0.0".into(),
            schema_digest: "digest".into(),
            description: "optional agent-togglable tool".into(),
            json_schema: serde_json::json!({"type": "object"}),
            side_effect: SideEffectClass::ReadOnly,
            idempotent_hint: true,
        },
    });
    manager
        .register_tool(
            PluginMountDescriptor {
                plugin_id: "custom.optional".into(),
                version: "1.0.0".into(),
                kind: PluginCapabilityKind::Tool,
                control_plane: ControlPlane::AgentTogglable,
                default_enabled: false,
                description: "optional agent-togglable tool".into(),
            },
            Arc::clone(&custom_tool),
        )
        .unwrap();

    let mut host_cfg = HostConfig::new(dir.path().join("host-data"));
    host_cfg.extensions.plugin_mount = Some(Arc::clone(&manager));
    host_cfg.extensions.tools = vec![custom_tool];
    let runtime = HostRuntime::boot(host_cfg).await.expect("boot host");

    let entry = runtime
        .plugin_mount()
        .catalog()
        .into_iter()
        .find(|desc| desc.plugin_id == "custom.optional" && desc.version == "1.0.0")
        .expect("custom tool present in catalog");
    assert_eq!(entry.control_plane, ControlPlane::AgentTogglable);
    assert!(!entry.default_enabled);

    let thread = ThreadId::from("th_preserve");
    runtime
        .plugin_mount()
        .schedule_agent_directive(
            &thread,
            MountDirective {
                plugin_id: "custom.optional".into(),
                version_req: Some("1.0.0".into()),
                enabled: true,
                scope: MountScope::Thread {
                    thread_id: thread.clone(),
                },
            },
        )
        .expect("preserved AgentTogglable tool must stay togglable after boot");

    runtime.shutdown().await.expect("shutdown host");
}
