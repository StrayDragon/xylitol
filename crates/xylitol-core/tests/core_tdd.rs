//! `xylitol-core` TDD 集成测试：覆盖五大极端场景、Steer 队列、外部 Hook 落盘与读时 Upcasting。

use async_trait::async_trait;
use futures_util::StreamExt;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;
use xylitol_core::*;
use xylitol_sdk::*;

#[derive(Default)]
struct InMemoryState {
    next_global_seq: u64,
    facts: Vec<StoredFact>,
    idemp_index: HashMap<String, usize>,
    threads: HashMap<ThreadId, ThreadProjection>,
    epochs: HashMap<ThreadId, ContextEpochProjection>,
    decisions: HashMap<DecisionToken, PendingDecisionProjection>,
    blobs: HashMap<String, Vec<u8>>,
    checkpoints: HashMap<String, u64>,
}

#[derive(Default)]
struct InMemoryStore {
    inner: Mutex<InMemoryState>,
}

#[async_trait]
impl FactStore for InMemoryStore {
    async fn append(&self, cmd: AppendFactCommand) -> Result<AppendReceipt, StorageError> {
        cmd.payload.validate_inline_limits()?;
        let mut st = self.inner.lock().expect("store lock");
        if let Some(ref key) = cmd.idempotency_key
            && let Some(&idx) = st.idemp_index.get(key.as_str())
        {
            let existing = st.facts[idx].clone();
            let payload: Fact = serde_json::from_value(existing.payload_json).unwrap();
            return Ok(AppendReceipt {
                envelope: FactEnvelope {
                    global_seq: existing.global_seq,
                    thread_id: existing.thread_id,
                    thread_seq: existing.thread_seq,
                    fact_id: existing.fact_id,
                    fact_type: existing.fact_type,
                    schema_version: existing.schema_version,
                    causation_id: existing.causation_id,
                    correlation_id: existing.correlation_id,
                    idempotency_key: existing.idempotency_key,
                    created_at_ms: existing.created_at_ms,
                    payload,
                },
                was_duplicate: true,
            });
        }

        let assigned_seq = match &cmd.payload {
            Fact::ThreadCreated {
                project_root,
                worktree_path,
                parent_thread_id,
                fork_at_seq,
                session_id,
                title,
            } => {
                if cmd.expected_thread_seq != 0 || st.threads.contains_key(&cmd.thread_id) {
                    return Err(StorageError::ConcurrencyConflict {
                        thread_id: cmd.thread_id,
                        expected: cmd.expected_thread_seq,
                        actual: 1,
                    });
                }
                st.threads.insert(
                    cmd.thread_id.clone(),
                    ThreadProjection {
                        thread_id: cmd.thread_id.clone(),
                        session_id: session_id.clone(),
                        project_root: project_root.clone(),
                        worktree_path: worktree_path.clone(),
                        parent_thread_id: parent_thread_id.clone(),
                        fork_at_seq: *fork_at_seq,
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
                        title: title.clone(),
                        created_at_ms: cmd.created_at_ms,
                        updated_at_ms: cmd.created_at_ms,
                    },
                );
                1
            }
            _ => {
                let th = st
                    .threads
                    .get_mut(&cmd.thread_id)
                    .ok_or_else(|| StorageError::NotFound(cmd.thread_id.0.clone()))?;
                if th.head_thread_seq != cmd.expected_thread_seq {
                    return Err(StorageError::ConcurrencyConflict {
                        thread_id: cmd.thread_id,
                        expected: cmd.expected_thread_seq,
                        actual: th.head_thread_seq,
                    });
                }
                th.head_thread_seq += 1;
                th.updated_at_ms = cmd.created_at_ms;
                th.head_thread_seq
            }
        };

        st.next_global_seq += 1;
        let global_seq = st.next_global_seq;
        let fact_type = cmd.payload.fact_type().to_owned();
        let stored = StoredFact {
            global_seq,
            thread_id: cmd.thread_id.clone(),
            thread_seq: assigned_seq,
            fact_id: cmd.fact_id.clone(),
            fact_type: fact_type.clone(),
            schema_version: cmd.schema_version,
            causation_id: cmd.causation_id.clone(),
            correlation_id: cmd.correlation_id.clone(),
            idempotency_key: cmd.idempotency_key.clone(),
            created_at_ms: cmd.created_at_ms,
            payload_json: serde_json::to_value(&cmd.payload).unwrap(),
            cas_refs: cmd.payload.collect_cas_refs(),
        };
        let idx = st.facts.len();
        st.facts.push(stored);
        if let Some(ref key) = cmd.idempotency_key {
            st.idemp_index.insert(key.0.clone(), idx);
        }

        match &cmd.payload {
            Fact::TurnStarted {
                initial_checkpoint_id,
            } => {
                let th = st.threads.get_mut(&cmd.thread_id).unwrap();
                th.status = ThreadStatus::Running;
                th.active_correlation_id = Some(cmd.correlation_id.clone());
                th.consecutive_failures = 0;
                if initial_checkpoint_id.is_some() {
                    th.last_checkpoint_id = initial_checkpoint_id.clone();
                }
            }
            Fact::LlmCallCommitted { usage, .. } => {
                let th = st.threads.get_mut(&cmd.thread_id).unwrap();
                th.total_input_tokens += usage.input_tokens;
                th.total_output_tokens += usage.output_tokens;
                th.total_cached_tokens += usage.cache_read_tokens + usage.cache_write_tokens;
                th.total_cost_micros += usage.cost_micros;
            }
            Fact::DecisionRequested {
                decision_token,
                tool_call_id,
                request_kind,
                policy_hash,
                expires_at_ms,
                summary,
            } => {
                st.decisions.insert(
                    decision_token.clone(),
                    PendingDecisionProjection {
                        decision_token: decision_token.clone(),
                        thread_id: cmd.thread_id.clone(),
                        tool_call_id: tool_call_id.clone(),
                        request_fact_id: cmd.fact_id.clone(),
                        correlation_id: cmd.correlation_id.clone(),
                        policy_hash: policy_hash.clone(),
                        request_kind: request_kind.clone(),
                        request_summary: summary.clone(),
                        status: "pending".into(),
                        expires_at_ms: *expires_at_ms,
                        created_at_ms: cmd.created_at_ms,
                    },
                );
                st.threads.get_mut(&cmd.thread_id).unwrap().status = ThreadStatus::WaitingDecision;
            }
            Fact::DecisionResolved {
                decision_token,
                outcome,
                ..
            } => {
                if let Some(d) = st.decisions.get_mut(decision_token) {
                    d.status = match outcome {
                        DecisionOutcome::Approved { .. }
                        | DecisionOutcome::RecoveryResolved { .. } => "approved".into(),
                        DecisionOutcome::Denied => "denied".into(),
                        DecisionOutcome::Expired => "expired".into(),
                        DecisionOutcome::Invalidated { .. } => "invalidated".into(),
                    };
                }
                let has_more = st
                    .decisions
                    .values()
                    .any(|d| d.thread_id == cmd.thread_id && d.status == "pending");
                if !has_more {
                    st.threads.get_mut(&cmd.thread_id).unwrap().status = match outcome {
                        DecisionOutcome::Approved { .. } => ThreadStatus::Running,
                        _ => ThreadStatus::Idle,
                    };
                }
            }
            Fact::ToolCallIndeterminate { .. } => {
                st.threads.get_mut(&cmd.thread_id).unwrap().status = ThreadStatus::NeedsRecovery;
            }
            Fact::ToolCallCompleted { is_error, .. } => {
                let th = st.threads.get_mut(&cmd.thread_id).unwrap();
                if *is_error {
                    th.consecutive_failures += 1;
                } else {
                    th.consecutive_failures = 0;
                }
            }
            Fact::CheckpointRecorded { checkpoint_id, .. } => {
                st.threads
                    .get_mut(&cmd.thread_id)
                    .unwrap()
                    .last_checkpoint_id = Some(checkpoint_id.clone());
            }
            Fact::ContextEpochOpened {
                epoch_id,
                epoch_index,
                model_id,
                manifest,
                start_seq,
                handoff_cas_ref,
                rollup,
                ..
            } => {
                st.epochs.insert(
                    cmd.thread_id.clone(),
                    ContextEpochProjection {
                        epoch_id: epoch_id.clone(),
                        thread_id: cmd.thread_id.clone(),
                        epoch_index: *epoch_index,
                        model_id: model_id.clone(),
                        manifest: manifest.clone(),
                        handoff_cas_hash: handoff_cas_ref.as_ref().map(|c| c.blake3.clone()),
                        rollup: rollup.clone(),
                        start_seq: *start_seq,
                        end_seq: None,
                        status: "active".into(),
                        created_at_ms: cmd.created_at_ms,
                        closed_at_ms: None,
                    },
                );
                st.threads.get_mut(&cmd.thread_id).unwrap().active_epoch_id =
                    Some(epoch_id.clone());
            }
            Fact::TurnCompleted {
                final_checkpoint_id,
                ..
            }
            | Fact::TurnCancelled {
                final_checkpoint_id,
                ..
            } => {
                let th = st.threads.get_mut(&cmd.thread_id).unwrap();
                th.status = ThreadStatus::Idle;
                th.active_correlation_id = None;
                if final_checkpoint_id.is_some() {
                    th.last_checkpoint_id = final_checkpoint_id.clone();
                }
            }
            Fact::BudgetExhausted { .. } => {
                let th = st.threads.get_mut(&cmd.thread_id).unwrap();
                th.status = ThreadStatus::BudgetExhausted;
                th.active_correlation_id = None;
            }
            _ => {}
        }

        Ok(AppendReceipt {
            envelope: FactEnvelope {
                global_seq,
                thread_id: cmd.thread_id,
                thread_seq: assigned_seq,
                fact_id: cmd.fact_id,
                fact_type,
                schema_version: cmd.schema_version,
                causation_id: cmd.causation_id,
                correlation_id: cmd.correlation_id,
                idempotency_key: cmd.idempotency_key,
                created_at_ms: cmd.created_at_ms,
                payload: cmd.payload,
            },
            was_duplicate: false,
        })
    }

    async fn append_batch(
        &self,
        cmds: Vec<AppendFactCommand>,
    ) -> Result<Vec<AppendReceipt>, StorageError> {
        let mut out = Vec::with_capacity(cmds.len());
        for c in cmds {
            out.push(self.append(c).await?);
        }
        Ok(out)
    }

    async fn read_from_global_seq(
        &self,
        after_global_seq: u64,
        limit: usize,
    ) -> Result<Vec<StoredFact>, StorageError> {
        let st = self.inner.lock().expect("store lock");
        Ok(st
            .facts
            .iter()
            .filter(|f| f.global_seq > after_global_seq)
            .take(limit)
            .cloned()
            .collect())
    }

    async fn read_thread_facts(
        &self,
        thread_id: &ThreadId,
        after_thread_seq: u64,
        limit: usize,
    ) -> Result<Vec<StoredFact>, StorageError> {
        let st = self.inner.lock().expect("store lock");
        Ok(st
            .facts
            .iter()
            .filter(|f| &f.thread_id == thread_id && f.thread_seq > after_thread_seq)
            .take(limit)
            .cloned()
            .collect())
    }

    async fn get_thread(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<ThreadProjection>, StorageError> {
        Ok(self
            .inner
            .lock()
            .expect("store lock")
            .threads
            .get(thread_id)
            .cloned())
    }

    async fn list_threads(
        &self,
        _filter: ThreadFilter,
    ) -> Result<Vec<ThreadProjection>, StorageError> {
        Ok(self
            .inner
            .lock()
            .expect("store lock")
            .threads
            .values()
            .cloned()
            .collect())
    }

    async fn get_active_epoch(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<ContextEpochProjection>, StorageError> {
        Ok(self
            .inner
            .lock()
            .expect("store lock")
            .epochs
            .get(thread_id)
            .cloned())
    }

    async fn get_pending_decision(
        &self,
        token: &DecisionToken,
    ) -> Result<Option<PendingDecisionProjection>, StorageError> {
        Ok(self
            .inner
            .lock()
            .expect("store lock")
            .decisions
            .get(token)
            .cloned())
    }

    async fn list_pending_decisions(
        &self,
        thread_id: Option<&ThreadId>,
    ) -> Result<Vec<PendingDecisionProjection>, StorageError> {
        let st = self.inner.lock().expect("store lock");
        Ok(st
            .decisions
            .values()
            .filter(|d| d.status == "pending" && thread_id.is_none_or(|tid| tid == &d.thread_id))
            .cloned()
            .collect())
    }

    async fn find_unclosed_tool_calls(
        &self,
        thread_id: Option<&ThreadId>,
    ) -> Result<Vec<UnclosedToolCall>, StorageError> {
        let st = self.inner.lock().expect("store lock");
        let mut out = Vec::new();
        for (tid, th) in &st.threads {
            if !matches!(
                th.status,
                ThreadStatus::Running | ThreadStatus::WaitingDecision | ThreadStatus::NeedsRecovery
            ) {
                continue;
            }
            if thread_id.is_some_and(|f| f != tid) {
                continue;
            }
            let tail_start = st
                .facts
                .iter()
                .filter(|f| &f.thread_id == tid && f.fact_type == "turn.started")
                .map(|f| f.thread_seq)
                .max()
                .unwrap_or(0);
            let mut closed = HashSet::new();
            let mut planned = Vec::new();
            for f in st
                .facts
                .iter()
                .filter(|f| &f.thread_id == tid && f.thread_seq >= tail_start)
            {
                let decoded: Fact = serde_json::from_value(f.payload_json.clone()).unwrap();
                match decoded {
                    Fact::ToolCallCompleted { tool_call_id, .. }
                    | Fact::ToolCallAborted { tool_call_id, .. } => {
                        closed.insert(tool_call_id);
                    }
                    Fact::ToolCallPlanned { .. } => planned.push(f.clone()),
                    _ => {}
                }
            }
            for p in planned {
                if let Fact::ToolCallPlanned {
                    tool_call_id,
                    wire_name,
                    side_effect,
                    idempotent_hint,
                    ..
                } = serde_json::from_value(p.payload_json.clone()).unwrap()
                    && !closed.contains(&tool_call_id)
                {
                    out.push(UnclosedToolCall {
                        thread_id: tid.clone(),
                        planned_fact: p.clone(),
                        idempotency_key: IdempotencyKey::from(format!(
                            "{}:attempt:1",
                            tool_call_id
                        )),
                        tool_call_id,
                        wire_name,
                        side_effect,
                        idempotent_hint,
                    });
                }
            }
        }
        Ok(out)
    }

    async fn list_expired_decisions(
        &self,
        now_ms: i64,
    ) -> Result<Vec<PendingDecisionProjection>, StorageError> {
        let st = self.inner.lock().expect("store lock");
        Ok(st
            .decisions
            .values()
            .filter(|d| d.status == "pending" && d.expires_at_ms <= now_ms)
            .cloned()
            .collect())
    }

    async fn get_projector_checkpoint(&self, name: &str) -> Result<u64, StorageError> {
        Ok(*self
            .inner
            .lock()
            .expect("store lock")
            .checkpoints
            .get(name)
            .unwrap_or(&0))
    }

    async fn advance_projector_checkpoint(
        &self,
        name: &str,
        last_global_seq: u64,
    ) -> Result<(), StorageError> {
        self.inner
            .lock()
            .expect("store lock")
            .checkpoints
            .insert(name.to_owned(), last_global_seq);
        Ok(())
    }

    async fn upsert_fts_entry(
        &self,
        _thread_id: &ThreadId,
        _fact_id: &FactId,
        _global_seq: u64,
        _source_kind: &str,
        _text: &str,
    ) -> Result<(), StorageError> {
        Ok(())
    }

    async fn search_fts(&self, _query: &FtsQuery) -> Result<Vec<FtsHit>, StorageError> {
        Ok(vec![])
    }
}

#[async_trait]
impl CasStore for InMemoryStore {
    async fn put_bytes(&self, bytes: &[u8], content_type: &str) -> Result<CasRef, StorageError> {
        let hash = blake3::hash(bytes).to_hex().to_string();
        let (preview, truncated) = utf8_preview(bytes, CAS_PREVIEW_MAX_BYTES);
        self.inner
            .lock()
            .expect("store lock")
            .blobs
            .insert(hash.clone(), bytes.to_vec());
        Ok(CasRef {
            blake3: hash,
            byte_len: bytes.len() as u64,
            preview,
            content_type: content_type.to_owned(),
            truncated,
        })
    }

    async fn put_stream(
        &self,
        mut stream: ByteChunkStream,
        content_type: &str,
    ) -> Result<CasRef, StorageError> {
        let mut all = Vec::new();
        while let Some(chunk) = stream.next().await {
            all.extend_from_slice(&chunk.map_err(|e| StorageError::Io(e.to_string()))?);
        }
        self.put_bytes(&all, content_type).await
    }

    async fn adopt_local_temp_file(
        &self,
        temp_path: &Path,
        _expected_blake3: &str,
        _already_zstd: bool,
        content_type: &str,
    ) -> Result<CasRef, StorageError> {
        let bytes = fs::read(temp_path).map_err(|e| StorageError::Io(e.to_string()))?;
        self.put_bytes(&bytes, content_type).await
    }

    async fn get_bytes(&self, blake3: &str) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self
            .inner
            .lock()
            .expect("store lock")
            .blobs
            .get(blake3)
            .cloned())
    }

    async fn exists(&self, blake3: &str) -> Result<bool, StorageError> {
        Ok(self
            .inner
            .lock()
            .expect("store lock")
            .blobs
            .contains_key(blake3))
    }

    async fn mark_and_sweep_gc(&self, _grace: Duration) -> Result<GcReport, StorageError> {
        Ok(GcReport::default())
    }
}

/// 轻量文件系统快照桩：按目录内容快照，便于测试取消后检测孙进程写入的部分副作用。
#[derive(Default)]
struct DirSnapshotMock {
    snaps: Mutex<HashMap<String, BTreeMap<PathBuf, Vec<u8>>>>,
    seq: AtomicUsize,
}

#[async_trait]
impl SnapshotDriver for DirSnapshotMock {
    async fn capture(&self, req: SnapshotCaptureRequest) -> Result<SnapshotAnchor, StorageError> {
        let mut map = BTreeMap::new();
        if let Ok(entries) = fs::read_dir(&req.effective_project_root) {
            for e in entries.flatten() {
                if e.path().is_file() {
                    let rel = PathBuf::from(e.file_name());
                    let data = fs::read(e.path()).unwrap_or_default();
                    map.insert(rel, data);
                }
            }
        }
        let id = format!("snap_{}", self.seq.fetch_add(1, Ordering::SeqCst));
        self.snaps
            .lock()
            .expect("snap lock")
            .insert(id.clone(), map);
        Ok(SnapshotAnchor {
            backend: SnapshotBackend::CasManifest,
            object_ref: id,
            git_ref_name: None,
            git_head_oid: None,
            captured_at_ms: 0,
        })
    }

    async fn rewind(
        &self,
        _req: SnapshotRewindRequest,
    ) -> Result<SnapshotRewindReceipt, StorageError> {
        unreachable!("not used in dir mock")
    }

    async fn diff_summary(
        &self,
        _root: &Path,
        from: &SnapshotAnchor,
        to: &SnapshotAnchor,
    ) -> Result<ProjectDiffSummary, StorageError> {
        let guard = self.snaps.lock().expect("snap lock");
        let a = guard.get(&from.object_ref).cloned().unwrap_or_default();
        let b = guard.get(&to.object_ref).cloned().unwrap_or_default();
        let mut diff = ProjectDiffSummary::default();
        for (k, v) in &b {
            match a.get(k) {
                None => diff.added.push(k.clone()),
                Some(old) if old != v => diff.modified.push(k.clone()),
                _ => {}
            }
        }
        for k in a.keys() {
            if !b.contains_key(k) {
                diff.deleted.push(k.clone());
            }
        }
        Ok(diff)
    }
}

struct ScriptedProvider {
    responses: Mutex<VecDeque<LlmResponse>>,
    seen_requests: Mutex<Vec<LlmRequest>>,
}

impl ScriptedProvider {
    fn new(responses: Vec<LlmResponse>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            seen_requests: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
    fn provider_id(&self) -> &str {
        "scripted"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        self.seen_requests.lock().unwrap().push(req);
        Ok(self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(LlmResponse {
                model_id: "m".into(),
                assistant_text: "done".into(),
                reasoning: None,
                tool_calls: vec![],
                usage: TokenUsage::default(),
                finish_reason: FinishReason::Stop,
            }))
    }
}

fn default_cfg() -> HarnessConfigSnapshot {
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

#[tokio::test]
async fn scenario1_sigkill_unclosed_tool_call_enters_indeterminate_recovery() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let provider = Arc::new(ScriptedProvider::new(vec![]));
    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(1_000_000))),
        default_config: default_cfg(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });

    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_crash")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    // ~keep 模拟崩溃瞬间：TurnStarted + ToolCallPlanned(ExternalSideEffect) 已落盘，无闭合事实。
    let corr = CorrelationId::from("corr_crash");
    engine
        .commit_fact(AppendFactCommand {
            thread_id: th.thread_id.clone(),
            expected_thread_seq: th.head_thread_seq,
            fact_id: FactId::from("f_ts"),
            schema_version: 1,
            causation_id: None,
            correlation_id: corr.clone(),
            idempotency_key: None,
            created_at_ms: 1_000_001,
            payload: Fact::TurnStarted {
                initial_checkpoint_id: None,
            },
        })
        .await
        .unwrap();
    engine
        .commit_fact(AppendFactCommand {
            thread_id: th.thread_id.clone(),
            expected_thread_seq: th.head_thread_seq + 1,
            fact_id: FactId::from("f_plan"),
            schema_version: 1,
            causation_id: None,
            correlation_id: corr,
            idempotency_key: Some(IdempotencyKey::from("plan:th_crash:tc_7")),
            created_at_ms: 1_000_002,
            payload: Fact::ToolCallPlanned {
                step_index: 0,
                tool_call_id: ToolCallId::from("tc_7"),
                wire_name: "bash".into(),
                plugin_id: "builtin".into(),
                tool_version: "1.0.0".into(),
                side_effect: SideEffectClass::ExternalSideEffect,
                idempotent_hint: false,
                arguments: PayloadOrCas::Inline {
                    text: "{\"cmd\":\"./migrate.sh\"}".into(),
                },
            },
        })
        .await
        .unwrap();

    let report = engine.reconcile_on_boot().await.unwrap();
    assert_eq!(report.marked_indeterminate, 1);

    // ~keep 再次重启重入必须幂等，不得重复创建决策请求。
    let report2 = engine.reconcile_on_boot().await.unwrap();
    assert_eq!(report2.marked_indeterminate, 0);

    // ~keep 未裁决前必须拒绝新输入。
    let blocked = engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "try continue".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await;
    assert!(matches!(blocked, Err(CoreError::ThreadBlocked { .. })));

    let pending = store
        .list_pending_decisions(Some(&th.thread_id))
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].request_kind,
        DecisionRequestKind::IndeterminateRecovery
    );

    let res = engine
        .resolve_decision(
            &pending[0].decision_token,
            DecisionOutcome::RecoveryResolved {
                resolution: RecoveryResolution::MarkCompleted {
                    summary: "human confirmed migration ran".into(),
                },
            },
            Some("user".into()),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(res, ResolveDecisionOutcome::RecoveryApplied);
    assert_eq!(
        store
            .get_thread(&th.thread_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        ThreadStatus::Idle
    );
}

#[tokio::test]
async fn scenario3_two_phase_catchup_50_facts_and_compaction_zero_drop_zero_dup() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider: Arc::new(ScriptedProvider::new(vec![])),
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(2_000_000))),
        default_config: default_cfg(),
        // ~keep 故意把环形缓冲设小（16），同时验证 Lagged 溢出回库追平能力。
        fact_bus_capacity: 16,
        delta_bus_capacity: 32,
        retry_base_backoff: Duration::ZERO,
    });

    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_catchup")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let baseline_global_seq = store
        .read_from_global_seq(0, 100)
        .await
        .unwrap()
        .last()
        .unwrap()
        .global_seq;

    // ~keep 模拟断线期间写入 48 条普通事实 + 1 次 Epoch 压缩（产生 Compacted + Opened 共 50 条）。
    let corr = CorrelationId::from("corr_offline");
    for i in 0..48u32 {
        let cur = store.get_thread(&th.thread_id).await.unwrap().unwrap();
        engine
            .commit_fact(AppendFactCommand {
                thread_id: th.thread_id.clone(),
                expected_thread_seq: cur.head_thread_seq,
                fact_id: FactId::from(format!("f_off_{i}")),
                schema_version: 1,
                causation_id: None,
                correlation_id: corr.clone(),
                idempotency_key: None,
                created_at_ms: 2_000_000 + i64::from(i),
                payload: Fact::UserInputAccepted {
                    content: PayloadOrCas::Inline {
                        text: format!("msg {i}"),
                    },
                    attachments: vec![],
                    source: "test".into(),
                },
            })
            .await
            .unwrap();
    }
    engine
        .compact_active_epoch(
            &th.thread_id,
            &corr,
            CompactionStrategy::SummaryAndRehydrate,
            "compacted handoff summary",
            EpochRollup {
                goal: "retained goal".into(),
                ..Default::default()
            },
            10_000,
            2_000,
        )
        .await
        .unwrap();

    // ~keep 客户端重连的同时，服务端并发继续提交 5 条实时事实。
    let mut rx = engine.subscribe_catchup(baseline_global_seq, Some(th.thread_id.clone()), 128);
    for j in 0..5u32 {
        let cur = store.get_thread(&th.thread_id).await.unwrap().unwrap();
        engine
            .commit_fact(AppendFactCommand {
                thread_id: th.thread_id.clone(),
                expected_thread_seq: cur.head_thread_seq,
                fact_id: FactId::from(format!("f_live_{j}")),
                schema_version: 1,
                causation_id: None,
                correlation_id: corr.clone(),
                idempotency_key: None,
                created_at_ms: 2_100_000 + i64::from(j),
                payload: Fact::UserInputAccepted {
                    content: PayloadOrCas::Inline {
                        text: format!("live {j}"),
                    },
                    attachments: vec![],
                    source: "test".into(),
                },
            })
            .await
            .unwrap();
    }

    let mut received = Vec::new();
    for _ in 0..55 {
        let env = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("recv timeout")
            .expect("channel open");
        received.push(env);
    }

    // ~keep 严格验证 global_seq 连续递增：无丢帧、无重复、且包含 ContextEpochCompacted。
    for (idx, env) in received.iter().enumerate() {
        assert_eq!(env.global_seq, baseline_global_seq + 1 + idx as u64);
    }
    assert!(
        received
            .iter()
            .any(|e| matches!(e.payload, Fact::ContextEpochCompacted { .. }))
    );
}

struct BashTool {
    descriptor: ToolDescriptor,
    started_notify: Arc<Notify>,
}

#[async_trait]
impl Tool for BashTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let script = arguments["script"].as_str().unwrap_or("").to_owned();
        let (exec_tx, mut exec_rx) = mpsc::channel::<EphemeralExecDelta>(64);
        let started = Arc::clone(&self.started_notify);
        let fwd_delta = ctx.delta_tx.clone();
        let tid = ctx.thread_id.clone();
        let corr = ctx.correlation_id.clone();
        let tcid = ctx.tool_call_id.clone();
        let fwd = tokio::spawn(async move {
            while let Some(d) = exec_rx.recv().await {
                if d.chunk.contains("GRANDCHILD_READY") {
                    started.notify_one();
                }
                let _ = fwd_delta
                    .send(EphemeralDelta::ToolOutputChunk {
                        thread_id: tid.clone(),
                        correlation_id: corr.clone(),
                        tool_call_id: tcid.clone(),
                        stream: d.stream,
                        chunk: d.chunk,
                        offset_bytes: d.offset_bytes,
                    })
                    .await;
            }
        });

        let outcome = ctx
            .exec_driver
            .execute(
                ExecRequest {
                    idempotency_key: ctx.exec_idempotency_key,
                    thread_id: ctx.thread_id,
                    project_root: ctx.effective_project_root.clone(),
                    command: CommandSpec::Shell { script },
                    cwd: ctx.effective_project_root,
                    env: BTreeMap::new(),
                    timeout: Duration::from_secs(30),
                    trace_ctx: TraceContext {
                        correlation_id: ctx.correlation_id,
                        causation_id: None,
                    },
                },
                exec_tx,
                ctx.cancel,
            )
            .await
            .map_err(|e| ToolError::Execution(e.to_string()))?;
        let _ = fwd.await;

        match outcome {
            ExecOutcome::Completed(r) => Ok(ToolExecOutput::Completed {
                is_error: r.exit_code != Some(0),
                output: materialize_exec_output(&ctx.exec_driver, &ctx.cas, &r)
                    .await
                    .map_err(|e| ToolError::Execution(e.to_string()))?,
                exit_code: r.exit_code,
            }),
            ExecOutcome::Aborted(r) => Ok(ToolExecOutput::Aborted {
                reason: AbortReason::Cancelled,
                partial_output: Some(
                    materialize_exec_output(&ctx.exec_driver, &ctx.cas, &r)
                        .await
                        .map_err(|e| ToolError::Execution(e.to_string()))?,
                ),
            }),
            ExecOutcome::NeedsDecision(esc) => Ok(ToolExecOutput::NeedsDecision(esc)),
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn scenario4_cancel_reaps_grandchild_process_group_and_records_partial_side_effects() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let started = Arc::new(Notify::new());
    let pid_file = dir.path().join("grandchild.pid");
    let out_file = dir.path().join("partial.txt");

    let script = format!(
        "( echo $$ > '{}' ; echo 'written-by-grandchild' > '{}' ; echo GRANDCHILD_READY ; while true; do sleep 0.2; done ) & wait",
        pid_file.display(),
        out_file.display(),
    );

    let provider = Arc::new(ScriptedProvider::new(vec![LlmResponse {
        model_id: "m".into(),
        assistant_text: "running bash".into(),
        reasoning: None,
        tool_calls: vec![ProviderToolCall {
            tool_call_id: ToolCallId::from("tc_pg"),
            wire_name: "bash".into(),
            arguments_json: serde_json::json!({ "script": script }).to_string(),
        }],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::ToolUse,
    }]));

    let exec_driver = Arc::new(
        DirectLocalExecutor::new(store.clone()).with_cancel_grace(Duration::from_millis(150)),
    );
    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: Some(exec_driver),
        decision_gate: None,
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: None,
        default_config: default_cfg(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });

    engine.register_tool(Arc::new(BashTool {
        descriptor: ToolDescriptor {
            plugin_id: "builtin".into(),
            wire_name: "bash".into(),
            version: "1.0.0".into(),
            schema_digest: "d".into(),
            description: "run bash".into(),
            json_schema: serde_json::json!({"type":"object"}),
            side_effect: SideEffectClass::ExternalSideEffect,
            idempotent_hint: false,
        },
        started_notify: Arc::clone(&started),
    }));

    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_cancel")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "run long tree".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("grandchild should start");

    let gc_pid: i32 = fs::read_to_string(&pid_file)
        .expect("pid file")
        .trim()
        .parse()
        .expect("valid pid");

    let cancelled = engine.cancel_turn(&th.thread_id).await.unwrap();
    assert!(cancelled);

    // ~keep 验证孙进程已被 killpg 彻底清除（kill(pid, 0) 返回 ESRCH）。
    let alive = unsafe { libc::kill(gc_pid, 0) == 0 };
    assert!(!alive, "grandchild pid {gc_pid} must be reaped");

    let facts = store
        .read_thread_facts(&th.thread_id, 0, 200)
        .await
        .unwrap();
    let decoded: Vec<Fact> = facts
        .into_iter()
        .map(|f| serde_json::from_value(f.payload_json).unwrap())
        .collect();
    assert!(
        decoded
            .iter()
            .any(|f| matches!(f, Fact::ToolCallAborted { .. }))
    );
    let cancel_fact = decoded
        .iter()
        .find_map(|f| match f {
            Fact::TurnCancelled {
                partial_side_effects,
                ..
            } => Some(partial_side_effects),
            _ => None,
        })
        .expect("TurnCancelled must be persisted");
    let diff = cancel_fact.as_ref().expect("partial diff recorded");
    assert!(diff.added.contains(&PathBuf::from("partial.txt")));
}

struct ConfigurableGate {
    policy_hash: Mutex<String>,
    suspend_next: Mutex<bool>,
    clock: Arc<ManualClock>,
}

#[async_trait]
impl DecisionGate for ConfigurableGate {
    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok(self.policy_hash.lock().unwrap().clone())
    }

    async fn evaluate(&self, req: GateRequest) -> Result<GateVerdict, GateError> {
        let mut suspend = self.suspend_next.lock().unwrap();
        let hash = self.policy_hash.lock().unwrap().clone();
        if *suspend {
            *suspend = false;
            return Ok(GateVerdict::Suspend(EscalationRequest {
                decision_token: DecisionToken::from(format!("dec_{}", uuid::Uuid::now_v7())),
                policy_hash: hash,
                request_kind: DecisionRequestKind::ToolExecution,
                violation_summary: req.summary,
                suggested_grant: None,
                expires_at_ms: self.clock.now_ms() + 48 * 3600 * 1000,
            }));
        }
        Ok(GateVerdict::Allow { policy_hash: hash })
    }

    async fn verify_resume(
        &self,
        pending: &PendingDecisionProjection,
        outcome: &DecisionOutcome,
        current_policy_hash: &str,
        now_ms: i64,
        budget_remaining: bool,
    ) -> Result<ResumeVerification, GateError> {
        Ok(default_verify_resume(
            pending,
            outcome,
            current_policy_hash,
            now_ms,
            budget_remaining,
        ))
    }
}

struct RecordingWriteTool {
    descriptor: ToolDescriptor,
    seen_exec_keys: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl Tool for RecordingWriteTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        self.seen_exec_keys
            .lock()
            .unwrap()
            .push(ctx.exec_idempotency_key.0);
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::Inline {
                text: "write-ok".into(),
            },
            exit_code: Some(0),
        })
    }
}

#[tokio::test]
async fn scenario5_decision_gate_24h_suspend_policy_hash_check_and_attempt_increment() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let clock = Arc::new(ManualClock::new(10_000_000));
    let gate = Arc::new(ConfigurableGate {
        policy_hash: Mutex::new("policy_v1".into()),
        suspend_next: Mutex::new(true),
        clock: Arc::clone(&clock),
    });
    let seen_keys = Arc::new(Mutex::new(Vec::new()));

    let provider = Arc::new(ScriptedProvider::new(vec![
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "call write".into(),
            reasoning: None,
            tool_calls: vec![ProviderToolCall {
                tool_call_id: ToolCallId::from("tc_w1"),
                wire_name: "write_op".into(),
                arguments_json: "{}".into(),
            }],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::ToolUse,
        },
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "all done after approval".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
    ]));

    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: Some(gate.clone()),
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(clock.clone()),
        default_config: default_cfg(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });

    engine.register_tool(Arc::new(RecordingWriteTool {
        descriptor: ToolDescriptor {
            plugin_id: "builtin".into(),
            wire_name: "write_op".into(),
            version: "1.0.0".into(),
            schema_digest: "d".into(),
            description: "write".into(),
            json_schema: serde_json::json!({"type":"object"}),
            side_effect: SideEffectClass::ProjectWrite,
            idempotent_hint: false,
        },
        seen_exec_keys: Arc::clone(&seen_keys),
    }));

    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_gate")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "do write".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine.wait_turn_idle(&th.thread_id).await;

    assert_eq!(
        store
            .get_thread(&th.thread_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        ThreadStatus::WaitingDecision
    );
    let pending = store
        .list_pending_decisions(Some(&th.thread_id))
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    let token = pending[0].decision_token.clone();

    // ~keep 快进 24 小时后唤醒：策略未变，批准放行，ToolCallPlanned 不重复写，执行幂等键递增至 attempt:2。
    clock.advance_ms(24 * 3600 * 1000);
    let resumed = engine
        .resolve_decision(
            &token,
            DecisionOutcome::Approved { grant: None },
            Some("tui".into()),
            None,
            None,
        )
        .await
        .unwrap();
    assert!(matches!(resumed, ResolveDecisionOutcome::Resumed { .. }));
    engine.wait_turn_idle(&th.thread_id).await;

    assert_eq!(seen_keys.lock().unwrap().as_slice(), &["tc_w1:attempt:2"]);
    let facts = store
        .read_thread_facts(&th.thread_id, 0, 100)
        .await
        .unwrap();
    let planned_count = facts
        .iter()
        .filter(|f| f.fact_type == "tool.call_planned")
        .count();
    assert_eq!(
        planned_count, 1,
        "ToolCallPlanned must not be duplicated on resume"
    );

    // ~keep 再次挂起并在期间修改策略哈希 -> 唤醒时必须拒绝并落盘 Invalidated。
    *gate.suspend_next.lock().unwrap() = true;
    let th2 = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_gate_drift")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    let provider2 = Arc::new(ScriptedProvider::new(vec![LlmResponse {
        model_id: "m".into(),
        assistant_text: "call write".into(),
        reasoning: None,
        tool_calls: vec![ProviderToolCall {
            tool_call_id: ToolCallId::from("tc_w2"),
            wire_name: "write_op".into(),
            arguments_json: "{}".into(),
        }],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::ToolUse,
    }]));
    let engine2 = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: Some(gate.clone()),
        provider: provider2,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(clock.clone()),
        default_config: default_cfg(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });
    engine2.register_tool(Arc::new(RecordingWriteTool {
        descriptor: ToolDescriptor {
            plugin_id: "builtin".into(),
            wire_name: "write_op".into(),
            version: "1.0.0".into(),
            schema_digest: "d".into(),
            description: "write".into(),
            json_schema: serde_json::json!({"type":"object"}),
            side_effect: SideEffectClass::ProjectWrite,
            idempotent_hint: false,
        },
        seen_exec_keys: Arc::clone(&seen_keys),
    }));
    engine2
        .submit_input(SubmitInputRequest {
            thread_id: th2.thread_id.clone(),
            content: "do write 2".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine2.wait_turn_idle(&th2.thread_id).await;

    let p2 = store
        .list_pending_decisions(Some(&th2.thread_id))
        .await
        .unwrap();
    *gate.policy_hash.lock().unwrap() = "policy_v2_tighter".into();
    let drift = engine2
        .resolve_decision(
            &p2[0].decision_token,
            DecisionOutcome::Approved { grant: None },
            Some("web".into()),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        drift,
        ResolveDecisionOutcome::Rejected {
            status: "policy_changed".into()
        }
    );
}

#[test]
fn upcaster_chains_versions_and_degrades_unknown_non_critical_facts() {
    let mut reg = UpcasterRegistry::new();
    reg.register("user.input_accepted", 0, 1, |mut v| {
        if let Some(obj) = v.as_object_mut() {
            obj.entry("source")
                .or_insert_with(|| serde_json::json!("legacy"));
        }
        Ok(v)
    });

    let old_stored = StoredFact {
        global_seq: 1,
        thread_id: ThreadId::from("th_u"),
        thread_seq: 1,
        fact_id: FactId::from("f_u1"),
        fact_type: "user.input_accepted".into(),
        schema_version: 0,
        causation_id: None,
        correlation_id: CorrelationId::from("c_u"),
        idempotency_key: None,
        created_at_ms: 0,
        payload_json: serde_json::json!({
            "kind": "user_input_accepted",
            "content": { "storage": "inline", "text": "hi" }
        }),
        cas_refs: vec![],
    };
    let upgraded = reg.decode(old_stored).unwrap();
    assert_eq!(upgraded.schema_version, 1);
    assert!(matches!(
        upgraded.payload,
        Fact::UserInputAccepted { ref source, .. } if source == "legacy"
    ));

    let unknown_non_critical = StoredFact {
        global_seq: 2,
        thread_id: ThreadId::from("th_u"),
        thread_seq: 2,
        fact_id: FactId::from("f_u2"),
        fact_type: "future.metric_hint".into(),
        schema_version: 9,
        causation_id: None,
        correlation_id: CorrelationId::from("c_u"),
        idempotency_key: None,
        created_at_ms: 0,
        payload_json: serde_json::json!({"kind": "future_metric_hint", "value": 42}),
        cas_refs: vec![],
    };
    let degraded = reg.decode(unknown_non_critical).unwrap();
    assert!(matches!(
        degraded.payload,
        Fact::ExtensionFact {
            critical: false,
            ..
        }
    ));

    let unknown_critical = StoredFact {
        global_seq: 3,
        thread_id: ThreadId::from("th_u"),
        thread_seq: 3,
        fact_id: FactId::from("f_u3"),
        fact_type: "future.critical_state".into(),
        schema_version: 9,
        causation_id: None,
        correlation_id: CorrelationId::from("c_u"),
        idempotency_key: None,
        created_at_ms: 0,
        payload_json: serde_json::json!({"kind": "future_critical_state", "critical": true}),
        cas_refs: vec![],
    };
    assert!(matches!(
        reg.decode(unknown_critical),
        Err(UpcastError::UnknownCriticalFact { .. })
    ));
}

#[tokio::test]
async fn hook_on_turn_settling_persists_extension_fact_and_feeds_back_to_model() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let marker = dir.path().join("pass_next");

    let mut cfg = default_cfg();
    cfg.hooks.push(HookSpec {
        id: "verify_marker".into(),
        trigger: HookTrigger::OnTurnSettling,
        // ~keep 第一次执行失败并创建 marker，第二次执行通过，验证先落盘 ExtensionFact 再续跑。
        command: format!(
            "if [ -f '{}' ]; then echo ok; exit 0; else touch '{}'; echo 'verify failed' >&2; exit 1; fi",
            marker.display(),
            marker.display()
        ),
        timeout_ms: 5_000,
        on_failure: HookFailureMode::FeedBackToModel,
    });

    let provider = Arc::new(ScriptedProvider::new(vec![
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "attempt 1".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
        LlmResponse {
            model_id: "m".into(),
            assistant_text: "attempt 2 fixed".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        },
    ]));

    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider: provider.clone(),
        projector: None,
        hooks: None,
        upcasters: None,
        clock: None,
        default_config: cfg,
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });

    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_hook")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "finish task".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine.wait_turn_idle(&th.thread_id).await;

    let reqs = provider.seen_requests.lock().unwrap();
    assert_eq!(
        reqs.len(),
        2,
        "model must run a second step after hook failure"
    );
    assert!(
        reqs[1]
            .messages
            .iter()
            .any(|m| matches!(m, ProviderMessage::ReadOnlyHistoricalFact { label, .. } if label == "hook:on_turn_settling")),
        "second step projection must see persisted hook ExtensionFact"
    );
}

struct BlockingFirstStepProvider {
    step_started: Arc<Notify>,
    release_step: Arc<Notify>,
    seen_requests: Mutex<Vec<LlmRequest>>,
    calls: AtomicUsize,
}

#[async_trait]
impl ModelProvider for BlockingFirstStepProvider {
    fn provider_id(&self) -> &str {
        "blocking_steer"
    }

    async fn complete(
        &self,
        req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        let idx = self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen_requests.lock().unwrap().push(req);
        if idx == 0 {
            self.step_started.notify_one();
            self.release_step.notified().await;
        }
        Ok(LlmResponse {
            model_id: "m".into(),
            assistant_text: format!("reply {idx}"),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage::default(),
            finish_reason: FinishReason::Stop,
        })
    }
}

#[tokio::test]
async fn running_state_steer_queues_input_and_commits_on_next_step_boundary() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let step_started = Arc::new(Notify::new());
    let release_step = Arc::new(Notify::new());
    let provider = Arc::new(BlockingFirstStepProvider {
        step_started: Arc::clone(&step_started),
        release_step: Arc::clone(&release_step),
        seen_requests: Mutex::new(Vec::new()),
        calls: AtomicUsize::new(0),
    });

    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider: provider.clone(),
        projector: None,
        hooks: None,
        upcasters: None,
        clock: None,
        default_config: default_cfg(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });

    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_steer")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    let first = engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "initial task".into(),
            attachments: vec![],
            source: "tui".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert!(matches!(first, SubmitInputOutcome::TurnStarted { .. }));

    step_started.notified().await;

    // ~keep Running 态新输入不开启并行 Turn，而是进入 steer 队列并在下一步边界落盘投影。
    let steered = engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "steer instruction".into(),
            attachments: vec![],
            source: "tui".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert!(matches!(steered, SubmitInputOutcome::QueuedSteer { .. }));

    release_step.notify_one();
    engine.wait_turn_idle(&th.thread_id).await;

    let reqs = provider.seen_requests.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[1].messages.iter().any(
        |m| matches!(m, ProviderMessage::User { content, .. } if content == "steer instruction")
    ));
}

#[tokio::test]
async fn max_steps_per_turn_one_completes_cleanly_when_final_answer_has_no_tools() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let mut cfg = default_cfg();
    cfg.budget.max_steps_per_turn = 1;

    let provider = Arc::new(ScriptedProvider::new(vec![LlmResponse {
        model_id: "m".into(),
        assistant_text: "direct final answer".into(),
        reasoning: None,
        tool_calls: vec![],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::Stop,
    }]));

    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: None,
        default_config: cfg,
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });

    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_one_step")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "hi".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine.wait_turn_idle(&th.thread_id).await;

    let facts = store
        .read_thread_facts(&th.thread_id, 0, 100)
        .await
        .unwrap();
    assert!(facts.iter().any(|f| f.fact_type == "turn.completed"));
    assert!(!facts.iter().any(|f| f.fact_type == "budget.exhausted"));
}

#[tokio::test]
async fn denied_decision_closes_turn_with_cancelled_and_aborts_unclosed_sibling_tools() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let gate = Arc::new(ConfigurableGate {
        policy_hash: Mutex::new("policy_v1".into()),
        suspend_next: Mutex::new(true),
        clock: Arc::clone(&clock),
    });

    let provider = Arc::new(ScriptedProvider::new(vec![LlmResponse {
        model_id: "m".into(),
        assistant_text: "run two tools".into(),
        reasoning: None,
        tool_calls: vec![
            ProviderToolCall {
                tool_call_id: ToolCallId::from("tc_1"),
                wire_name: "write_a".into(),
                arguments_json: "{}".into(),
            },
            ProviderToolCall {
                tool_call_id: ToolCallId::from("tc_2"),
                wire_name: "write_b".into(),
                arguments_json: "{}".into(),
            },
        ],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::ToolUse,
    }]));

    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: Some(gate),
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(clock),
        default_config: default_cfg(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });
    for name in ["write_a", "write_b"] {
        engine.register_tool(Arc::new(RecordingWriteTool {
            descriptor: ToolDescriptor {
                plugin_id: "builtin".into(),
                wire_name: name.into(),
                version: "1.0.0".into(),
                schema_digest: "d".into(),
                description: "write".into(),
                json_schema: serde_json::json!({"type": "object"}),
                side_effect: SideEffectClass::ProjectWrite,
                idempotent_hint: false,
            },
            seen_exec_keys: Arc::new(Mutex::new(Vec::new())),
        }));
    }

    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_deny_close")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();

    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "do writes".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine.wait_turn_idle(&th.thread_id).await;

    let pending = store
        .list_pending_decisions(Some(&th.thread_id))
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);

    let res = engine
        .resolve_decision(
            &pending[0].decision_token,
            DecisionOutcome::Denied,
            Some("user".into()),
            Some("nope".into()),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        res,
        ResolveDecisionOutcome::Rejected {
            status: "denied".into()
        }
    );

    let facts = store
        .read_thread_facts(&th.thread_id, 0, 100)
        .await
        .unwrap();
    let aborted_count = facts
        .iter()
        .filter(|f| f.fact_type == "tool.call_aborted")
        .count();
    assert_eq!(aborted_count, 2, "both tc_1 and sibling tc_2 must abort");
    assert!(
        facts.iter().any(|f| f.fact_type == "turn.cancelled"),
        "denied decision must close turn with TurnCancelled"
    );
    let proj = store.get_thread(&th.thread_id).await.unwrap().unwrap();
    assert_eq!(proj.status, ThreadStatus::Idle);
    assert!(proj.active_correlation_id.is_none());
}

#[tokio::test]
async fn direct_local_executor_streams_large_output_into_cas() {
    let dir = TempDir::new().unwrap();
    let cas = Arc::new(InMemoryStore::default());
    let exec = DirectLocalExecutor::new(cas.clone());
    let (delta_tx, _delta_rx) = mpsc::channel(64);
    let req = ExecRequest {
        idempotency_key: IdempotencyKey::from("large_stream:1"),
        thread_id: ThreadId::from("th_spill"),
        project_root: dir.path().to_path_buf(),
        command: CommandSpec::Shell {
            script: "python3 -c \"print('x' * 80000)\"".into(),
        },
        cwd: dir.path().to_path_buf(),
        env: BTreeMap::new(),
        timeout: Duration::from_secs(10),
        trace_ctx: TraceContext {
            correlation_id: CorrelationId::from("corr_spill"),
            causation_id: None,
        },
    };
    let outcome = exec
        .execute(req, delta_tx, CancellationToken::new())
        .await
        .unwrap();
    let ExecOutcome::Completed(receipt) = outcome else {
        panic!("expected Completed");
    };
    let Some(OutputSpill::CasRef(cas_ref)) = receipt.spill else {
        panic!("expected >64 KiB output to stream spill into CasRef");
    };
    assert!(cas_ref.byte_len > CAS_INLINE_THRESHOLD_BYTES as u64);
    let restored = cas.get_bytes(&cas_ref.blake3).await.unwrap().unwrap();
    assert_eq!(restored.len() as u64, cas_ref.byte_len);
}

struct CountingTool {
    descriptor: ToolDescriptor,
    calls: Arc<AtomicUsize>,
}

impl CountingTool {
    fn new(wire_name: &str, side_effect: SideEffectClass) -> (Self, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        (
            Self {
                descriptor: ToolDescriptor {
                    plugin_id: "test".into(),
                    wire_name: wire_name.into(),
                    version: "1.0.0".into(),
                    schema_digest: "test-digest".into(),
                    description: format!("test tool {wire_name}"),
                    json_schema: serde_json::json!({"type": "object"}),
                    side_effect,
                    idempotent_hint: true,
                },
                calls: Arc::clone(&calls),
            },
            calls,
        )
    }
}

#[async_trait]
impl Tool for CountingTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        _ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::Inline {
                text: "tool-ok".into(),
            },
            exit_code: Some(0),
        })
    }
}

struct FailingTool {
    descriptor: ToolDescriptor,
    calls: Arc<AtomicUsize>,
}

impl FailingTool {
    fn new(wire_name: &str, calls: Arc<AtomicUsize>) -> Self {
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "test".into(),
                wire_name: wire_name.into(),
                version: "1.0.0".into(),
                schema_digest: "test-digest".into(),
                description: format!("failing tool {wire_name}"),
                json_schema: serde_json::json!({"type": "object"}),
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
            },
            calls,
        }
    }
}

#[async_trait]
impl Tool for FailingTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        _ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ToolExecOutput::Completed {
            is_error: true,
            output: PayloadOrCas::Inline {
                text: "boom".into(),
            },
            exit_code: Some(1),
        })
    }
}

fn tool_call_reply(wire_name: &str, tool_call_id: &str) -> LlmResponse {
    LlmResponse {
        model_id: "test-model".into(),
        assistant_text: String::new(),
        reasoning: None,
        tool_calls: vec![ProviderToolCall {
            tool_call_id: ToolCallId::from(tool_call_id),
            wire_name: wire_name.into(),
            arguments_json: "{}".into(),
        }],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::ToolUse,
    }
}

fn final_reply(text: &str) -> LlmResponse {
    LlmResponse {
        model_id: "test-model".into(),
        assistant_text: text.into(),
        reasoning: None,
        tool_calls: vec![],
        usage: TokenUsage::default(),
        finish_reason: FinishReason::Stop,
    }
}

#[tokio::test]
async fn per_thread_config_and_tools_are_isolated_and_fall_back_to_global() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let provider = Arc::new(ScriptedProvider::new(vec![]));
    let mut cfg = default_cfg();
    cfg.model_id = "global-model".into();

    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(1_000_000))),
        default_config: cfg,
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });

    let (global_tool, _) = CountingTool::new("bash", SideEffectClass::ReadOnly);
    let (thread_tool, _) = CountingTool::new("read", SideEffectClass::ReadOnly);
    engine.register_tool(Arc::new(global_tool));

    let t1 = ThreadId::from("th_override");
    let t2 = ThreadId::from("th_global");
    let mut special = default_cfg();
    special.model_id = "special-model".into();
    engine.set_thread_config(&t1, special);
    engine.set_thread_tools(&t1, vec![Arc::new(thread_tool)]);

    assert_eq!(engine.effective_config(&t1).model_id, "special-model");
    assert_eq!(engine.effective_config(&t2).model_id, "global-model");
    assert_eq!(
        engine
            .list_tools_for(&t1)
            .iter()
            .map(|t| t.descriptor().wire_name.clone())
            .collect::<Vec<_>>(),
        vec!["read".to_owned()]
    );
    assert_eq!(
        engine
            .list_tools_for(&t2)
            .iter()
            .map(|t| t.descriptor().wire_name.clone())
            .collect::<Vec<_>>(),
        vec!["bash".to_owned()]
    );
    assert!(engine.resolve_tool_for(&t1, "read").is_some());
    assert!(engine.resolve_tool_for(&t1, "bash").is_none());
    assert!(engine.resolve_tool_for(&t2, "bash").is_some());
    assert!(engine.resolve_tool_for(&t2, "read").is_none());
    assert_eq!(
        engine
            .build_tool_manifest_for(&t1)
            .tools
            .iter()
            .map(|t| t.wire_name.as_str())
            .collect::<Vec<_>>(),
        vec!["read"]
    );
    assert_eq!(
        engine
            .build_tool_manifest_for(&t2)
            .tools
            .iter()
            .map(|t| t.wire_name.as_str())
            .collect::<Vec<_>>(),
        vec!["bash"]
    );
    assert!(!engine.decision_gate().inspects_read_only());

    for (tid, path) in [(&t1, "th_override"), (&t2, "th_global")] {
        engine
            .create_thread(CreateThreadRequest {
                thread_id: Some(tid.clone()),
                session_id: None,
                project_root: dir.path().join(path),
                worktree_path: None,
                parent_thread_id: None,
                fork_at_seq: None,
                title: None,
                initial_goal: None,
            })
            .await
            .unwrap();
    }
    let ep1 = store.get_active_epoch(&t1).await.unwrap().unwrap();
    let ep2 = store.get_active_epoch(&t2).await.unwrap().unwrap();
    assert_eq!(ep1.model_id, "special-model");
    assert_eq!(ep2.model_id, "global-model");
    assert_ne!(
        ep1.manifest.tool_manifest_hash,
        ep2.manifest.tool_manifest_hash
    );

    engine.clear_thread_config(&t1);
    engine.clear_thread_tools(&t1);
    assert_eq!(engine.effective_config(&t1).model_id, "global-model");
    assert!(engine.resolve_tool_for(&t1, "bash").is_some());
    assert!(engine.resolve_tool_for(&t1, "read").is_none());
}

#[tokio::test]
async fn auto_allow_gate_skips_read_only_tool_evaluation() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let provider = Arc::new(ScriptedProvider::new(vec![
        tool_call_reply("read", "tc_ro"),
        final_reply("done"),
    ]));
    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(1_000_000))),
        default_config: default_cfg(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });
    assert!(!AutoAllowGate::default().inspects_read_only());

    let (tool, calls) = CountingTool::new("read", SideEffectClass::ReadOnly);
    engine.register_tool(Arc::new(tool));
    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_ro")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "read it".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine.wait_turn_idle(&th.thread_id).await;

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let facts = store
        .read_thread_facts(&th.thread_id, 0, 200)
        .await
        .unwrap();
    assert!(!facts.iter().any(|f| matches!(
        f.payload_json.get("kind").and_then(|v| v.as_str()),
        Some("decision_requested")
    )));
    assert!(facts.iter().any(|f| {
        matches!(
            &f.payload_json["kind"],
            serde_json::Value::String(kind) if kind == "tool_call_completed"
        )
    }));
}

struct ReadOnlyDenyGate {
    reason: String,
    evaluations: Arc<AtomicUsize>,
}

#[async_trait]
impl DecisionGate for ReadOnlyDenyGate {
    fn inspects_read_only(&self) -> bool {
        true
    }

    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok("deny-policy".into())
    }

    async fn evaluate(&self, _req: GateRequest) -> Result<GateVerdict, GateError> {
        self.evaluations.fetch_add(1, Ordering::SeqCst);
        Ok(GateVerdict::Deny {
            reason: self.reason.clone(),
        })
    }

    async fn verify_resume(
        &self,
        pending: &PendingDecisionProjection,
        outcome: &DecisionOutcome,
        current_policy_hash: &str,
        now_ms: i64,
        budget_remaining: bool,
    ) -> Result<ResumeVerification, GateError> {
        Ok(default_verify_resume(
            pending,
            outcome,
            current_policy_hash,
            now_ms,
            budget_remaining,
        ))
    }
}

#[tokio::test]
async fn read_only_inspecting_gate_persists_deny_reason_into_tool_call_aborted() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let provider = Arc::new(ScriptedProvider::new(vec![
        tool_call_reply("read", "tc_denied"),
        final_reply("converged"),
    ]));
    let evaluations = Arc::new(AtomicUsize::new(0));
    let reason = "read-only quota reached; stop exploring and finish the task";
    let gate = Arc::new(ReadOnlyDenyGate {
        reason: reason.into(),
        evaluations: Arc::clone(&evaluations),
    });
    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: Some(gate),
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(1_000_000))),
        default_config: default_cfg(),
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });

    let (tool, calls) = CountingTool::new("read", SideEffectClass::ReadOnly);
    engine.register_tool(Arc::new(tool));
    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_deny_ro")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "explore forever".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine.wait_turn_idle(&th.thread_id).await;

    assert_eq!(evaluations.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let facts = store
        .read_thread_facts(&th.thread_id, 0, 200)
        .await
        .unwrap();
    let aborted = facts
        .iter()
        .find_map(|f| match &f.payload_json["kind"] {
            serde_json::Value::String(kind) if kind == "tool_call_aborted" => {
                Some(serde_json::from_value::<Fact>(f.payload_json.clone()).unwrap())
            }
            _ => None,
        })
        .expect("ToolCallAborted must be persisted");
    match aborted {
        Fact::ToolCallAborted {
            reason: abort_reason,
            partial_output,
            ..
        } => {
            assert_eq!(abort_reason, AbortReason::DecisionDenied);
            assert_eq!(
                partial_output.and_then(|p| match p {
                    PayloadOrCas::Inline { text } => Some(text),
                    PayloadOrCas::Cas(_) => None,
                }),
                Some(reason.to_owned())
            );
        }
        other => panic!("unexpected fact: {other:?}"),
    }
    assert!(facts.iter().any(|f| f.fact_type == "turn.completed"));
}

#[tokio::test]
async fn fuse_mid_batch_closes_unexecuted_tool_plans_as_aborted() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let mut cfg = default_cfg();
    cfg.budget.max_consecutive_failures = 1;
    let calls = Arc::new(AtomicUsize::new(0));
    let tool_calls = ["tc_1", "tc_2", "tc_3"]
        .into_iter()
        .map(|tc_id| ProviderToolCall {
            tool_call_id: ToolCallId::from(tc_id),
            wire_name: "fail".into(),
            arguments_json: "{}".into(),
        })
        .collect();
    let provider = Arc::new(ScriptedProvider::new(vec![LlmResponse {
        model_id: "test-model".into(),
        assistant_text: String::new(),
        reasoning: None,
        tool_calls,
        usage: TokenUsage::default(),
        finish_reason: FinishReason::ToolUse,
    }]));
    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(1_000_000))),
        default_config: cfg,
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });
    engine.register_tool(Arc::new(FailingTool::new("fail", Arc::clone(&calls))));
    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_fuse_batch")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "run batch".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine.wait_turn_idle(&th.thread_id).await;

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let facts = store
        .read_thread_facts(&th.thread_id, 0, 200)
        .await
        .unwrap();
    let decoded: Vec<Fact> = facts
        .iter()
        .map(|f| serde_json::from_value(f.payload_json.clone()).unwrap())
        .collect();
    let planned: HashSet<ToolCallId> = decoded
        .iter()
        .filter_map(|f| match f {
            Fact::ToolCallPlanned { tool_call_id, .. } => Some(tool_call_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        planned,
        ["tc_1", "tc_2", "tc_3"]
            .into_iter()
            .map(ToolCallId::from)
            .collect()
    );
    let aborted: HashSet<ToolCallId> = decoded
        .iter()
        .filter_map(|f| match f {
            Fact::ToolCallAborted { tool_call_id, .. } => Some(tool_call_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        aborted,
        ["tc_2", "tc_3"].into_iter().map(ToolCallId::from).collect()
    );
    assert!(decoded.iter().any(|f| matches!(
        f,
        Fact::ToolCallCompleted {
            tool_call_id,
            is_error: true,
            ..
        } if tool_call_id == &ToolCallId::from("tc_1")
    )));
    assert!(
        decoded
            .iter()
            .any(|f| matches!(f, Fact::BudgetExhausted { .. }))
    );
}

#[tokio::test]
async fn fuse_meter_uses_active_epoch_context_estimate() {
    let dir = TempDir::new().unwrap();
    let store = Arc::new(InMemoryStore::default());
    let mut cfg = default_cfg();
    cfg.budget.max_total_tokens = Some(3_000);
    let provider = Arc::new(ScriptedProvider::new(vec![
        LlmResponse {
            model_id: "test-model".into(),
            assistant_text: String::new(),
            reasoning: None,
            tool_calls: vec![ProviderToolCall {
                tool_call_id: ToolCallId::from("tc_ok"),
                wire_name: "ok".into(),
                arguments_json: "{}".into(),
            }],
            usage: TokenUsage {
                input_tokens: 1_000,
                output_tokens: 1_000,
                ..Default::default()
            },
            finish_reason: FinishReason::ToolUse,
        },
        LlmResponse {
            model_id: "test-model".into(),
            assistant_text: "done".into(),
            reasoning: None,
            tool_calls: vec![],
            usage: TokenUsage {
                input_tokens: 1_000,
                output_tokens: 1_000,
                ..Default::default()
            },
            finish_reason: FinishReason::Stop,
        },
    ]));
    let engine = CoreEngine::new(CoreDependencies {
        store: store.clone(),
        cas: store.clone(),
        snapshots: Arc::new(DirSnapshotMock::default()),
        exec_driver: None,
        decision_gate: None,
        provider,
        projector: None,
        hooks: None,
        upcasters: None,
        clock: Some(Arc::new(ManualClock::new(1_000_000))),
        default_config: cfg,
        fact_bus_capacity: 64,
        delta_bus_capacity: 64,
        retry_base_backoff: Duration::ZERO,
    });
    let (tool, _) = CountingTool::new("ok", SideEffectClass::ReadOnly);
    engine.register_tool(Arc::new(tool));
    let th = engine
        .create_thread(CreateThreadRequest {
            thread_id: Some(ThreadId::from("th_fuse_meter")),
            session_id: None,
            project_root: dir.path().to_path_buf(),
            worktree_path: None,
            parent_thread_id: None,
            fork_at_seq: None,
            title: None,
            initial_goal: None,
        })
        .await
        .unwrap();
    engine
        .submit_input(SubmitInputRequest {
            thread_id: th.thread_id.clone(),
            content: "two steps".into(),
            attachments: vec![],
            source: "test".into(),
            idempotency_key: None,
        })
        .await
        .unwrap();
    engine.wait_turn_idle(&th.thread_id).await;

    let facts = store
        .read_thread_facts(&th.thread_id, 0, 200)
        .await
        .unwrap();
    let meter = facts
        .iter()
        .find_map(|f| {
            serde_json::from_value::<Fact>(f.payload_json.clone())
                .ok()
                .and_then(|fact| match fact {
                    Fact::BudgetExhausted { meter, .. } => Some(meter),
                    _ => None,
                })
        })
        .expect("budget.exhausted fact must be persisted");
    assert_eq!(meter.total_input_tokens + meter.total_output_tokens, 4_000);
    assert_eq!(meter.active_context_tokens_est, 2_000);
}

#[tokio::test]
async fn direct_local_executor_bounds_drain_when_escaped_grandchild_holds_pipe() {
    use xylitol_core::defaults::PIPE_DRAIN_TIMEOUT;

    assert!(PIPE_DRAIN_TIMEOUT <= Duration::from_secs(2));
    let dir = TempDir::new().unwrap();
    let cas = Arc::new(InMemoryStore::default());
    let exec = DirectLocalExecutor::new(cas)
        .with_cancel_grace(Duration::from_millis(50))
        .with_pipe_drain_timeout(Duration::from_millis(150));
    let pid_file = dir.path().join("escaped.pid");
    let script = format!(
        "setsid bash -c 'echo $$ > \"{}\"; echo ESCAPED_READY; sleep 30' & wait",
        pid_file.display()
    );
    let (delta_tx, mut delta_rx) = mpsc::channel(64);
    let cancel = CancellationToken::new();
    let cancel_for_task = cancel.clone();
    let request = ExecRequest {
        idempotency_key: IdempotencyKey::from("escaped_pipe:1"),
        thread_id: ThreadId::from("th_escaped_pipe"),
        project_root: dir.path().to_path_buf(),
        command: CommandSpec::Shell { script },
        cwd: dir.path().to_path_buf(),
        env: BTreeMap::new(),
        timeout: Duration::from_secs(30),
        trace_ctx: TraceContext {
            correlation_id: CorrelationId::from("corr_escaped_pipe"),
            causation_id: None,
        },
    };
    let handle =
        tokio::spawn(async move { exec.execute(request, delta_tx, cancel_for_task).await });
    let mut ready = false;
    while !ready {
        let delta = tokio::time::timeout(Duration::from_secs(5), delta_rx.recv())
            .await
            .expect("escaped grandchild ready timeout")
            .expect("exec delta channel closed");
        ready = delta.chunk.contains("ESCAPED_READY");
    }
    cancel.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(3), handle)
        .await
        .expect("cancel must not block on escaped pipe holder")
        .expect("exec task join")
        .unwrap();
    assert!(matches!(outcome, ExecOutcome::Aborted(_)));

    if let Ok(raw_pid) = fs::read_to_string(&pid_file) {
        if let Ok(pid) = raw_pid.trim().parse::<i32>() {
            // ~keep 清理逃逸到新会话的孙进程组，避免测试残留后台 sleep。
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
    }
}
