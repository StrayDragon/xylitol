//! SQLite WAL `STRICT` Schema、连接 PRAGMA 与受控 Checkpoint 监控。

use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use xylitol_sdk::StorageError;

/// SQLite `STRICT` 6 张核心表 + 1 张 FTS5 虚表完整 DDL。
pub const SCHEMA_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS cas_blobs (
    blake3_hash     TEXT    PRIMARY KEY,
    storage_kind    TEXT    NOT NULL CHECK (storage_kind IN ('inline', 'disk_zst')),
    raw_byte_len    INTEGER NOT NULL CHECK (raw_byte_len >= 0),
    stored_byte_len INTEGER NOT NULL CHECK (stored_byte_len >= 0),
    content_type    TEXT    NOT NULL,
    preview         TEXT    NOT NULL,
    inline_data     BLOB,
    rel_path        TEXT,
    created_at_ms   INTEGER NOT NULL,
    CHECK (
        (storage_kind = 'inline'   AND inline_data IS NOT NULL AND rel_path IS NULL     AND raw_byte_len <= 65536)
        OR
        (storage_kind = 'disk_zst' AND inline_data IS NULL     AND rel_path IS NOT NULL AND raw_byte_len > 65536)
    )
) STRICT;

CREATE INDEX IF NOT EXISTS idx_cas_blobs_created_at ON cas_blobs(created_at_ms);

CREATE TABLE IF NOT EXISTS threads (
    thread_id             TEXT    PRIMARY KEY,
    session_id            TEXT,
    project_root          TEXT    NOT NULL,
    worktree_path         TEXT,
    parent_thread_id      TEXT    REFERENCES threads(thread_id),
    fork_at_seq           INTEGER,
    status                TEXT    NOT NULL CHECK (
        status IN ('idle', 'running', 'waiting_decision', 'needs_recovery', 'budget_exhausted', 'archived')
    ),
    head_thread_seq       INTEGER NOT NULL DEFAULT 0 CHECK (head_thread_seq >= 0),
    active_epoch_id       TEXT,
    active_correlation_id TEXT,
    last_checkpoint_id    TEXT,
    total_input_tokens    INTEGER NOT NULL DEFAULT 0 CHECK (total_input_tokens >= 0),
    total_output_tokens   INTEGER NOT NULL DEFAULT 0 CHECK (total_output_tokens >= 0),
    total_cached_tokens   INTEGER NOT NULL DEFAULT 0 CHECK (total_cached_tokens >= 0),
    total_cost_micros     INTEGER NOT NULL DEFAULT 0 CHECK (total_cost_micros >= 0),
    consecutive_failures  INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
    title                 TEXT,
    created_at_ms         INTEGER NOT NULL,
    updated_at_ms         INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS idx_threads_project ON threads(project_root, updated_at_ms DESC);
CREATE INDEX IF NOT EXISTS idx_threads_session ON threads(session_id, updated_at_ms DESC);
CREATE INDEX IF NOT EXISTS idx_threads_status  ON threads(status);

CREATE TRIGGER IF NOT EXISTS trg_threads_immutable_root
BEFORE UPDATE OF project_root ON threads
WHEN OLD.project_root != NEW.project_root
BEGIN
    SELECT RAISE(ABORT, 'threads.project_root is immutable');
END;

CREATE TABLE IF NOT EXISTS facts (
    global_seq       INTEGER PRIMARY KEY AUTOINCREMENT,
    thread_id        TEXT    NOT NULL REFERENCES threads(thread_id),
    thread_seq       INTEGER NOT NULL CHECK (thread_seq >= 1),
    fact_id          TEXT    NOT NULL UNIQUE,
    fact_type        TEXT    NOT NULL,
    schema_version   INTEGER NOT NULL CHECK (schema_version >= 1),
    causation_id     TEXT,
    correlation_id   TEXT    NOT NULL,
    idempotency_key  TEXT    UNIQUE,
    payload_json     TEXT    NOT NULL,
    cas_refs_json    TEXT    NOT NULL DEFAULT '[]',
    created_at_ms    INTEGER NOT NULL,
    UNIQUE(thread_id, thread_seq)
) STRICT;

CREATE INDEX IF NOT EXISTS idx_facts_thread_seq      ON facts(thread_id, thread_seq);
CREATE INDEX IF NOT EXISTS idx_facts_corr            ON facts(correlation_id, global_seq);
CREATE INDEX IF NOT EXISTS idx_facts_thread_type_seq ON facts(thread_id, fact_type, thread_seq);

CREATE TRIGGER IF NOT EXISTS trg_facts_no_update
BEFORE UPDATE ON facts
BEGIN
    SELECT RAISE(ABORT, 'facts table is append-only');
END;

CREATE TRIGGER IF NOT EXISTS trg_facts_no_delete
BEFORE DELETE ON facts
BEGIN
    SELECT RAISE(ABORT, 'facts table is append-only');
END;

CREATE TABLE IF NOT EXISTS context_epochs (
    epoch_id            TEXT    PRIMARY KEY,
    thread_id           TEXT    NOT NULL REFERENCES threads(thread_id),
    epoch_index         INTEGER NOT NULL CHECK (epoch_index >= 1),
    model_id            TEXT    NOT NULL,
    harness_config_hash TEXT    NOT NULL REFERENCES cas_blobs(blake3_hash),
    tool_manifest_hash  TEXT    NOT NULL REFERENCES cas_blobs(blake3_hash),
    handoff_cas_hash    TEXT    REFERENCES cas_blobs(blake3_hash),
    rollup_json         TEXT    NOT NULL,
    start_seq           INTEGER NOT NULL CHECK (start_seq >= 0),
    end_seq             INTEGER,
    status              TEXT    NOT NULL CHECK (status IN ('active', 'reprojected', 'compacted', 'closed')),
    created_at_ms       INTEGER NOT NULL,
    closed_at_ms        INTEGER,
    UNIQUE(thread_id, epoch_index),
    CHECK (end_seq IS NULL OR end_seq >= start_seq)
) STRICT;

CREATE UNIQUE INDEX IF NOT EXISTS idx_context_epochs_one_active
    ON context_epochs(thread_id) WHERE status = 'active';
CREATE INDEX IF NOT EXISTS idx_context_epochs_thread_idx
    ON context_epochs(thread_id, epoch_index DESC);

CREATE TABLE IF NOT EXISTS pending_decisions (
    decision_token       TEXT    PRIMARY KEY,
    thread_id            TEXT    NOT NULL REFERENCES threads(thread_id),
    tool_call_id         TEXT,
    request_fact_id      TEXT    NOT NULL REFERENCES facts(fact_id),
    correlation_id       TEXT    NOT NULL,
    policy_hash          TEXT    NOT NULL,
    request_kind         TEXT    NOT NULL,
    request_summary_json TEXT    NOT NULL,
    status               TEXT    NOT NULL CHECK (
        status IN ('pending', 'approved', 'denied', 'expired', 'invalidated')
    ),
    expires_at_ms        INTEGER NOT NULL,
    resolved_fact_id     TEXT    REFERENCES facts(fact_id),
    created_at_ms        INTEGER NOT NULL,
    resolved_at_ms       INTEGER
) STRICT;

CREATE INDEX IF NOT EXISTS idx_pending_decisions_thread_status
    ON pending_decisions(thread_id, status);
CREATE INDEX IF NOT EXISTS idx_pending_decisions_expiry
    ON pending_decisions(status, expires_at_ms) WHERE status = 'pending';

CREATE TABLE IF NOT EXISTS projector_checkpoints (
    projector_name  TEXT    PRIMARY KEY,
    last_global_seq INTEGER NOT NULL DEFAULT 0 CHECK (last_global_seq >= 0),
    schema_version  INTEGER NOT NULL DEFAULT 1,
    updated_at_ms   INTEGER NOT NULL
) STRICT;

CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(
    thread_id   UNINDEXED,
    fact_id     UNINDEXED,
    global_seq  UNINDEXED,
    source_kind UNINDEXED,
    content,
    tokenize = 'unicode61 remove_diacritics 2'
);
"#;

/// WAL Checkpoint 监控统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalCheckpointStats {
    pub busy: i64,
    pub log_pages: i64,
    pub checkpointed_pages: i64,
}

/// 打开并初始化唯一单写者 SQLite 连接。
pub fn open_writer_connection(db_path: &Path) -> Result<Connection, StorageError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags).map_err(map_sql_err)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16384;
         PRAGMA wal_autocheckpoint = 1000;",
    )
    .map_err(map_sql_err)?;
    conn.execute_batch(SCHEMA_DDL).map_err(map_sql_err)?;
    Ok(conn)
}

/// 打开并初始化只读连接池中的单条连接。
pub fn open_reader_connection(db_path: &Path) -> Result<Connection, StorageError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags).map_err(map_sql_err)?;
    conn.execute_batch(
        "PRAGMA query_only = ON;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;",
    )
    .map_err(map_sql_err)?;
    Ok(conn)
}

/// 执行受控 WAL Checkpoint（`PASSIVE` 或 `TRUNCATE`）。
pub fn run_wal_checkpoint(
    conn: &Connection,
    truncate: bool,
) -> Result<WalCheckpointStats, StorageError> {
    let sql = if truncate {
        "PRAGMA wal_checkpoint(TRUNCATE)"
    } else {
        "PRAGMA wal_checkpoint(PASSIVE)"
    };
    conn.query_row(sql, [], |row| {
        Ok(WalCheckpointStats {
            busy: row.get(0)?,
            log_pages: row.get(1)?,
            checkpointed_pages: row.get(2)?,
        })
    })
    .map_err(map_sql_err)
}

pub(crate) fn map_sql_err(err: rusqlite::Error) -> StorageError {
    let msg = err.to_string();
    if msg.contains("immutable") || msg.contains("append-only") || msg.contains("CHECK constraint")
    {
        StorageError::InvariantViolation(msg)
    } else {
        StorageError::Backend(msg)
    }
}
