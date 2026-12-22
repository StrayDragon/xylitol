//! T0 contract layer: shared vocabulary, ports, and pure data.
//!
//! This crate is the only surface every other crate may depend on. It must stay
//! free of `rutis`, SQLite, HTTP clients, UI toolkits, and vendor SDKs so that a
//! client, a protocol adapter, or a plugin can all link it without dragging in an
//! implementation.
//!
//! Boundaries enforced by `scripts/check_crate_graph.py`:
//! - no dependency on any other workspace crate;
//! - no dependency on `rutis`, `rusqlite`, `reqwest`, `rmcp`, `nsh-*`, or a
//!   provider SDK.
