//! Storage adapters: SQLite WAL event ledger, BLAKE3+Zstd content-addressed
//! blobs, and the Git shadow-index workspace snapshot driver.
//!
//! This is a T2 implementation crate: the kernel reaches it through SDK ports, so
//! replacing the store must not change `xylitol-core`.
