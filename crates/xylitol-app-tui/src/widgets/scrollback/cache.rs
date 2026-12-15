use xylitol_tui::visible_width;

use crate::bridge::UiEntry;

use super::super::fold_hit::{FoldHitTable, FoldTarget};
use super::diff::diff_fold_key;
use super::paint::StreamingAssistantPaint;
use super::{ScrollbackFold, ScrollbackFoldDefaultsKey};

#[derive(Debug, Clone)]
pub(super) struct CachedFoldHit {
    pub(super) row_offset: usize,
    pub(super) col_start: usize,
    pub(super) col_end: usize,
    pub(super) height: usize,
    pub(super) target: FoldTarget,
}

#[derive(Debug, Default)]
pub struct ScrollbackPaintCache {
    width: usize,
    fold_defaults: Option<ScrollbackFoldDefaultsKey>,
    pub(super) entries: Vec<(u64, Vec<String>, Vec<CachedFoldHit>)>,
    pub(crate) entry_misses: u64,
    pub(crate) streaming_assistant: StreamingAssistantPaint,
}

impl ScrollbackPaintCache {
    pub fn invalidate(&mut self) {
        self.entries.clear();
        self.width = 0;
        self.fold_defaults = None;
        self.streaming_assistant.invalidate();
    }

    #[cfg(any(test, feature = "tui-testing"))]
    pub fn clear_misses(&mut self) {
        self.entry_misses = 0;
    }

    pub(super) fn prepare(&mut self, width: usize, fold: &ScrollbackFold) {
        let key = fold.defaults_key();
        if self.width != width || self.fold_defaults != Some(key) {
            self.entries.clear();
            self.streaming_assistant.invalidate();
            self.width = width;
            self.fold_defaults = Some(key);
        }
    }
}

pub(super) fn entry_fingerprint(entry: &UiEntry, fold: &ScrollbackFold) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    std::mem::discriminant(entry).hash(&mut h);
    match entry {
        UiEntry::User { text } => {
            text.hash(&mut h);
            fold.user_effective(text).hash(&mut h);
        }
        UiEntry::Assistant { text }
        | UiEntry::TruncatedAssistant { text }
        | UiEntry::ScrollNotice { text }
        | UiEntry::SystemMessage { text }
        | UiEntry::Error { text } => text.hash(&mut h),
        UiEntry::Thinking {
            id,
            text,
            elapsed_secs,
        } => {
            id.hash(&mut h);
            text.hash(&mut h);
            elapsed_secs.hash(&mut h);
            fold.thinking_effective(id).hash(&mut h);
        }
        UiEntry::Tool {
            id,
            name,
            args_preview,
            args_full,
            timeout_secs,
            tool_path,
            write_content,
            display_diff,
            output,
            is_error,
            done,
        } => {
            id.hash(&mut h);
            name.hash(&mut h);
            args_preview.hash(&mut h);
            args_full.hash(&mut h);
            timeout_secs.hash(&mut h);
            tool_path.hash(&mut h);
            write_content.hash(&mut h);
            display_diff.hash(&mut h);
            output.hash(&mut h);
            is_error.hash(&mut h);
            done.hash(&mut h);
            fold.tools_effective(id).hash(&mut h);
            fold.output_effective(id).hash(&mut h);
            fold.args_effective(id).hash(&mut h);
        }
        UiEntry::Diff {
            summary,
            display_diff,
        } => {
            summary.hash(&mut h);
            display_diff.hash(&mut h);
            let key = diff_fold_key(summary, display_diff);
            fold.tools_effective(&key).hash(&mut h);
            fold.output_effective(&key).hash(&mut h);
        }
        UiEntry::Bash {
            id,
            command,
            status,
            output,
            exclude_from_context,
        } => {
            id.hash(&mut h);
            command.hash(&mut h);
            status.hash(&mut h);
            output.hash(&mut h);
            exclude_from_context.hash(&mut h);
            fold.output_effective(id).hash(&mut h);
        }
        UiEntry::Ask {
            id,
            summary,
            detail_lines,
            phase,
            expanded,
        } => {
            id.hash(&mut h);
            summary.hash(&mut h);
            detail_lines.hash(&mut h);
            phase.hash(&mut h);
            expanded.hash(&mut h);
            fold.tools_effective(id).hash(&mut h);
        }
        UiEntry::Compaction {
            status,
            summary,
            tokens_before,
            tokens_after: _,
            detail,
            ..
        } => {
            status.hash(&mut h);
            summary.hash(&mut h);
            tokens_before.hash(&mut h);
            detail.hash(&mut h);
            fold.defaults.compaction_expanded.hash(&mut h);
        }
        UiEntry::TurnAbortMark => {}
    }
    h.finish()
}

pub(super) fn marker_cols(marker: &str) -> usize {
    visible_width(marker).max(1)
}

pub(super) fn emit_block_hits(
    fold_hits: &mut FoldHitTable,
    content_row_base: usize,
    hits: &[CachedFoldHit],
) {
    for h in hits {
        fold_hits.push_rect(
            content_row_base.saturating_add(h.row_offset),
            h.col_start,
            h.col_end,
            h.height,
            h.target.clone(),
        );
    }
}
