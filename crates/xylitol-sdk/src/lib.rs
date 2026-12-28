//! T0 契约层：共享词表、核心端口与纯数据结构。
//!
//! 本 crate 是全仓唯一允许被任意其他 crate 依赖的契约面，严禁引入
//! `rutis`、`rusqlite`、`reqwest`、`rmcp`、`nsh-*` 或任何厂商模型 SDK。
//!
//! 依赖边界由 `scripts/check_crate_graph.py` 机械守护。

pub mod errors;
pub mod facts;
pub mod ids;
pub mod ports;
pub mod refs;

pub use errors::*;
pub use facts::*;
pub use ids::*;
pub use ports::*;
pub use refs::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn inline_payload_enforces_64kib_threshold() {
        let exact = "a".repeat(CAS_INLINE_THRESHOLD_BYTES);
        assert!(PayloadOrCas::try_inline(exact).is_ok());

        let over = "a".repeat(CAS_INLINE_THRESHOLD_BYTES + 1);
        assert!(matches!(
            PayloadOrCas::try_inline(over),
            Err(StorageError::InvariantViolation(_))
        ));
    }

    #[test]
    fn utf8_preview_respects_multibyte_char_boundaries() {
        let s = "中文测试边界截断验证".repeat(10);
        let (preview, truncated) = utf8_preview(s.as_bytes(), 10);
        assert!(truncated);
        assert!(preview.len() <= 10);
        assert!(s.starts_with(&preview));
    }

    #[test]
    fn tool_manifest_canonical_sorts_by_wire_name() {
        let desc = |name: &str| ToolDescriptor {
            plugin_id: "builtin".into(),
            wire_name: name.into(),
            version: "1.0.0".into(),
            schema_digest: "digest".into(),
            description: "desc".into(),
            json_schema: serde_json::json!({"type": "object"}),
            side_effect: SideEffectClass::ReadOnly,
            idempotent_hint: true,
        };
        let manifest =
            ToolManifestSnapshot::canonical(1, vec![desc("write"), desc("bash"), desc("read")]);
        let names: Vec<&str> = manifest
            .tools
            .iter()
            .map(|t| t.wire_name.as_str())
            .collect();
        assert_eq!(names, vec!["bash", "read", "write"]);
    }

    #[test]
    fn fact_collects_all_cas_references_and_roundtrips_json() {
        let cas = CasRef {
            blake3: "a".repeat(64),
            byte_len: 70_000,
            preview: "head".into(),
            content_type: "text/plain".into(),
            truncated: true,
        };
        let fact = Fact::ContextEpochOpened {
            epoch_id: EpochId::from("ep_1"),
            epoch_index: 1,
            model_id: "model-x".into(),
            manifest: EpochManifest {
                harness_config_hash: "b".repeat(64),
                tool_manifest_hash: "c".repeat(64),
            },
            start_seq: 1,
            handoff_cas_ref: Some(cas),
            rollup: EpochRollup {
                goal: "ship sdk".into(),
                extensions: std::collections::BTreeMap::from([(
                    "xylitol.compaction".into(),
                    serde_json::json!({ "audit_cas_ref": "d".repeat(64) }),
                )]),
                ..Default::default()
            },
            open_reason: EpochOpenReason::Initial,
        };

        let refs = fact.collect_cas_refs();
        assert_eq!(refs.len(), 4);
        assert!(refs.contains(&"a".repeat(64)));
        assert!(refs.contains(&"b".repeat(64)));
        assert!(refs.contains(&"c".repeat(64)));
        assert!(refs.contains(&"d".repeat(64)));

        let raw = serde_json::to_value(&fact).expect("serialize fact");
        let decoded: Fact = serde_json::from_value(raw).expect("deserialize fact");
        assert_eq!(decoded.fact_type(), "context_epoch.opened");
    }

    #[test]
    fn thread_projection_prefers_worktree_for_effective_local_dir() {
        let proj = ThreadProjection {
            thread_id: ThreadId::from("th_1"),
            session_id: None,
            project_root: PathBuf::from("/repo"),
            worktree_path: Some(PathBuf::from("/repo-wt")),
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
            created_at_ms: 0,
            updated_at_ms: 0,
        };
        assert_eq!(proj.effective_local_dir(), PathBuf::from("/repo-wt"));
    }
}
