//! 存储底座适配层：单全局 SQLite WAL 账本、64 KiB BLAKE3/Zstd CAS、FTS5 增量投影与 Git 影子索引快照驱动。
//!
//! 本 crate 属于 T2 变量面，通过 `xylitol-sdk` 端口向 `xylitol-core` 提供能力。

pub mod fts_projector;
pub mod schema;
pub mod snapshot;
pub mod sqlite_store;

pub use fts_projector::{FtsCatchUpProjector, MEMORY_FTS_PROJECTOR};
pub use schema::{SCHEMA_DDL, WalCheckpointStats};
pub use snapshot::DefaultSnapshotDriver;
pub use sqlite_store::{SqliteStorage, StoragePaths, truncate_for_fts};
