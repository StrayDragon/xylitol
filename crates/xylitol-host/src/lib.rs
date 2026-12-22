//! Composition root and daemon: the only crate allowed to depend on `rutis`.
//!
//! Carries plugin assembly, client/server transport (UDS / WS / HTTP), the
//! generic shell hook, built-in base tools and policy plugins, and the T2
//! protocol adapters.
