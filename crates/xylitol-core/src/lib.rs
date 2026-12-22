//! Event-driven microkernel: the fact ledger, the single-writer state machine,
//! turn execution, cancellation, and budget fuses.
//!
//! It is pure Rust and embeddable: no `rutis`, no concrete storage, no UI. The
//! host process supplies storage and transport implementations through the SDK
//! ports.
//!
//! Boundaries enforced by `scripts/check_crate_graph.py`:
//! - may depend on `xylitol-sdk` only;
//! - no dependency on `rutis`, `rusqlite`, `reqwest`, `rmcp`, `nsh-*`, or a
//!   provider SDK.
