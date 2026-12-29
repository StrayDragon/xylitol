//! 单全局 SQLite WAL 账本（单写者专用 OS 线程 + 短生命周期只读池）与 64 KiB BLAKE3/Zstd CAS 实现。

use crate::schema::{
    WalCheckpointStats, map_sql_err, open_reader_connection, open_writer_connection,
    run_wal_checkpoint,
};
use async_trait::async_trait;
use futures_util::StreamExt;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;
use xylitol_sdk::*;

const WRITER_CHANNEL_CAPACITY: usize = 256;
const MAX_READER_POOL_SIZE: usize = 6;
const ZSTD_LEVEL: i32 = 3;

/// 存储根目录与子目录布局（严禁写死 `/tmp`）。
#[derive(Debug, Clone)]
pub struct StoragePaths {
    pub root_dir: PathBuf,
    pub db_path: PathBuf,
    pub blobs_dir: PathBuf,
    pub tmp_dir: PathBuf,
}

impl StoragePaths {
    /// 基于给定根目录构造存储路径布局。
    pub fn from_root(root_dir: impl Into<PathBuf>) -> Self {
        let root_dir = root_dir.into();
        Self {
            db_path: root_dir.join("state.db"),
            blobs_dir: root_dir.join("blobs"),
            tmp_dir: root_dir.join("tmp"),
            root_dir,
        }
    }

    fn ensure_dirs(&self) -> Result<(), StorageError> {
        fs::create_dir_all(&self.root_dir).map_err(map_io_err)?;
        fs::create_dir_all(&self.blobs_dir).map_err(map_io_err)?;
        fs::create_dir_all(&self.tmp_dir).map_err(map_io_err)?;
        Ok(())
    }
}

struct ReadPool {
    db_path: PathBuf,
    idle: Mutex<Vec<Connection>>,
}

impl ReadPool {
    fn new(db_path: PathBuf) -> Self {
        Self {
            db_path,
            idle: Mutex::new(Vec::new()),
        }
    }

    fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let conn = {
            let mut guard = self.idle.lock().expect("read pool mutex poisoned");
            guard.pop()
        };
        let conn = match conn {
            Some(c) => c,
            None => open_reader_connection(&self.db_path)?,
        };
        let result = f(&conn);
        let mut guard = self.idle.lock().expect("read pool mutex poisoned");
        if guard.len() < MAX_READER_POOL_SIZE {
            guard.push(conn);
        }
        result
    }
}

struct CasBlobInsert {
    blake3_hash: String,
    storage_kind: &'static str,
    raw_byte_len: i64,
    stored_byte_len: i64,
    content_type: String,
    preview: String,
    inline_data: Option<Vec<u8>>,
    rel_path: Option<String>,
    created_at_ms: i64,
}

enum WriteOp {
    Append {
        cmd: Box<AppendFactCommand>,
        reply: oneshot::Sender<Result<AppendReceipt, StorageError>>,
    },
    AppendBatch {
        cmds: Vec<AppendFactCommand>,
        reply: oneshot::Sender<Result<Vec<AppendReceipt>, StorageError>>,
    },
    PutCasMeta {
        row: CasBlobInsert,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    AdvanceProjector {
        name: String,
        last_global_seq: u64,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    UpsertFts {
        thread_id: ThreadId,
        fact_id: FactId,
        global_seq: u64,
        source_kind: String,
        text: String,
        reply: oneshot::Sender<Result<(), StorageError>>,
    },
    MarkAndSweepGc {
        grace_period: Duration,
        reply: oneshot::Sender<Result<GcReport, StorageError>>,
    },
    WalCheckpoint {
        truncate: bool,
        reply: oneshot::Sender<Result<WalCheckpointStats, StorageError>>,
    },
}

/// 单全局 SQLite WAL 账本与 64 KiB 分层 CAS 存储实现。
#[derive(Clone)]
pub struct SqliteStorage {
    paths: Arc<StoragePaths>,
    writer_tx: mpsc::Sender<WriteOp>,
    readers: Arc<ReadPool>,
}

impl SqliteStorage {
    /// 打开存储底座：初始化 Schema、启动唯一单写者 OS 线程与短生命周期只读池。
    pub fn open(root_dir: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let paths = Arc::new(StoragePaths::from_root(root_dir));
        paths.ensure_dirs()?;

        // ~keep 先在当前线程完成建表与 WAL 模式初始化，确保后续只读连接立即可见最新 Schema。
        let writer_conn = open_writer_connection(&paths.db_path)?;
        let (writer_tx, mut writer_rx) = mpsc::channel::<WriteOp>(WRITER_CHANNEL_CAPACITY);
        let thread_paths = Arc::clone(&paths);

        std::thread::Builder::new()
            .name("xylitol-db-writer".to_owned())
            .spawn(move || {
                let mut conn = writer_conn;
                let mut writes_since_checkpoint: u32 = 0;
                while let Some(op) = writer_rx.blocking_recv() {
                    match op {
                        WriteOp::Append { cmd, reply } => {
                            let res = exec_append_batch(&mut conn, vec![*cmd])
                                .map(|mut v| v.pop().expect("single append returns one receipt"));
                            let _ = reply.send(res);
                            writes_since_checkpoint += 1;
                        }
                        WriteOp::AppendBatch { cmds, reply } => {
                            let res = exec_append_batch(&mut conn, cmds);
                            let _ = reply.send(res);
                            writes_since_checkpoint += 1;
                        }
                        WriteOp::PutCasMeta { row, reply } => {
                            let res = exec_put_cas_meta(&mut conn, &row);
                            let _ = reply.send(res);
                            writes_since_checkpoint += 1;
                        }
                        WriteOp::AdvanceProjector {
                            name,
                            last_global_seq,
                            reply,
                        } => {
                            let res = exec_advance_projector(&mut conn, &name, last_global_seq);
                            let _ = reply.send(res);
                        }
                        WriteOp::UpsertFts {
                            thread_id,
                            fact_id,
                            global_seq,
                            source_kind,
                            text,
                            reply,
                        } => {
                            let res = exec_upsert_fts(
                                &mut conn,
                                &thread_id,
                                &fact_id,
                                global_seq,
                                &source_kind,
                                &text,
                            );
                            let _ = reply.send(res);
                        }
                        WriteOp::MarkAndSweepGc {
                            grace_period,
                            reply,
                        } => {
                            let res =
                                exec_mark_and_sweep_gc(&mut conn, &thread_paths, grace_period);
                            let _ = reply.send(res);
                        }
                        WriteOp::WalCheckpoint { truncate, reply } => {
                            let res = run_wal_checkpoint(&conn, truncate);
                            let _ = reply.send(res);
                            writes_since_checkpoint = 0;
                        }
                    }

                    // ~keep 周期性执行非阻塞 PASSIVE checkpoint，避免高写入时 WAL 文件无限膨胀。
                    if writes_since_checkpoint >= 256 {
                        let _ = run_wal_checkpoint(&conn, false);
                        writes_since_checkpoint = 0;
                    }
                }
            })
            .map_err(map_io_err)?;

        Ok(Self {
            readers: Arc::new(ReadPool::new(paths.db_path.clone())),
            paths,
            writer_tx,
        })
    }

    /// 返回当前存储路径布局。
    pub fn paths(&self) -> &StoragePaths {
        &self.paths
    }

    /// 显式触发受控 WAL Checkpoint（用于空闲维护或运维监控）。
    pub async fn wal_checkpoint(&self, truncate: bool) -> Result<WalCheckpointStats, StorageError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.writer_tx
            .send(WriteOp::WalCheckpoint {
                truncate,
                reply: reply_tx,
            })
            .await
            .map_err(|_| StorageError::Backend("db writer thread closed".into()))?;
        reply_rx
            .await
            .map_err(|_| StorageError::Backend("db writer dropped reply".into()))?
    }

    async fn read_blocking<T, F>(&self, f: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, StorageError> + Send + 'static,
    {
        let readers = Arc::clone(&self.readers);
        tokio::task::spawn_blocking(move || readers.with_conn(f))
            .await
            .map_err(|err| StorageError::Backend(format!("read task join error: {err}")))?
    }

    async fn insert_cas_row(&self, row: CasBlobInsert) -> Result<(), StorageError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.writer_tx
            .send(WriteOp::PutCasMeta {
                row,
                reply: reply_tx,
            })
            .await
            .map_err(|_| StorageError::Backend("db writer thread closed".into()))?;
        reply_rx
            .await
            .map_err(|_| StorageError::Backend("db writer dropped reply".into()))?
    }
}

#[async_trait]
impl FactStore for SqliteStorage {
    async fn append(&self, cmd: AppendFactCommand) -> Result<AppendReceipt, StorageError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.writer_tx
            .send(WriteOp::Append {
                cmd: Box::new(cmd),
                reply: reply_tx,
            })
            .await
            .map_err(|_| StorageError::Backend("db writer thread closed".into()))?;
        reply_rx
            .await
            .map_err(|_| StorageError::Backend("db writer dropped reply".into()))?
    }

    async fn append_batch(
        &self,
        cmds: Vec<AppendFactCommand>,
    ) -> Result<Vec<AppendReceipt>, StorageError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.writer_tx
            .send(WriteOp::AppendBatch {
                cmds,
                reply: reply_tx,
            })
            .await
            .map_err(|_| StorageError::Backend("db writer thread closed".into()))?;
        reply_rx
            .await
            .map_err(|_| StorageError::Backend("db writer dropped reply".into()))?
    }

    async fn read_from_global_seq(
        &self,
        after_global_seq: u64,
        limit: usize,
    ) -> Result<Vec<StoredFact>, StorageError> {
        self.read_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT global_seq, thread_id, thread_seq, fact_id, fact_type, schema_version,
                            causation_id, correlation_id, idempotency_key, payload_json,
                            cas_refs_json, created_at_ms
                     FROM facts
                     WHERE global_seq > ?1
                     ORDER BY global_seq ASC
                     LIMIT ?2",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map(
                    params![after_global_seq as i64, limit as i64],
                    row_to_stored_fact,
                )
                .map_err(map_sql_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_sql_err)?);
            }
            Ok(out)
        })
        .await
    }

    async fn read_thread_facts(
        &self,
        thread_id: &ThreadId,
        after_thread_seq: u64,
        limit: usize,
    ) -> Result<Vec<StoredFact>, StorageError> {
        let thread_id = thread_id.clone();
        self.read_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT global_seq, thread_id, thread_seq, fact_id, fact_type, schema_version,
                            causation_id, correlation_id, idempotency_key, payload_json,
                            cas_refs_json, created_at_ms
                     FROM facts
                     WHERE thread_id = ?1 AND thread_seq > ?2
                     ORDER BY thread_seq ASC
                     LIMIT ?3",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map(
                    params![thread_id.as_str(), after_thread_seq as i64, limit as i64],
                    row_to_stored_fact,
                )
                .map_err(map_sql_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_sql_err)?);
            }
            Ok(out)
        })
        .await
    }

    async fn get_thread(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<ThreadProjection>, StorageError> {
        let thread_id = thread_id.clone();
        self.read_blocking(move |conn| query_thread(conn, &thread_id))
            .await
    }

    async fn list_threads(
        &self,
        filter: ThreadFilter,
    ) -> Result<Vec<ThreadProjection>, StorageError> {
        self.read_blocking(move |conn| {
            let limit = if filter.limit == 0 { 100 } else { filter.limit } as i64;
            let project_root = filter
                .project_root
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned());
            let session_id = filter.session_id.as_ref().map(|s| s.as_str().to_owned());
            let include_archived = i64::from(filter.include_archived);

            let mut stmt = conn
                .prepare(
                    "SELECT thread_id, session_id, project_root, worktree_path, parent_thread_id,
                            fork_at_seq, status, head_thread_seq, active_epoch_id,
                            active_correlation_id, last_checkpoint_id, total_input_tokens,
                            total_output_tokens, total_cached_tokens, total_cost_micros,
                            consecutive_failures, title, created_at_ms, updated_at_ms
                     FROM threads
                     WHERE (?1 IS NULL OR project_root = ?1)
                       AND (?2 IS NULL OR session_id = ?2)
                       AND (?3 = 1 OR status != 'archived')
                     ORDER BY updated_at_ms DESC
                     LIMIT ?4",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map(
                    params![project_root, session_id, include_archived, limit],
                    row_to_thread_projection,
                )
                .map_err(map_sql_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_sql_err)?);
            }
            Ok(out)
        })
        .await
    }

    async fn get_active_epoch(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<ContextEpochProjection>, StorageError> {
        let thread_id = thread_id.clone();
        self.read_blocking(move |conn| {
            conn.query_row(
                "SELECT epoch_id, thread_id, epoch_index, model_id, harness_config_hash,
                        tool_manifest_hash, handoff_cas_hash, rollup_json, start_seq, end_seq,
                        status, created_at_ms, closed_at_ms
                 FROM context_epochs
                 WHERE thread_id = ?1 AND status = 'active'",
                params![thread_id.as_str()],
                row_to_epoch_projection,
            )
            .optional()
            .map_err(map_sql_err)
        })
        .await
    }

    async fn get_pending_decision(
        &self,
        token: &DecisionToken,
    ) -> Result<Option<PendingDecisionProjection>, StorageError> {
        let token = token.clone();
        self.read_blocking(move |conn| {
            conn.query_row(
                "SELECT decision_token, thread_id, tool_call_id, request_fact_id, correlation_id,
                        policy_hash, request_kind, request_summary_json, status, expires_at_ms,
                        created_at_ms
                 FROM pending_decisions
                 WHERE decision_token = ?1",
                params![token.as_str()],
                row_to_pending_decision,
            )
            .optional()
            .map_err(map_sql_err)
        })
        .await
    }

    async fn list_pending_decisions(
        &self,
        thread_id: Option<&ThreadId>,
    ) -> Result<Vec<PendingDecisionProjection>, StorageError> {
        let thread_id = thread_id.cloned();
        self.read_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT decision_token, thread_id, tool_call_id, request_fact_id, correlation_id,
                            policy_hash, request_kind, request_summary_json, status, expires_at_ms,
                            created_at_ms
                     FROM pending_decisions
                     WHERE status = 'pending' AND (?1 IS NULL OR thread_id = ?1)
                     ORDER BY created_at_ms ASC",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map(
                    params![thread_id.as_ref().map(ThreadId::as_str)],
                    row_to_pending_decision,
                )
                .map_err(map_sql_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_sql_err)?);
            }
            Ok(out)
        })
        .await
    }

    async fn find_unclosed_tool_calls(
        &self,
        thread_id: Option<&ThreadId>,
    ) -> Result<Vec<UnclosedToolCall>, StorageError> {
        let thread_id = thread_id.cloned();
        self.read_blocking(move |conn| {
            // ~keep 仅扫描活跃或待恢复状态的 [[Thread]] 尾部（自最近 TurnStarted 起），避免全历史扫表。
            let mut thread_stmt = conn
                .prepare(
                    "SELECT thread_id FROM threads
                     WHERE status IN ('running', 'waiting_decision', 'needs_recovery')
                       AND (?1 IS NULL OR thread_id = ?1)",
                )
                .map_err(map_sql_err)?;
            let candidate_threads: Vec<String> = thread_stmt
                .query_map(params![thread_id.as_ref().map(ThreadId::as_str)], |row| {
                    row.get(0)
                })
                .map_err(map_sql_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sql_err)?;

            let mut unclosed = Vec::new();
            for tid in candidate_threads {
                let tail_start: i64 = conn
                    .query_row(
                        "SELECT COALESCE(MAX(thread_seq), 0)
                         FROM facts
                         WHERE thread_id = ?1 AND fact_type = 'turn.started'",
                        params![&tid],
                        |row| row.get(0),
                    )
                    .map_err(map_sql_err)?;

                let mut stmt = conn
                    .prepare(
                        "SELECT global_seq, thread_id, thread_seq, fact_id, fact_type, schema_version,
                                causation_id, correlation_id, idempotency_key, payload_json,
                                cas_refs_json, created_at_ms
                         FROM facts
                         WHERE thread_id = ?1
                           AND thread_seq >= ?2
                           AND fact_type IN ('tool.call_planned', 'tool.call_completed', 'tool.call_aborted')
                         ORDER BY thread_seq ASC",
                    )
                    .map_err(map_sql_err)?;

                let tail_facts: Vec<StoredFact> = stmt
                    .query_map(params![&tid, tail_start], row_to_stored_fact)
                    .map_err(map_sql_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_sql_err)?;

                let mut closed_ids: HashSet<ToolCallId> = HashSet::new();
                let mut planned_list: Vec<StoredFact> = Vec::new();
                for stored in tail_facts {
                    let fact: Fact = serde_json::from_value(stored.payload_json.clone())
                        .map_err(|e| StorageError::Backend(e.to_string()))?;
                    match fact {
                        Fact::ToolCallCompleted { tool_call_id, .. }
                        | Fact::ToolCallAborted { tool_call_id, .. } => {
                            closed_ids.insert(tool_call_id);
                        }
                        Fact::ToolCallPlanned { .. } => planned_list.push(stored),
                        _ => {}
                    }
                }

                for planned in planned_list {
                    let fact: Fact = serde_json::from_value(planned.payload_json.clone())
                        .map_err(|e| StorageError::Backend(e.to_string()))?;
                    if let Fact::ToolCallPlanned {
                        tool_call_id,
                        wire_name,
                        side_effect,
                        idempotent_hint,
                        ..
                    } = fact
                        && !closed_ids.contains(&tool_call_id)
                    {
                        let idempotency_key = planned.idempotency_key.clone().unwrap_or_else(|| {
                            IdempotencyKey::from(format!("{}:attempt:1", tool_call_id.as_str()))
                        });
                        unclosed.push(UnclosedToolCall {
                            thread_id: ThreadId::from(tid.clone()),
                            planned_fact: planned,
                            tool_call_id,
                            idempotency_key,
                            wire_name,
                            side_effect,
                            idempotent_hint,
                        });
                    }
                }
            }

            Ok(unclosed)
        })
        .await
    }

    async fn list_expired_decisions(
        &self,
        now_ms: i64,
    ) -> Result<Vec<PendingDecisionProjection>, StorageError> {
        self.read_blocking(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT decision_token, thread_id, tool_call_id, request_fact_id, correlation_id,
                            policy_hash, request_kind, request_summary_json, status, expires_at_ms,
                            created_at_ms
                     FROM pending_decisions
                     WHERE status = 'pending' AND expires_at_ms <= ?1
                     ORDER BY expires_at_ms ASC",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map(params![now_ms], row_to_pending_decision)
                .map_err(map_sql_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_sql_err)?);
            }
            Ok(out)
        })
        .await
    }

    async fn get_projector_checkpoint(&self, projector_name: &str) -> Result<u64, StorageError> {
        let name = projector_name.to_owned();
        self.read_blocking(move |conn| {
            let seq: Option<i64> = conn
                .query_row(
                    "SELECT last_global_seq FROM projector_checkpoints WHERE projector_name = ?1",
                    params![name],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_sql_err)?;
            Ok(seq.unwrap_or(0) as u64)
        })
        .await
    }

    async fn advance_projector_checkpoint(
        &self,
        projector_name: &str,
        last_global_seq: u64,
    ) -> Result<(), StorageError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.writer_tx
            .send(WriteOp::AdvanceProjector {
                name: projector_name.to_owned(),
                last_global_seq,
                reply: reply_tx,
            })
            .await
            .map_err(|_| StorageError::Backend("db writer thread closed".into()))?;
        reply_rx
            .await
            .map_err(|_| StorageError::Backend("db writer dropped reply".into()))?
    }

    async fn upsert_fts_entry(
        &self,
        thread_id: &ThreadId,
        fact_id: &FactId,
        global_seq: u64,
        source_kind: &str,
        text: &str,
    ) -> Result<(), StorageError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.writer_tx
            .send(WriteOp::UpsertFts {
                thread_id: thread_id.clone(),
                fact_id: fact_id.clone(),
                global_seq,
                source_kind: source_kind.to_owned(),
                text: truncate_for_fts(text).to_owned(),
                reply: reply_tx,
            })
            .await
            .map_err(|_| StorageError::Backend("db writer thread closed".into()))?;
        reply_rx
            .await
            .map_err(|_| StorageError::Backend("db writer dropped reply".into()))?
    }

    async fn search_fts(&self, query: &FtsQuery) -> Result<Vec<FtsHit>, StorageError> {
        let query = query.clone();
        self.read_blocking(move |conn| {
            let limit = if query.limit == 0 { 20 } else { query.limit } as i64;
            let mut stmt = conn
                .prepare(
                    "SELECT thread_id, fact_id, global_seq, source_kind,
                            snippet(memory_fts, 4, '[', ']', '...', 16),
                            bm25(memory_fts)
                     FROM memory_fts
                     WHERE memory_fts MATCH ?1
                       AND (?2 IS NULL OR thread_id = ?2)
                     ORDER BY bm25(memory_fts) ASC
                     LIMIT ?3",
                )
                .map_err(map_sql_err)?;
            let rows = stmt
                .query_map(
                    params![
                        query.query,
                        query.thread_id.as_ref().map(ThreadId::as_str),
                        limit
                    ],
                    |row| {
                        Ok(FtsHit {
                            thread_id: ThreadId::from(row.get::<_, String>(0)?),
                            fact_id: FactId::from(row.get::<_, String>(1)?),
                            global_seq: row.get::<_, i64>(2)? as u64,
                            source_kind: row.get(3)?,
                            snippet: row.get(4)?,
                            rank: row.get(5)?,
                        })
                    },
                )
                .map_err(map_sql_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(map_sql_err)?);
            }
            Ok(out)
        })
        .await
    }
}

#[async_trait]
impl CasStore for SqliteStorage {
    async fn put_bytes(&self, bytes: &[u8], content_type: &str) -> Result<CasRef, StorageError> {
        let raw_len = bytes.len();
        let hash = blake3::hash(bytes).to_hex().to_string();
        let (preview, truncated) = utf8_preview(bytes, CAS_PREVIEW_MAX_BYTES);
        let now_ms = current_time_ms();

        if raw_len <= CAS_INLINE_THRESHOLD_BYTES {
            self.insert_cas_row(CasBlobInsert {
                blake3_hash: hash.clone(),
                storage_kind: "inline",
                raw_byte_len: raw_len as i64,
                stored_byte_len: raw_len as i64,
                content_type: content_type.to_owned(),
                preview: preview.clone(),
                inline_data: Some(bytes.to_vec()),
                rel_path: None,
                created_at_ms: now_ms,
            })
            .await?;
        } else {
            let paths = Arc::clone(&self.paths);
            let data = bytes.to_vec();
            let hash_clone = hash.clone();
            let (rel_path, stored_len) = tokio::task::spawn_blocking(move || {
                write_zst_blob_atomic(&paths, &hash_clone, &data)
            })
            .await
            .map_err(|e| StorageError::Io(e.to_string()))??;

            self.insert_cas_row(CasBlobInsert {
                blake3_hash: hash.clone(),
                storage_kind: "disk_zst",
                raw_byte_len: raw_len as i64,
                stored_byte_len: stored_len as i64,
                content_type: content_type.to_owned(),
                preview: preview.clone(),
                inline_data: None,
                rel_path: Some(rel_path),
                created_at_ms: now_ms,
            })
            .await?;
        }

        Ok(CasRef {
            blake3: hash,
            byte_len: raw_len as u64,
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
        let mut hasher = blake3::Hasher::new();
        let mut preview_buf: Vec<u8> = Vec::new();
        let mut inline_buf: Vec<u8> = Vec::new();
        let mut total_bytes: u64 = 0;

        let mut spilled_tmp: Option<(PathBuf, zstd::stream::Encoder<'static, File>)> = None;

        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.map_err(|e| StorageError::Io(e.to_string()))?;
            if chunk.is_empty() {
                continue;
            }
            hasher.update(&chunk);
            total_bytes += chunk.len() as u64;

            if preview_buf.len() < CAS_PREVIEW_MAX_BYTES + 4 {
                let take = (CAS_PREVIEW_MAX_BYTES + 4 - preview_buf.len()).min(chunk.len());
                preview_buf.extend_from_slice(&chunk[..take]);
            }

            if let Some((_, ref mut encoder)) = spilled_tmp {
                encoder.write_all(&chunk).map_err(map_io_err)?;
            } else if inline_buf.len() + chunk.len() <= CAS_INLINE_THRESHOLD_BYTES {
                inline_buf.extend_from_slice(&chunk);
            } else {
                let tmp_path = self
                    .paths
                    .tmp_dir
                    .join(format!("{}.zst.part", Uuid::now_v7()));
                let file = File::create(&tmp_path).map_err(map_io_err)?;
                let mut encoder =
                    zstd::stream::Encoder::new(file, ZSTD_LEVEL).map_err(map_io_err)?;
                encoder.write_all(&inline_buf).map_err(map_io_err)?;
                encoder.write_all(&chunk).map_err(map_io_err)?;
                inline_buf.clear();
                spilled_tmp = Some((tmp_path, encoder));
            }
        }

        let hash = hasher.finalize().to_hex().to_string();
        let (preview, mut truncated) = utf8_preview(&preview_buf, CAS_PREVIEW_MAX_BYTES);
        if total_bytes > preview.len() as u64 {
            truncated = true;
        }
        let now_ms = current_time_ms();

        if let Some((tmp_path, encoder)) = spilled_tmp {
            let file = encoder.finish().map_err(map_io_err)?;
            file.sync_all().map_err(map_io_err)?;
            let stored_len = file.metadata().map_err(map_io_err)?.len();
            drop(file);

            let rel_path = promote_tmp_to_blob(&self.paths, &tmp_path, &hash)?;
            self.insert_cas_row(CasBlobInsert {
                blake3_hash: hash.clone(),
                storage_kind: "disk_zst",
                raw_byte_len: total_bytes as i64,
                stored_byte_len: stored_len as i64,
                content_type: content_type.to_owned(),
                preview: preview.clone(),
                inline_data: None,
                rel_path: Some(rel_path),
                created_at_ms: now_ms,
            })
            .await?;
        } else {
            self.insert_cas_row(CasBlobInsert {
                blake3_hash: hash.clone(),
                storage_kind: "inline",
                raw_byte_len: total_bytes as i64,
                stored_byte_len: total_bytes as i64,
                content_type: content_type.to_owned(),
                preview: preview.clone(),
                inline_data: Some(inline_buf),
                rel_path: None,
                created_at_ms: now_ms,
            })
            .await?;
        }

        Ok(CasRef {
            blake3: hash,
            byte_len: total_bytes,
            preview,
            content_type: content_type.to_owned(),
            truncated,
        })
    }

    async fn adopt_local_temp_file(
        &self,
        temp_path: &Path,
        expected_blake3: &str,
        already_zstd: bool,
        content_type: &str,
    ) -> Result<CasRef, StorageError> {
        let paths = Arc::clone(&self.paths);
        let temp_path = temp_path.to_path_buf();
        let expected = expected_blake3.to_owned();

        let (raw_bytes_opt, raw_len, preview, truncated, rel_and_stored) =
            tokio::task::spawn_blocking(move || -> Result<_, StorageError> {
                let mut hasher = blake3::Hasher::new();
                let mut preview_buf = Vec::new();
                let mut raw_len: u64 = 0;

                if already_zstd {
                    let file = File::open(&temp_path).map_err(map_io_err)?;
                    let mut decoder = zstd::stream::Decoder::new(file).map_err(map_io_err)?;
                    let mut inline_candidate = Vec::new();
                    let mut buf = [0u8; 8192];
                    loop {
                        let n = decoder.read(&mut buf).map_err(map_io_err)?;
                        if n == 0 {
                            break;
                        }
                        hasher.update(&buf[..n]);
                        raw_len += n as u64;
                        if preview_buf.len() < CAS_PREVIEW_MAX_BYTES + 4 {
                            let take = (CAS_PREVIEW_MAX_BYTES + 4 - preview_buf.len()).min(n);
                            preview_buf.extend_from_slice(&buf[..take]);
                        }
                        if raw_len <= CAS_INLINE_THRESHOLD_BYTES as u64 {
                            inline_candidate.extend_from_slice(&buf[..n]);
                        } else {
                            inline_candidate.clear();
                        }
                    }
                    let actual = hasher.finalize().to_hex().to_string();
                    if actual != expected {
                        return Err(StorageError::InvariantViolation(format!(
                            "temp file blake3 mismatch: expected {expected}, actual {actual}"
                        )));
                    }
                    let (preview, mut truncated) =
                        utf8_preview(&preview_buf, CAS_PREVIEW_MAX_BYTES);
                    if raw_len > preview.len() as u64 {
                        truncated = true;
                    }
                    if raw_len <= CAS_INLINE_THRESHOLD_BYTES as u64 {
                        let _ = fs::remove_file(&temp_path);
                        Ok((Some(inline_candidate), raw_len, preview, truncated, None))
                    } else {
                        let stored_len = fs::metadata(&temp_path).map_err(map_io_err)?.len();
                        let rel = promote_tmp_to_blob(&paths, &temp_path, &expected)?;
                        Ok((None, raw_len, preview, truncated, Some((rel, stored_len))))
                    }
                } else {
                    let mut file = File::open(&temp_path).map_err(map_io_err)?;
                    let mut raw_all = Vec::new();
                    file.read_to_end(&mut raw_all).map_err(map_io_err)?;
                    let actual = blake3::hash(&raw_all).to_hex().to_string();
                    if actual != expected {
                        return Err(StorageError::InvariantViolation(format!(
                            "temp file blake3 mismatch: expected {expected}, actual {actual}"
                        )));
                    }
                    let raw_len = raw_all.len() as u64;
                    let (preview, truncated) = utf8_preview(&raw_all, CAS_PREVIEW_MAX_BYTES);
                    let _ = fs::remove_file(&temp_path);
                    if raw_len <= CAS_INLINE_THRESHOLD_BYTES as u64 {
                        Ok((Some(raw_all), raw_len, preview, truncated, None))
                    } else {
                        let (rel, stored_len) = write_zst_blob_atomic(&paths, &expected, &raw_all)?;
                        Ok((None, raw_len, preview, truncated, Some((rel, stored_len))))
                    }
                }
            })
            .await
            .map_err(|e| StorageError::Io(e.to_string()))??;

        let now_ms = current_time_ms();
        match (raw_bytes_opt, rel_and_stored) {
            (Some(inline_data), None) => {
                self.insert_cas_row(CasBlobInsert {
                    blake3_hash: expected_blake3.to_owned(),
                    storage_kind: "inline",
                    raw_byte_len: raw_len as i64,
                    stored_byte_len: raw_len as i64,
                    content_type: content_type.to_owned(),
                    preview: preview.clone(),
                    inline_data: Some(inline_data),
                    rel_path: None,
                    created_at_ms: now_ms,
                })
                .await?;
            }
            (None, Some((rel_path, stored_len))) => {
                self.insert_cas_row(CasBlobInsert {
                    blake3_hash: expected_blake3.to_owned(),
                    storage_kind: "disk_zst",
                    raw_byte_len: raw_len as i64,
                    stored_byte_len: stored_len as i64,
                    content_type: content_type.to_owned(),
                    preview: preview.clone(),
                    inline_data: None,
                    rel_path: Some(rel_path),
                    created_at_ms: now_ms,
                })
                .await?;
            }
            _ => unreachable!("CAS adopt branch invariant"),
        }

        Ok(CasRef {
            blake3: expected_blake3.to_owned(),
            byte_len: raw_len,
            preview,
            content_type: content_type.to_owned(),
            truncated,
        })
    }

    async fn get_bytes(&self, blake3: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let hash = blake3.to_owned();
        let paths = Arc::clone(&self.paths);
        self.read_blocking(move |conn| {
            let row: Option<(String, Option<Vec<u8>>, Option<String>)> = conn
                .query_row(
                    "SELECT storage_kind, inline_data, rel_path FROM cas_blobs WHERE blake3_hash = ?1",
                    params![hash],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(map_sql_err)?;
            match row {
                None => Ok(None),
                Some((kind, Some(data), _)) if kind == "inline" => Ok(Some(data)),
                Some((kind, _, Some(rel))) if kind == "disk_zst" => {
                    let full = paths.blobs_dir.join(rel);
                    let file = File::open(&full).map_err(map_io_err)?;
                    let mut decoder = zstd::stream::Decoder::new(file).map_err(map_io_err)?;
                    let mut raw = Vec::new();
                    decoder.read_to_end(&mut raw).map_err(map_io_err)?;
                    Ok(Some(raw))
                }
                _ => Err(StorageError::Backend(
                    "corrupted cas_blobs storage_kind row".into(),
                )),
            }
        })
        .await
    }

    async fn exists(&self, blake3: &str) -> Result<bool, StorageError> {
        let hash = blake3.to_owned();
        self.read_blocking(move |conn| {
            let found: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM cas_blobs WHERE blake3_hash = ?1",
                    params![hash],
                    |r| r.get(0),
                )
                .optional()
                .map_err(map_sql_err)?;
            Ok(found.is_some())
        })
        .await
    }

    async fn mark_and_sweep_gc(&self, grace_period: Duration) -> Result<GcReport, StorageError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.writer_tx
            .send(WriteOp::MarkAndSweepGc {
                grace_period,
                reply: reply_tx,
            })
            .await
            .map_err(|_| StorageError::Backend("db writer thread closed".into()))?;
        reply_rx
            .await
            .map_err(|_| StorageError::Backend("db writer dropped reply".into()))?
    }
}

fn exec_append_batch(
    conn: &mut Connection,
    cmds: Vec<AppendFactCommand>,
) -> Result<Vec<AppendReceipt>, StorageError> {
    if cmds.is_empty() {
        return Ok(Vec::new());
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sql_err)?;
    let mut receipts = Vec::with_capacity(cmds.len());
    for cmd in cmds {
        receipts.push(append_one_in_tx(&tx, cmd)?);
    }
    tx.commit().map_err(map_sql_err)?;
    Ok(receipts)
}

fn append_one_in_tx(
    tx: &Transaction<'_>,
    cmd: AppendFactCommand,
) -> Result<AppendReceipt, StorageError> {
    cmd.payload.validate_inline_limits()?;

    // ~keep 幂等短路：先查 idempotency_key，若已存在直接原样返回，避免重复写入与二次广播。
    if let Some(ref key) = cmd.idempotency_key
        && let Some(existing) = tx
            .query_row(
                "SELECT global_seq, thread_id, thread_seq, fact_id, fact_type, schema_version,
                        causation_id, correlation_id, idempotency_key, payload_json,
                        cas_refs_json, created_at_ms
                 FROM facts
                 WHERE idempotency_key = ?1",
                params![key.as_str()],
                row_to_stored_fact,
            )
            .optional()
            .map_err(map_sql_err)?
    {
        let payload: Fact = serde_json::from_value(existing.payload_json)
            .map_err(|e| StorageError::Backend(e.to_string()))?;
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

    let fact_type = cmd.payload.fact_type().to_owned();
    let payload_json =
        serde_json::to_string(&cmd.payload).map_err(|e| StorageError::Backend(e.to_string()))?;
    let cas_refs = cmd.payload.collect_cas_refs();
    let cas_refs_json =
        serde_json::to_string(&cas_refs).map_err(|e| StorageError::Backend(e.to_string()))?;

    let assigned_thread_seq = match &cmd.payload {
        Fact::ThreadCreated {
            project_root,
            worktree_path,
            parent_thread_id,
            fork_at_seq,
            session_id,
            title,
        } => {
            if cmd.expected_thread_seq != 0 {
                return Err(StorageError::ConcurrencyConflict {
                    thread_id: cmd.thread_id,
                    expected: cmd.expected_thread_seq,
                    actual: 0,
                });
            }
            if !project_root.is_absolute() {
                return Err(StorageError::InvariantViolation(format!(
                    "thread project_root must be absolute: {}",
                    project_root.display()
                )));
            }
            if let Some(existing_seq) = tx
                .query_row(
                    "SELECT head_thread_seq FROM threads WHERE thread_id = ?1",
                    params![cmd.thread_id.as_str()],
                    |r| r.get::<_, i64>(0),
                )
                .optional()
                .map_err(map_sql_err)?
            {
                return Err(StorageError::ConcurrencyConflict {
                    thread_id: cmd.thread_id,
                    expected: 0,
                    actual: existing_seq as u64,
                });
            }
            // ~keep 外键写入顺序铁律：PRAGMA foreign_keys = ON 下，ThreadCreated 必须先写 threads 再写 facts。
            tx.execute(
                "INSERT INTO threads (
                    thread_id, session_id, project_root, worktree_path, parent_thread_id,
                    fork_at_seq, status, head_thread_seq, title, created_at_ms, updated_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'idle', 1, ?7, ?8, ?8)",
                params![
                    cmd.thread_id.as_str(),
                    session_id.as_ref().map(SessionId::as_str),
                    project_root.to_string_lossy().as_ref(),
                    worktree_path
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                    parent_thread_id.as_ref().map(ThreadId::as_str),
                    fork_at_seq.map(|s| s as i64),
                    title.as_deref(),
                    cmd.created_at_ms,
                ],
            )
            .map_err(map_sql_err)?;
            1u64
        }
        _ => {
            let actual_seq: i64 = tx
                .query_row(
                    "SELECT head_thread_seq FROM threads WHERE thread_id = ?1",
                    params![cmd.thread_id.as_str()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(map_sql_err)?
                .ok_or_else(|| StorageError::NotFound(format!("thread {}", cmd.thread_id)))?;
            if actual_seq as u64 != cmd.expected_thread_seq {
                return Err(StorageError::ConcurrencyConflict {
                    thread_id: cmd.thread_id,
                    expected: cmd.expected_thread_seq,
                    actual: actual_seq as u64,
                });
            }
            let next_seq = (actual_seq as u64) + 1;
            tx.execute(
                "UPDATE threads SET head_thread_seq = ?1, updated_at_ms = ?2 WHERE thread_id = ?3",
                params![next_seq as i64, cmd.created_at_ms, cmd.thread_id.as_str()],
            )
            .map_err(map_sql_err)?;
            next_seq
        }
    };

    tx.execute(
        "INSERT INTO facts (
            thread_id, thread_seq, fact_id, fact_type, schema_version, causation_id,
            correlation_id, idempotency_key, payload_json, cas_refs_json, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            cmd.thread_id.as_str(),
            assigned_thread_seq as i64,
            cmd.fact_id.as_str(),
            &fact_type,
            cmd.schema_version as i64,
            cmd.causation_id.as_ref().map(FactId::as_str),
            cmd.correlation_id.as_str(),
            cmd.idempotency_key.as_ref().map(IdempotencyKey::as_str),
            &payload_json,
            &cas_refs_json,
            cmd.created_at_ms,
        ],
    )
    .map_err(map_sql_err)?;

    let global_seq = tx.last_insert_rowid() as u64;
    apply_inline_projection(tx, &cmd, assigned_thread_seq)?;

    Ok(AppendReceipt {
        envelope: FactEnvelope {
            global_seq,
            thread_id: cmd.thread_id,
            thread_seq: assigned_thread_seq,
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

fn apply_inline_projection(
    tx: &Transaction<'_>,
    cmd: &AppendFactCommand,
    thread_seq: u64,
) -> Result<(), StorageError> {
    let tid = cmd.thread_id.as_str();
    match &cmd.payload {
        Fact::ThreadCreated { .. } => {}
        Fact::TurnStarted {
            initial_checkpoint_id,
        } => {
            tx.execute(
                "UPDATE threads
                 SET status = 'running',
                     active_correlation_id = ?1,
                     consecutive_failures = 0,
                     last_checkpoint_id = COALESCE(?2, last_checkpoint_id),
                     updated_at_ms = ?3
                 WHERE thread_id = ?4",
                params![
                    cmd.correlation_id.as_str(),
                    initial_checkpoint_id.as_ref().map(CheckpointId::as_str),
                    cmd.created_at_ms,
                    tid
                ],
            )
            .map_err(map_sql_err)?;
        }
        Fact::LlmCallCommitted { usage, .. } => {
            let cached = usage.cache_read_tokens + usage.cache_write_tokens;
            tx.execute(
                "UPDATE threads
                 SET total_input_tokens = total_input_tokens + ?1,
                     total_output_tokens = total_output_tokens + ?2,
                     total_cached_tokens = total_cached_tokens + ?3,
                     total_cost_micros = total_cost_micros + ?4,
                     updated_at_ms = ?5
                 WHERE thread_id = ?6",
                params![
                    usage.input_tokens as i64,
                    usage.output_tokens as i64,
                    cached as i64,
                    usage.cost_micros as i64,
                    cmd.created_at_ms,
                    tid
                ],
            )
            .map_err(map_sql_err)?;
        }
        Fact::DecisionRequested {
            decision_token,
            tool_call_id,
            request_kind,
            policy_hash,
            expires_at_ms,
            summary,
        } => {
            let kind_str = serde_json::to_string(request_kind)
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            let summary_json =
                serde_json::to_string(summary).map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                "INSERT INTO pending_decisions (
                    decision_token, thread_id, tool_call_id, request_fact_id, correlation_id,
                    policy_hash, request_kind, request_summary_json, status, expires_at_ms,
                    created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?10)",
                params![
                    decision_token.as_str(),
                    tid,
                    tool_call_id.as_ref().map(ToolCallId::as_str),
                    cmd.fact_id.as_str(),
                    cmd.correlation_id.as_str(),
                    policy_hash,
                    kind_str.trim_matches('"'),
                    summary_json,
                    *expires_at_ms,
                    cmd.created_at_ms
                ],
            )
            .map_err(map_sql_err)?;
            tx.execute(
                "UPDATE threads SET status = 'waiting_decision', updated_at_ms = ?1 WHERE thread_id = ?2",
                params![cmd.created_at_ms, tid],
            )
            .map_err(map_sql_err)?;
        }
        Fact::DecisionResolved {
            decision_token,
            outcome,
            ..
        } => {
            let status_str = match outcome {
                DecisionOutcome::Approved { .. } | DecisionOutcome::RecoveryResolved { .. } => {
                    "approved"
                }
                DecisionOutcome::Denied => "denied",
                DecisionOutcome::Expired => "expired",
                DecisionOutcome::Invalidated { .. } => "invalidated",
            };
            tx.execute(
                "UPDATE pending_decisions
                 SET status = ?1, resolved_fact_id = ?2, resolved_at_ms = ?3
                 WHERE decision_token = ?4",
                params![
                    status_str,
                    cmd.fact_id.as_str(),
                    cmd.created_at_ms,
                    decision_token.as_str()
                ],
            )
            .map_err(map_sql_err)?;

            let remaining: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM pending_decisions WHERE thread_id = ?1 AND status = 'pending'",
                    params![tid],
                    |r| r.get(0),
                )
                .map_err(map_sql_err)?;
            if remaining == 0 {
                let next_status = match outcome {
                    DecisionOutcome::Approved { .. } => "running",
                    _ => "idle",
                };
                tx.execute(
                    "UPDATE threads SET status = ?1, updated_at_ms = ?2 WHERE thread_id = ?3",
                    params![next_status, cmd.created_at_ms, tid],
                )
                .map_err(map_sql_err)?;
            }
        }
        Fact::ToolCallIndeterminate { .. } => {
            tx.execute(
                "UPDATE threads SET status = 'needs_recovery', updated_at_ms = ?1 WHERE thread_id = ?2",
                params![cmd.created_at_ms, tid],
            )
            .map_err(map_sql_err)?;
        }
        Fact::ToolCallCompleted { is_error, .. } => {
            if *is_error {
                tx.execute(
                    "UPDATE threads
                     SET consecutive_failures = consecutive_failures + 1, updated_at_ms = ?1
                     WHERE thread_id = ?2",
                    params![cmd.created_at_ms, tid],
                )
                .map_err(map_sql_err)?;
            } else {
                tx.execute(
                    "UPDATE threads
                     SET consecutive_failures = 0, updated_at_ms = ?1
                     WHERE thread_id = ?2",
                    params![cmd.created_at_ms, tid],
                )
                .map_err(map_sql_err)?;
            }
        }
        Fact::CheckpointRecorded { checkpoint_id, .. } => {
            tx.execute(
                "UPDATE threads SET last_checkpoint_id = ?1, updated_at_ms = ?2 WHERE thread_id = ?3",
                params![checkpoint_id.as_str(), cmd.created_at_ms, tid],
            )
            .map_err(map_sql_err)?;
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
            tx.execute(
                "UPDATE context_epochs
                 SET status = 'reprojected',
                     end_seq = COALESCE(end_seq, ?1),
                     closed_at_ms = COALESCE(closed_at_ms, ?2)
                 WHERE thread_id = ?3 AND status = 'active'",
                params![thread_seq as i64, cmd.created_at_ms, tid],
            )
            .map_err(map_sql_err)?;

            let rollup_json =
                serde_json::to_string(rollup).map_err(|e| StorageError::Backend(e.to_string()))?;
            tx.execute(
                "INSERT INTO context_epochs (
                    epoch_id, thread_id, epoch_index, model_id, harness_config_hash,
                    tool_manifest_hash, handoff_cas_hash, rollup_json, start_seq, end_seq,
                    status, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, 'active', ?10)",
                params![
                    epoch_id.as_str(),
                    tid,
                    *epoch_index as i64,
                    model_id,
                    &manifest.harness_config_hash,
                    &manifest.tool_manifest_hash,
                    handoff_cas_ref.as_ref().map(|r| r.blake3.as_str()),
                    rollup_json,
                    *start_seq as i64,
                    cmd.created_at_ms
                ],
            )
            .map_err(map_sql_err)?;

            tx.execute(
                "UPDATE threads SET active_epoch_id = ?1, updated_at_ms = ?2 WHERE thread_id = ?3",
                params![epoch_id.as_str(), cmd.created_at_ms, tid],
            )
            .map_err(map_sql_err)?;
            reset_budget_exhausted_thread(tx, tid, cmd.created_at_ms)?;
        }
        Fact::ContextEpochCompacted {
            closed_epoch_id,
            end_seq,
            ..
        } => {
            tx.execute(
                "UPDATE context_epochs
                 SET status = 'compacted', end_seq = ?1, closed_at_ms = ?2
                 WHERE epoch_id = ?3",
                params![*end_seq as i64, cmd.created_at_ms, closed_epoch_id.as_str()],
            )
            .map_err(map_sql_err)?;
            reset_budget_exhausted_thread(tx, tid, cmd.created_at_ms)?;
        }
        Fact::ProjectRewound {
            from_checkpoint_id,
            to_checkpoint_id,
            invalidated_verification_ids,
            ..
        } => {
            if !invalidated_verification_ids.is_empty()
                && let Some((epoch_id, rollup_raw)) = tx
                    .query_row(
                        "SELECT epoch_id, rollup_json FROM context_epochs
                         WHERE thread_id = ?1 AND status = 'active'",
                        params![tid],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                    )
                    .optional()
                    .map_err(map_sql_err)?
            {
                let mut rollup: EpochRollup = serde_json::from_str(&rollup_raw)
                    .map_err(|e| StorageError::Backend(e.to_string()))?;
                let invalid_set: HashSet<&str> = invalidated_verification_ids
                    .iter()
                    .map(String::as_str)
                    .collect();
                let reason = format!(
                    "project rewound from {} to {}",
                    from_checkpoint_id, to_checkpoint_id
                );
                for v in &mut rollup.verifications {
                    if invalid_set.contains(v.id.as_str()) {
                        v.status = VerificationStatus::Invalidated {
                            by_fact_id: cmd.fact_id.clone(),
                            reason: reason.clone(),
                        };
                    }
                }
                let updated = serde_json::to_string(&rollup)
                    .map_err(|e| StorageError::Backend(e.to_string()))?;
                tx.execute(
                    "UPDATE context_epochs SET rollup_json = ?1 WHERE epoch_id = ?2",
                    params![updated, epoch_id],
                )
                .map_err(map_sql_err)?;
            }
        }
        Fact::TurnCompleted {
            final_checkpoint_id,
            ..
        }
        | Fact::TurnCancelled {
            final_checkpoint_id,
            ..
        } => {
            tx.execute(
                "UPDATE threads
                 SET status = 'idle',
                     active_correlation_id = NULL,
                     last_checkpoint_id = COALESCE(?1, last_checkpoint_id),
                     updated_at_ms = ?2
                 WHERE thread_id = ?3",
                params![
                    final_checkpoint_id.as_ref().map(CheckpointId::as_str),
                    cmd.created_at_ms,
                    tid
                ],
            )
            .map_err(map_sql_err)?;
        }
        Fact::BudgetExhausted { .. } => {
            tx.execute(
                "UPDATE threads
                 SET status = 'budget_exhausted', active_correlation_id = NULL, updated_at_ms = ?1
                 WHERE thread_id = ?2",
                params![cmd.created_at_ms, tid],
            )
            .map_err(map_sql_err)?;
        }
        _ => {}
    }

    Ok(())
}

fn reset_budget_exhausted_thread(
    tx: &Transaction<'_>,
    thread_id: &str,
    updated_at_ms: i64,
) -> Result<(), StorageError> {
    // ~keep 熔断态线程开启新压缩纪元（含手动 /compact）时复位为 idle 并清零连续失败，否则后续提交会被预算耗尽态永久阻断。
    tx.execute(
        "UPDATE threads
         SET status = 'idle', consecutive_failures = 0, updated_at_ms = ?1
         WHERE thread_id = ?2 AND status = 'budget_exhausted'",
        params![updated_at_ms, thread_id],
    )
    .map_err(map_sql_err)?;
    Ok(())
}

fn exec_put_cas_meta(conn: &mut Connection, row: &CasBlobInsert) -> Result<(), StorageError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sql_err)?;
    tx.execute(
        "INSERT OR IGNORE INTO cas_blobs (
            blake3_hash, storage_kind, raw_byte_len, stored_byte_len, content_type,
            preview, inline_data, rel_path, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            &row.blake3_hash,
            row.storage_kind,
            row.raw_byte_len,
            row.stored_byte_len,
            &row.content_type,
            &row.preview,
            row.inline_data.as_deref(),
            row.rel_path.as_deref(),
            row.created_at_ms
        ],
    )
    .map_err(map_sql_err)?;
    tx.commit().map_err(map_sql_err)?;
    Ok(())
}

fn exec_advance_projector(
    conn: &mut Connection,
    name: &str,
    last_global_seq: u64,
) -> Result<(), StorageError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sql_err)?;
    tx.execute(
        "INSERT INTO projector_checkpoints (projector_name, last_global_seq, schema_version, updated_at_ms)
         VALUES (?1, ?2, 1, ?3)
         ON CONFLICT(projector_name) DO UPDATE SET
            last_global_seq = MAX(last_global_seq, excluded.last_global_seq),
            updated_at_ms = excluded.updated_at_ms",
        params![name, last_global_seq as i64, current_time_ms()],
    )
    .map_err(map_sql_err)?;
    tx.commit().map_err(map_sql_err)?;
    Ok(())
}

fn exec_upsert_fts(
    conn: &mut Connection,
    thread_id: &ThreadId,
    fact_id: &FactId,
    global_seq: u64,
    source_kind: &str,
    text: &str,
) -> Result<(), StorageError> {
    let truncated = truncate_for_fts(text);
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sql_err)?;
    tx.execute(
        "DELETE FROM memory_fts WHERE fact_id = ?1",
        params![fact_id.as_str()],
    )
    .map_err(map_sql_err)?;
    tx.execute(
        "INSERT INTO memory_fts (thread_id, fact_id, global_seq, source_kind, content)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            thread_id.as_str(),
            fact_id.as_str(),
            global_seq as i64,
            source_kind,
            truncated
        ],
    )
    .map_err(map_sql_err)?;
    tx.commit().map_err(map_sql_err)?;
    Ok(())
}

fn exec_mark_and_sweep_gc(
    conn: &mut Connection,
    paths: &StoragePaths,
    grace_period: Duration,
) -> Result<GcReport, StorageError> {
    let now_ms = current_time_ms();
    let cutoff_ms = if grace_period.is_zero() {
        i64::MAX
    } else {
        now_ms.saturating_sub(grace_period.as_millis() as i64)
    };
    let cutoff_sys = if grace_period.is_zero() {
        None
    } else {
        SystemTime::now().checked_sub(grace_period)
    };

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sql_err)?;

    // ~keep Mark 阶段：从 context_epochs 外键、facts.cas_refs_json 与非 Git CAS 清单递归构建可达集。
    let mut reachable: HashSet<String> = HashSet::new();
    {
        let mut stmt = tx
            .prepare(
                "SELECT harness_config_hash, tool_manifest_hash, handoff_cas_hash FROM context_epochs",
            )
            .map_err(map_sql_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(map_sql_err)?;
        for row in rows {
            let (cfg, manifest, handoff) = row.map_err(map_sql_err)?;
            reachable.insert(cfg);
            reachable.insert(manifest);
            if let Some(h) = handoff {
                reachable.insert(h);
            }
        }
    }
    {
        let mut stmt = tx
            .prepare("SELECT value FROM facts, json_each(facts.cas_refs_json)")
            .map_err(map_sql_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(map_sql_err)?;
        for row in rows {
            reachable.insert(row.map_err(map_sql_err)?);
        }
    }

    // ~keep 展开非 Git 模式 CheckpointRecorded 指向的 CAS 清单内部文件哈希，避免误删历史快照文件。
    let mut manifest_hashes = Vec::new();
    {
        let mut stmt = tx
            .prepare("SELECT payload_json FROM facts WHERE fact_type = 'checkpoint.recorded'")
            .map_err(map_sql_err)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(map_sql_err)?;
        for row in rows {
            let raw = row.map_err(map_sql_err)?;
            if let Ok(Fact::CheckpointRecorded { anchor, .. }) = serde_json::from_str::<Fact>(&raw)
                && anchor.backend == SnapshotBackend::CasManifest
            {
                manifest_hashes.push(anchor.object_ref);
            }
        }
    }
    for m_hash in manifest_hashes {
        reachable.insert(m_hash.clone());
        if let Ok(Some(bytes)) = read_blob_in_tx(&tx, paths, &m_hash)
            && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && let Some(files) = val.get("files").and_then(|v| v.as_object())
        {
            for entry in files.values() {
                if let Some(h) = entry.get("blake3").and_then(|v| v.as_str()) {
                    reachable.insert(h.to_owned());
                }
            }
        }
    }

    let mut all_blobs: HashMap<String, (Option<String>, i64, i64)> = HashMap::new();
    {
        let mut stmt = tx
            .prepare("SELECT blake3_hash, rel_path, stored_byte_len, created_at_ms FROM cas_blobs")
            .map_err(map_sql_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(map_sql_err)?;
        for row in rows {
            let (h, rel, sz, ts) = row.map_err(map_sql_err)?;
            all_blobs.insert(h, (rel, sz, ts));
        }
    }

    let mut report = GcReport {
        reachable_blobs: reachable.len(),
        ..Default::default()
    };

    let mut disk_paths_to_remove: Vec<PathBuf> = Vec::new();
    let mut live_db_hashes: HashSet<String> = HashSet::new();
    for (hash, (rel_path, stored_len, created_at_ms)) in all_blobs {
        if !reachable.contains(&hash) && created_at_ms <= cutoff_ms {
            tx.execute(
                "DELETE FROM cas_blobs WHERE blake3_hash = ?1",
                params![&hash],
            )
            .map_err(map_sql_err)?;
            report.deleted_db_rows += 1;
            report.reclaimed_bytes += stored_len.max(0) as u64;
            if let Some(rel) = rel_path {
                disk_paths_to_remove.push(paths.blobs_dir.join(rel));
            }
        } else {
            live_db_hashes.insert(hash);
        }
    }

    tx.commit().map_err(map_sql_err)?;

    for path in disk_paths_to_remove {
        if path.exists() && fs::remove_file(&path).is_ok() {
            report.deleted_disk_files += 1;
        }
    }

    // ~keep 清扫磁盘 blobs/ 中在 rename 后、DB 提交前崩溃遗留的孤儿 .zst 文件。
    if let Ok(prefix_entries) = fs::read_dir(&paths.blobs_dir) {
        for prefix_entry in prefix_entries.flatten() {
            if !prefix_entry.path().is_dir() {
                continue;
            }
            if let Ok(blob_entries) = fs::read_dir(prefix_entry.path()) {
                for blob_entry in blob_entries.flatten() {
                    let path = blob_entry.path();
                    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if live_db_hashes.contains(stem) {
                        continue;
                    }
                    if is_older_than_cutoff(&path, cutoff_sys) {
                        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        if fs::remove_file(&path).is_ok() {
                            report.deleted_disk_files += 1;
                            report.reclaimed_bytes += size;
                        }
                    }
                }
            }
        }
    }

    // ~keep 清扫 tmp/ 中未完成 rename 的崩溃残留临时文件。
    if let Ok(tmp_entries) = fs::read_dir(&paths.tmp_dir) {
        for entry in tmp_entries.flatten() {
            let path = entry.path();
            if path.is_file() && is_older_than_cutoff(&path, cutoff_sys) {
                let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                if fs::remove_file(&path).is_ok() {
                    report.deleted_orphan_tmp_files += 1;
                    report.reclaimed_bytes += size;
                }
            }
        }
    }

    Ok(report)
}

fn read_blob_in_tx(
    tx: &Transaction<'_>,
    paths: &StoragePaths,
    blake3: &str,
) -> Result<Option<Vec<u8>>, StorageError> {
    let row: Option<(String, Option<Vec<u8>>, Option<String>)> = tx
        .query_row(
            "SELECT storage_kind, inline_data, rel_path FROM cas_blobs WHERE blake3_hash = ?1",
            params![blake3],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(map_sql_err)?;
    match row {
        None => Ok(None),
        Some((kind, Some(data), _)) if kind == "inline" => Ok(Some(data)),
        Some((kind, _, Some(rel))) if kind == "disk_zst" => {
            let file = File::open(paths.blobs_dir.join(rel)).map_err(map_io_err)?;
            let mut decoder = zstd::stream::Decoder::new(file).map_err(map_io_err)?;
            let mut out = Vec::new();
            decoder.read_to_end(&mut out).map_err(map_io_err)?;
            Ok(Some(out))
        }
        _ => Ok(None),
    }
}

fn is_older_than_cutoff(path: &Path, cutoff_sys: Option<SystemTime>) -> bool {
    let Some(cutoff) = cutoff_sys else {
        return true;
    };
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|mtime| mtime <= cutoff)
        .unwrap_or(false)
}

fn write_zst_blob_atomic(
    paths: &StoragePaths,
    blake3_hash: &str,
    raw_bytes: &[u8],
) -> Result<(String, u64), StorageError> {
    let tmp_path = paths.tmp_dir.join(format!("{}.zst.part", Uuid::now_v7()));
    let file = File::create(&tmp_path).map_err(map_io_err)?;
    let mut encoder = zstd::stream::Encoder::new(file, ZSTD_LEVEL).map_err(map_io_err)?;
    encoder.write_all(raw_bytes).map_err(map_io_err)?;
    let file = encoder.finish().map_err(map_io_err)?;
    file.sync_all().map_err(map_io_err)?;
    let stored_len = file.metadata().map_err(map_io_err)?.len();
    drop(file);

    let rel_path = promote_tmp_to_blob(paths, &tmp_path, blake3_hash)?;
    Ok((rel_path, stored_len))
}

fn promote_tmp_to_blob(
    paths: &StoragePaths,
    tmp_path: &Path,
    blake3_hash: &str,
) -> Result<String, StorageError> {
    let prefix = &blake3_hash[..2];
    let dir = paths.blobs_dir.join(prefix);
    fs::create_dir_all(&dir).map_err(map_io_err)?;
    let file_name = format!("{blake3_hash}.zst");
    let final_path = dir.join(&file_name);
    let rel_path = format!("{prefix}/{file_name}");

    if final_path.exists() {
        let _ = fs::remove_file(tmp_path);
        return Ok(rel_path);
    }

    match fs::rename(tmp_path, &final_path) {
        Ok(()) => Ok(rel_path),
        Err(_) => {
            // ~keep 跨文件系统接管外部临时文件时回退至同挂载点复制再原子 rename，杜绝半写可见。
            let staging = paths
                .tmp_dir
                .join(format!("stage-{}.zst.part", Uuid::now_v7()));
            fs::copy(tmp_path, &staging).map_err(map_io_err)?;
            File::open(&staging)
                .and_then(|f| f.sync_all())
                .map_err(map_io_err)?;
            fs::rename(&staging, &final_path).map_err(map_io_err)?;
            let _ = fs::remove_file(tmp_path);
            Ok(rel_path)
        }
    }
}

/// Rust 层硬截断至 `<= 8,192` Unicode 标量值，防止超大日志导致 SQLite FTS5 分词卡死。
pub fn truncate_for_fts(input: &str) -> &str {
    match input.char_indices().nth(FTS_MAX_CHARS) {
        Some((byte_idx, _)) => &input[..byte_idx],
        None => input,
    }
}

fn query_thread(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<ThreadProjection>, StorageError> {
    conn.query_row(
        "SELECT thread_id, session_id, project_root, worktree_path, parent_thread_id,
                fork_at_seq, status, head_thread_seq, active_epoch_id,
                active_correlation_id, last_checkpoint_id, total_input_tokens,
                total_output_tokens, total_cached_tokens, total_cost_micros,
                consecutive_failures, title, created_at_ms, updated_at_ms
         FROM threads
         WHERE thread_id = ?1",
        params![thread_id.as_str()],
        row_to_thread_projection,
    )
    .optional()
    .map_err(map_sql_err)
}

fn row_to_stored_fact(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredFact> {
    let payload_str: String = row.get(9)?;
    let cas_refs_str: String = row.get(10)?;
    let payload_json: serde_json::Value = serde_json::from_str(&payload_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(9, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let cas_refs: Vec<String> = serde_json::from_str(&cas_refs_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(StoredFact {
        global_seq: row.get::<_, i64>(0)? as u64,
        thread_id: ThreadId::from(row.get::<_, String>(1)?),
        thread_seq: row.get::<_, i64>(2)? as u64,
        fact_id: FactId::from(row.get::<_, String>(3)?),
        fact_type: row.get(4)?,
        schema_version: row.get::<_, i64>(5)? as u32,
        causation_id: row.get::<_, Option<String>>(6)?.map(FactId::from),
        correlation_id: CorrelationId::from(row.get::<_, String>(7)?),
        idempotency_key: row.get::<_, Option<String>>(8)?.map(IdempotencyKey::from),
        payload_json,
        cas_refs,
        created_at_ms: row.get(11)?,
    })
}

fn row_to_thread_projection(row: &rusqlite::Row<'_>) -> rusqlite::Result<ThreadProjection> {
    let status_raw: String = row.get(6)?;
    let status = ThreadStatus::parse(&status_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(ThreadProjection {
        thread_id: ThreadId::from(row.get::<_, String>(0)?),
        session_id: row.get::<_, Option<String>>(1)?.map(SessionId::from),
        project_root: PathBuf::from(row.get::<_, String>(2)?),
        worktree_path: row.get::<_, Option<String>>(3)?.map(PathBuf::from),
        parent_thread_id: row.get::<_, Option<String>>(4)?.map(ThreadId::from),
        fork_at_seq: row.get::<_, Option<i64>>(5)?.map(|v| v as u64),
        status,
        head_thread_seq: row.get::<_, i64>(7)? as u64,
        active_epoch_id: row.get::<_, Option<String>>(8)?.map(EpochId::from),
        active_correlation_id: row.get::<_, Option<String>>(9)?.map(CorrelationId::from),
        last_checkpoint_id: row.get::<_, Option<String>>(10)?.map(CheckpointId::from),
        total_input_tokens: row.get::<_, i64>(11)? as u64,
        total_output_tokens: row.get::<_, i64>(12)? as u64,
        total_cached_tokens: row.get::<_, i64>(13)? as u64,
        total_cost_micros: row.get::<_, i64>(14)? as u64,
        consecutive_failures: row.get::<_, i64>(15)? as u32,
        title: row.get(16)?,
        created_at_ms: row.get(17)?,
        updated_at_ms: row.get(18)?,
    })
}

fn row_to_epoch_projection(row: &rusqlite::Row<'_>) -> rusqlite::Result<ContextEpochProjection> {
    let rollup_raw: String = row.get(7)?;
    let rollup: EpochRollup = serde_json::from_str(&rollup_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(ContextEpochProjection {
        epoch_id: EpochId::from(row.get::<_, String>(0)?),
        thread_id: ThreadId::from(row.get::<_, String>(1)?),
        epoch_index: row.get::<_, i64>(2)? as u32,
        model_id: row.get(3)?,
        manifest: EpochManifest {
            harness_config_hash: row.get(4)?,
            tool_manifest_hash: row.get(5)?,
        },
        handoff_cas_hash: row.get(6)?,
        rollup,
        start_seq: row.get::<_, i64>(8)? as u64,
        end_seq: row.get::<_, Option<i64>>(9)?.map(|v| v as u64),
        status: row.get(10)?,
        created_at_ms: row.get(11)?,
        closed_at_ms: row.get(12)?,
    })
}

fn row_to_pending_decision(row: &rusqlite::Row<'_>) -> rusqlite::Result<PendingDecisionProjection> {
    let kind_str: String = row.get(6)?;
    let request_kind: DecisionRequestKind = serde_json::from_str(&format!("\"{kind_str}\""))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
        })?;
    let summary_str: String = row.get(7)?;
    let request_summary: serde_json::Value = serde_json::from_str(&summary_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(PendingDecisionProjection {
        decision_token: DecisionToken::from(row.get::<_, String>(0)?),
        thread_id: ThreadId::from(row.get::<_, String>(1)?),
        tool_call_id: row.get::<_, Option<String>>(2)?.map(ToolCallId::from),
        request_fact_id: FactId::from(row.get::<_, String>(3)?),
        correlation_id: CorrelationId::from(row.get::<_, String>(4)?),
        policy_hash: row.get(5)?,
        request_kind,
        request_summary,
        status: row.get(8)?,
        expires_at_ms: row.get(9)?,
        created_at_ms: row.get(10)?,
    })
}

fn current_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn map_io_err(err: std::io::Error) -> StorageError {
    StorageError::Io(err.to_string())
}
