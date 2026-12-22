//! 异步 Catch-Up Projector：从 `facts` 增量同步文本至 `memory_fts`（写入前硬截断 8,192 字符）。

use std::sync::Arc;
use xylitol_sdk::{Fact, FactStore, StorageError, StoredFact};

/// `memory_fts` 投影器名称（对应 `projector_checkpoints.projector_name`）。
pub const MEMORY_FTS_PROJECTOR: &str = "memory_fts";

/// FTS5 增量追赶投影器。
pub struct FtsCatchUpProjector {
    store: Arc<dyn FactStore>,
    batch_size: usize,
}

impl FtsCatchUpProjector {
    /// 创建投影器实例。
    pub fn new(store: Arc<dyn FactStore>) -> Self {
        Self {
            store,
            batch_size: 128,
        }
    }

    /// 追平截至当前账本头部的全部未索引 `[[Fact]]`，返回本次处理的条数。
    pub async fn catch_up_once(&self) -> Result<usize, StorageError> {
        let mut cursor = self
            .store
            .get_projector_checkpoint(MEMORY_FTS_PROJECTOR)
            .await?;
        let mut processed = 0usize;

        loop {
            let batch = self
                .store
                .read_from_global_seq(cursor, self.batch_size)
                .await?;
            if batch.is_empty() {
                break;
            }
            for stored in &batch {
                if let Some((source_kind, text)) = extract_searchable_text(stored) {
                    self.store
                        .upsert_fts_entry(
                            &stored.thread_id,
                            &stored.fact_id,
                            stored.global_seq,
                            source_kind,
                            &text,
                        )
                        .await?;
                }
                cursor = stored.global_seq;
                processed += 1;
            }
            self.store
                .advance_projector_checkpoint(MEMORY_FTS_PROJECTOR, cursor)
                .await?;
        }

        Ok(processed)
    }
}

fn extract_searchable_text(stored: &StoredFact) -> Option<(&'static str, String)> {
    let fact: Fact = serde_json::from_value(stored.payload_json.clone()).ok()?;
    match fact {
        Fact::UserInputAccepted { content, .. } => {
            Some(("user_input", content.text_or_preview().to_owned()))
        }
        Fact::LlmCallCommitted { assistant_text, .. } => {
            let text = assistant_text.text_or_preview();
            if text.is_empty() {
                None
            } else {
                Some(("assistant", text.to_owned()))
            }
        }
        Fact::ToolCallCompleted {
            wire_name, output, ..
        } => Some((
            "tool_output",
            format!("{wire_name}: {}", output.text_or_preview()),
        )),
        Fact::ContextEpochCompacted {
            handoff_cas_ref, ..
        } => Some(("epoch_compacted", handoff_cas_ref.preview)),
        _ => None,
    }
}
