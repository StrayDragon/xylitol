//! Provider adapters: OpenAI-compatible Responses and Anthropic Messages base
//! SDKs, the models.dev catalog, and YAML configuration parsing.
//!
//! Business code depends only on the SDK model port, never on these adapters, so
//! a new compatible endpoint is a configuration or dialect change here rather
//! than an edit in the kernel.
