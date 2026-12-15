use std::collections::VecDeque;

use strum::IntoStaticStr;

use crate::utils::ThoughtClock;
use xylitol_plugin_sdk::session::TodoList;

fn drain_utf8_prefix(buf: &mut Vec<u8>) -> String {
    match std::str::from_utf8(buf) {
        Ok(s) => {
            let out = s.to_string();
            buf.clear();
            out
        }
        Err(e) => {
            let valid = e.valid_up_to();
            if valid == 0 {
                if e.error_len().is_some() {
                    buf.remove(0);
                    return drain_utf8_prefix(buf);
                }
                return String::new();
            }
            let out = String::from_utf8_lossy(&buf[..valid]).into_owned();
            let rest = buf[valid..].to_vec();
            *buf = rest;
            out
        }
    }
}

pub fn trailing_aborted_note(entries: &[UiEntry]) -> bool {
    matches!(
        entries.last(),
        Some(UiEntry::ScrollNotice { text })
            if text == "Aborted"
                || text == "aborted"
                || text == "Operation aborted"
                || text.starts_with("Operation aborted")
    )
}

pub(crate) fn trailing_bash_cancelled_note(entries: &[UiEntry]) -> bool {
    match entries.last() {
        Some(UiEntry::Bash {
            status: BashBlockStatus::Cancelled,
            ..
        }) => true,
        Some(UiEntry::ScrollNotice { text } | UiEntry::Error { text })
            if text.contains("(cancelled)") =>
        {
            true
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiPhase {
    Idle,
    Busy,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueBadge {
    pub steer_count: usize,
    pub follow_up_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BashBlockStatus {
    Pending,
    Success,
    Error,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AskPhase {
    Waiting,
    Answered,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskOutcome {
    Answered,
    Skipped,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompactionBlockStatus {
    Pending,
    Complete,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiEntry {
    User {
        text: String,
    },
    Assistant {
        text: String,
    },
    TruncatedAssistant {
        text: String,
    },
    Thinking {
        id: String,
        text: String,
        elapsed_secs: Option<u64>,
    },
    Tool {
        id: String,
        name: String,
        args_preview: String,
        args_full: String,
        tool_path: Option<String>,
        write_content: Option<String>,
        display_diff: Option<String>,
        output: String,
        is_error: bool,
        done: bool,
        timeout_secs: Option<u64>,
    },
    Ask {
        id: String,
        summary: String,
        detail_lines: Vec<String>,
        phase: AskPhase,
        expanded: bool,
    },
    Diff {
        summary: String,
        display_diff: String,
    },
    Bash {
        id: String,
        command: String,
        status: BashBlockStatus,
        output: String,
        exclude_from_context: bool,
    },
    Compaction {
        id: String,
        status: CompactionBlockStatus,
        summary: String,
        tokens_before: u64,
        tokens_after: Option<u64>,
        detail: Option<String>,
    },
    ScrollNotice {
        text: String,
    },
    SystemMessage {
        text: String,
    },
    Error {
        text: String,
    },
    TurnAbortMark,
}

pub const STREAMING_THINK_ID: &str = "live:streaming";

pub const SYSTEM_REMINDER_OPEN: &str = "<system-reminder>";
pub const SYSTEM_REMINDER_CLOSE: &str = "</system-reminder>";
pub const CUSTOM_TYPE_CONTEXT_REMINDER: &str = "context_reminder";
pub use xylitol_plugin_sdk::session::CUSTOM_TYPE_MCP_RESOURCE;

pub fn system_reminder_body(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let body = trimmed.strip_prefix(SYSTEM_REMINDER_OPEN)?;
    let body = body.strip_suffix(SYSTEM_REMINDER_CLOSE)?;
    Some(body.trim())
}

pub fn user_entry(text: String) -> UiEntry {
    match system_reminder_body(&text) {
        Some(body) => UiEntry::SystemMessage {
            text: body.to_string(),
        },
        None => UiEntry::User { text },
    }
}

pub fn allocate_thinking_id<'a>(
    entries: impl IntoIterator<Item = &'a UiEntry>,
    text: &str,
) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    let short = format!("{:08x}", h.finish() as u32);
    let ordinal = entries
        .into_iter()
        .filter(|e| match e {
            UiEntry::Thinking { id, .. } => id.starts_with(&format!("{short}-")),
            _ => false,
        })
        .count();
    format!("{short}-{ordinal}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum StreamingTailKind {
    Thinking,
    Assistant,
}

impl StreamingTailKind {
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiModel {
    pub entries: Vec<UiEntry>,
    pub phase: UiPhase,
    pub queue: QueueBadge,
    pub pending_steer: Vec<String>,
    pub pending_follow_up: Vec<String>,
    pub(crate) awaiting_user_bubble: VecDeque<String>,
    pub queue_item_ids: Vec<(String, String)>,
    pub status: Option<String>,
    status_placeholder: bool,
    pub streaming_assistant: String,
    pub(crate) streaming_thinking: String,
    pub(crate) streaming_think_id: Option<String>,
    pub(crate) thought_clock: ThoughtClock,
    pub(crate) current_role: Option<String>,
    bash_utf8_pending: Vec<u8>,
    pub todo: TodoList,
    pub stage_name: Option<String>,
    pub has_earlier: bool,
    pub(crate) history_notice: bool,
    pub(crate) retry_failure_streak: u32,
    pub(crate) retry_notice_index: Option<usize>,
}

impl Default for UiModel {
    fn default() -> Self {
        Self::new()
    }
}

impl UiModel {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            phase: UiPhase::Idle,
            queue: QueueBadge::default(),
            pending_steer: Vec::new(),
            pending_follow_up: Vec::new(),
            awaiting_user_bubble: VecDeque::new(),
            queue_item_ids: Vec::new(),
            status: None,
            status_placeholder: false,
            streaming_assistant: String::new(),
            streaming_thinking: String::new(),
            streaming_think_id: None,
            thought_clock: ThoughtClock::new(),
            current_role: None,
            bash_utf8_pending: Vec::new(),
            todo: TodoList::default(),
            stage_name: None,
            has_earlier: false,
            history_notice: false,
            retry_failure_streak: 0,
            retry_notice_index: None,
        }
    }

    pub fn sync_queue(&mut self, items: &[xylitol_plugin_sdk::session::QueueItem]) {
        use xylitol_plugin_sdk::session::QueueItemKind;
        let steer = items
            .iter()
            .filter(|item| item.kind == QueueItemKind::Steer)
            .count();
        let follow_up = items
            .iter()
            .filter(|item| item.kind == QueueItemKind::FollowUp)
            .count();
        self.sync_queue_depth(steer, follow_up);
    }

    pub fn sync_queue_depth(&mut self, steer_count: usize, follow_up_count: usize) {
        let previous_steer = self.queue.steer_count;
        self.queue = QueueBadge {
            steer_count,
            follow_up_count,
        };
        if previous_steer > steer_count && self.pending_steer.len() > steer_count {
            let drop_n = self.pending_steer.len() - steer_count;
            let retired: Vec<String> = self.pending_steer.drain(..drop_n).collect();
            let follow_room = follow_up_count.saturating_sub(self.pending_follow_up.len());
            let mut retired = retired.into_iter();
            for _ in 0..follow_room {
                let Some(text) = retired.next() else {
                    break;
                };
                self.pending_follow_up.push(text);
            }
            self.awaiting_user_bubble.extend(retired);
        }
    }

    // @llmanspec:req:r1180#忙碌相位推进
    pub(crate) fn settle_after_turn_boundary(&mut self) {
        if self.queue.steer_count > 0 {
            self.set_busy_status("Delivering steering");
        } else if self.queue.follow_up_count > 0 {
            self.set_busy_status("Follow-up pending");
        } else if self.phase != UiPhase::Idle {
            self.mark_idle();
        }
    }

    pub fn enqueue_steer_strip(&mut self, text: String) {
        self.pending_steer.push(text);
        self.queue.steer_count = self.pending_steer.len();
    }

    pub fn enqueue_follow_up_strip(&mut self, text: String) {
        self.pending_follow_up.push(text);
        self.queue.follow_up_count = self.pending_follow_up.len();
    }

    pub fn enqueue_follow_up_strip_first(&mut self, text: String) {
        self.pending_follow_up.insert(0, text);
        self.queue.follow_up_count = self.pending_follow_up.len();
    }

    pub fn note_queue_item_id(&mut self, text: &str, id: String) {
        self.queue_item_ids.push((text.to_string(), id));
    }

    pub fn take_queue_item_id(&mut self, text: &str) -> Option<String> {
        let pos = self.queue_item_ids.iter().position(|(t, _)| t == text)?;
        Some(self.queue_item_ids.remove(pos).1)
    }

    pub fn forget_queue_item_id(&mut self, text: &str) {
        if let Some(pos) = self.queue_item_ids.iter().position(|(t, _)| t == text) {
            self.queue_item_ids.remove(pos);
        }
    }

    pub fn clear_follow_up_strip(&mut self) -> usize {
        let cleared = self.pending_follow_up.len();
        self.pending_follow_up.clear();
        self.queue.follow_up_count = 0;
        self.awaiting_user_bubble.clear();
        cleared
    }

    pub fn clear_steer_strip(&mut self) -> usize {
        let cleared = self.pending_steer.len();
        self.pending_steer.clear();
        self.queue.steer_count = 0;
        self.awaiting_user_bubble.clear();
        cleared
    }

    pub fn pop_follow_up_strip_matching(&mut self, text: &str) {
        if let Some(pos) = self.pending_follow_up.iter().position(|t| t == text) {
            self.pending_follow_up.remove(pos);
            self.queue.follow_up_count = self.pending_follow_up.len();
        }
    }

    pub fn pop_steer_strip_matching(&mut self, text: &str) {
        if let Some(pos) = self.pending_steer.iter().position(|t| t == text) {
            self.pending_steer.remove(pos);
            self.queue.steer_count = self.pending_steer.len();
        }
    }

    pub fn take_queued_for_editor(&mut self) -> Vec<String> {
        let mut all = Vec::new();
        all.append(&mut self.pending_steer);
        all.append(&mut self.pending_follow_up);
        self.queue = QueueBadge::default();
        all
    }

    pub fn take_last_queued_for_editor(&mut self) -> Option<(String, bool)> {
        let taken = if let Some(text) = self.pending_follow_up.pop() {
            Some((text, true))
        } else {
            self.pending_steer.pop().map(|text| (text, false))
        };
        self.queue.follow_up_count = self.pending_follow_up.len();
        self.queue.steer_count = self.pending_steer.len();
        taken
    }

    pub fn take_queued_row_for_editor(&mut self, row: usize) -> Option<(String, bool)> {
        if row < self.pending_steer.len() {
            let text = self.pending_steer.remove(row);
            self.queue.steer_count = self.pending_steer.len();
            return Some((text, false));
        }
        let index = row.checked_sub(self.pending_steer.len())?;
        if index < self.pending_follow_up.len() {
            let text = self.pending_follow_up.remove(index);
            self.queue.follow_up_count = self.pending_follow_up.len();
            return Some((text, true));
        }
        None
    }

    pub fn begin_run(&mut self, user_text: &str) {
        self.retry_failure_streak = 0;
        self.retry_notice_index = None;
        let trimmed = user_text.trim();
        if !trimmed.is_empty() {
            self.entries.push(UiEntry::User {
                text: trimmed.to_string(),
            });
        }
        self.set_busy_placeholder("Working");
    }

    pub(crate) fn note_retry_failure(&mut self, attempt: u32) {
        self.retry_failure_streak = self.retry_failure_streak.saturating_add(1);
        let text = if self.retry_failure_streak == 1 {
            format!("retry failed (attempt {attempt})")
        } else {
            format!(
                "retry failed ×{} (attempt {attempt})",
                self.retry_failure_streak
            )
        };
        if let Some(index) = self.retry_notice_index
            && let Some(UiEntry::ScrollNotice { text: last }) = self.entries.get_mut(index)
            && last.starts_with("retry failed")
        {
            *last = text;
            return;
        }
        self.entries.push(UiEntry::ScrollNotice { text });
        self.retry_notice_index = Some(self.entries.len() - 1);
    }

    pub(crate) fn note_retry_success(&mut self) {
        self.retry_failure_streak = 0;
        self.retry_notice_index = None;
    }

    pub fn scrollback_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for entry in &self.entries {
            match entry {
                UiEntry::User { text } => lines.push(format!("user: {text}")),
                UiEntry::SystemMessage { text } => lines.push(format!("system: {text}")),
                UiEntry::Assistant { text } => lines.push(format!("assistant: {text}")),
                UiEntry::TruncatedAssistant { text } => {
                    lines.push(format!("assistant (truncated): {text}"))
                }
                UiEntry::Thinking { text, .. } => lines.push(format!("thinking: {text}")),
                UiEntry::Tool {
                    name,
                    output,
                    is_error,
                    done,
                    ..
                } => {
                    let state = if !done {
                        "…"
                    } else if *is_error {
                        "err"
                    } else {
                        "ok"
                    };
                    let preview: String = output.lines().take(2).collect::<Vec<_>>().join(" / ");
                    if preview.is_empty() {
                        lines.push(format!("tool:{name} [{state}]"));
                    } else {
                        lines.push(format!("tool:{name} [{state}] {preview}"));
                    }
                }
                UiEntry::Diff { summary, .. } => lines.push(format!("diff: {summary}")),
                UiEntry::Bash {
                    command,
                    status,
                    output,
                    ..
                } => {
                    lines.push(format!("bash[{status:?}]: $ {command}"));
                    if !output.is_empty() {
                        lines.push(output.clone());
                    }
                }
                UiEntry::Ask {
                    summary,
                    phase,
                    detail_lines,
                    ..
                } => {
                    lines.push(format!("ask[{phase:?}]: {summary}"));
                    for line in detail_lines {
                        lines.push(line.clone());
                    }
                }
                UiEntry::Compaction {
                    id: _,
                    status,
                    summary,
                    tokens_before,
                    tokens_after,
                    detail,
                } => match status {
                    CompactionBlockStatus::Pending => {
                        lines.push("[compaction]".into());
                        lines.push("Compacting…".into());
                    }
                    CompactionBlockStatus::Complete => {
                        lines.push("[compaction]".into());
                        match tokens_after {
                            Some(m) => lines.push(format!(
                                "Compacted from {tokens_before} → {} tokens",
                                crate::widgets::format_token_count(*m)
                            )),
                            None => lines.push(format!("Compacted from {tokens_before} tokens")),
                        }
                        if !summary.is_empty() {
                            lines.push(summary.clone());
                        }
                    }
                    CompactionBlockStatus::Failed => {
                        lines.push("[compaction]".into());
                        lines.push(
                            detail
                                .clone()
                                .unwrap_or_else(|| "compaction aborted".into()),
                        );
                    }
                },
                UiEntry::ScrollNotice { text } => lines.push(format!("scroll_notice: {text}")),
                UiEntry::Error { text } => lines.push(format!("error: {text}")),
                UiEntry::TurnAbortMark => {}
            }
        }
        for (kind, text) in self.streaming_scrollback_tails() {
            lines.push(format!("{}: {text}…", kind.as_str()));
        }
        lines
    }

    pub(crate) fn streaming_scrollback_tails(&self) -> Vec<(StreamingTailKind, &str)> {
        let mut out = Vec::new();
        if self.streaming_think_id.is_some() && !self.streaming_thinking.is_empty() {
            out.push((
                StreamingTailKind::Thinking,
                self.streaming_thinking.as_str(),
            ));
        }
        if !self.streaming_assistant.is_empty() {
            out.push((
                StreamingTailKind::Assistant,
                self.streaming_assistant.as_str(),
            ));
        }
        out
    }

    pub fn note_user_abort(&mut self) {
        self.flush_streaming();
        if !trailing_aborted_note(&self.entries) {
            self.entries.push(UiEntry::ScrollNotice {
                text: "Operation aborted".into(),
            });
        }
        self.clear_streaming_buffers();
        if self.queue.follow_up_count == 0 {
            self.phase = UiPhase::Idle;
            self.status = None;
        }
    }

    pub fn note_agent_end_reason(&mut self, reason: xylitol_plugin_sdk::AgentEndReason) {
        use xylitol_plugin_sdk::AgentEndReason;
        let text = match reason {
            AgentEndReason::UserCancel => "Operation aborted",
            AgentEndReason::ModelError => "Model error",
            AgentEndReason::MiddlewareStop => "Stopped by middleware",
            AgentEndReason::MiddlewareFault => "Middleware fault",
            AgentEndReason::ModalityUnsupported => "Unsupported input modality",
            AgentEndReason::StepLimit => "Step limit reached",
        };
        let already_last = matches!(
            self.entries.last(),
            Some(UiEntry::ScrollNotice { text: existing }) if existing == text
        );
        if !already_last {
            self.entries
                .push(UiEntry::ScrollNotice { text: text.into() });
        }
    }

    pub fn clear_streaming_buffers(&mut self) {
        self.streaming_thinking.clear();
        self.streaming_think_id = None;
        self.streaming_assistant.clear();
        self.thought_clock.reset();
        self.current_role = None;
    }

    pub(crate) fn has_streaming_content(&self) -> bool {
        !self.streaming_assistant.is_empty() || !self.streaming_thinking.is_empty()
    }

    pub fn note_bash_cancelled(&mut self) {
        self.bash_utf8_pending.clear();
        let mut updated = false;
        for entry in self.entries.iter_mut().rev() {
            if let UiEntry::Bash { status, output, .. } = entry {
                if matches!(
                    *status,
                    BashBlockStatus::Pending | BashBlockStatus::Cancelled
                ) {
                    *status = BashBlockStatus::Cancelled;
                    if !output.contains("(cancelled)") {
                        if !output.is_empty() {
                            output.push('\n');
                        }
                        output.push_str("(cancelled)");
                    }
                    updated = true;
                }
                break;
            }
        }
        if !updated && !trailing_bash_cancelled_note(&self.entries) {
            self.entries.push(UiEntry::ScrollNotice {
                text: "(cancelled)".into(),
            });
        }
        if self.queue.follow_up_count == 0 {
            self.phase = UiPhase::Idle;
            self.status = None;
        }
    }

    pub fn begin_bash_block(&mut self, command: &str, exclude_from_context: bool) {
        let ordinal = self
            .entries
            .iter()
            .filter(|e| matches!(e, UiEntry::Bash { .. }))
            .count();
        self.entries.push(UiEntry::Bash {
            id: format!("bash-live-{ordinal}"),
            command: command.to_string(),
            status: BashBlockStatus::Pending,
            output: String::new(),
            exclude_from_context,
        });
        self.bash_utf8_pending.clear();
        self.set_busy_placeholder("Running");
    }

    pub fn bash_block_id_from_command(prior: &[UiEntry], command: &str) -> String {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut h = DefaultHasher::new();
        command.hash(&mut h);
        let ordinal = prior
            .iter()
            .filter(|e| matches!(e, UiEntry::Bash { .. }))
            .count();
        format!("bash-cmd-{:016x}-{ordinal}", h.finish())
    }

    pub fn append_bash_output(&mut self, chunk: &[u8]) {
        self.bash_utf8_pending.extend_from_slice(chunk);
        let decoded = drain_utf8_prefix(&mut self.bash_utf8_pending);
        if decoded.is_empty() {
            return;
        }
        for entry in self.entries.iter_mut().rev() {
            if let UiEntry::Bash { status, output, .. } = entry {
                if *status == BashBlockStatus::Pending {
                    output.push_str(&decoded);
                }
                break;
            }
        }
    }

    pub fn finish_bash_block(&mut self, status: BashBlockStatus, body: String) {
        self.bash_utf8_pending.clear();
        for entry in self.entries.iter_mut().rev() {
            if let UiEntry::Bash {
                status: st, output, ..
            } = entry
            {
                if *st == BashBlockStatus::Pending {
                    *st = status;
                    *output = body;
                }
                break;
            }
        }
    }

    pub fn upsert_compaction_block(&mut self, entry: UiEntry) {
        let UiEntry::Compaction { id, .. } = &entry else {
            return;
        };
        let id = id.clone();
        if let Some(slot) = self
            .entries
            .iter_mut()
            .find(|e| matches!(e, UiEntry::Compaction { id: existing, .. } if *existing == id))
        {
            *slot = entry;
        } else {
            self.entries.push(entry);
        }
    }

    pub fn on_stream_closed_without_agent_end(&mut self) {
        if self.phase == UiPhase::Busy && self.queue.follow_up_count == 0 {
            self.phase = UiPhase::Idle;
            self.status = None;
        }
    }

    pub(crate) fn flush_streaming(&mut self) {
        self.flush_streaming_elapsed(None);
    }

    pub(crate) fn flush_streaming_truncated(&mut self) {
        self.flush_thinking_elapsed(None);
        if !self.streaming_assistant.is_empty() {
            self.entries.push(UiEntry::TruncatedAssistant {
                text: std::mem::take(&mut self.streaming_assistant),
            });
        } else {
            self.flush_streaming();
        }
    }

    pub(crate) fn flush_streaming_elapsed(&mut self, elapsed_override: Option<u64>) {
        self.flush_thinking_elapsed(elapsed_override);
        if !self.streaming_assistant.is_empty() {
            self.entries.push(UiEntry::Assistant {
                text: std::mem::take(&mut self.streaming_assistant),
            });
        }
    }

    pub(crate) fn flush_thinking_elapsed(&mut self, elapsed_override: Option<u64>) {
        if self.streaming_thinking.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.streaming_thinking);
        self.streaming_think_id = None;
        let elapsed_secs = match elapsed_override {
            Some(secs) => Some(secs),
            None => {
                if !self.thought_clock.has_ended() {
                    self.thought_clock.stamp_end();
                }
                self.thought_clock.elapsed_secs()
            }
        };
        self.thought_clock.reset();
        let id = allocate_thinking_id(&self.entries, &text);
        self.entries.push(UiEntry::Thinking {
            id,
            text,
            elapsed_secs,
        });
    }

    pub fn mark_idle(&mut self) {
        self.phase = UiPhase::Idle;
        self.status = None;
    }

    pub fn steer_rows(&self) -> &[String] {
        &self.pending_steer
    }

    pub fn follow_up_rows(&self) -> &[String] {
        &self.pending_follow_up
    }

    pub fn has_pending_queue(&self) -> bool {
        !self.pending_steer.is_empty() || !self.pending_follow_up.is_empty()
    }

    pub fn pending_queue_len(&self) -> usize {
        self.pending_steer.len() + self.pending_follow_up.len()
    }

    pub fn queue_contains(&self, text: &str) -> bool {
        self.steer_contains(text) || self.follow_up_contains(text)
    }

    pub fn steer_contains(&self, text: &str) -> bool {
        self.pending_steer.iter().any(|row| row == text)
    }

    pub fn follow_up_contains(&self, text: &str) -> bool {
        self.pending_follow_up.iter().any(|row| row == text)
    }

    pub fn stage_name(&self) -> Option<&str> {
        self.stage_name.as_deref()
    }

    pub fn record_stage_name(&mut self, name: Option<&str>) {
        self.stage_name = name.map(str::to_string);
    }

    pub fn todo_list(&self) -> TodoList {
        self.todo.clone()
    }

    pub fn set_todo_list(&mut self, list: TodoList) {
        self.todo = TodoList::new(list.items);
    }

    pub fn streaming_think_id(&self) -> Option<&str> {
        self.streaming_think_id.as_deref()
    }

    pub fn streaming_matches(&self, other: &Self) -> bool {
        self.streaming_assistant == other.streaming_assistant
            && self.streaming_thinking == other.streaming_thinking
            && self.streaming_think_id == other.streaming_think_id
    }

    pub fn clear_streaming_assistant(&mut self) {
        self.streaming_assistant.clear();
    }

    pub fn clear_idle_stream_buffers(&mut self) {
        self.clear_streaming_assistant();
        self.streaming_thinking.clear();
    }

    pub fn append_assistant_delta(&mut self, text: &str) {
        if self.streaming_think_id.is_some() {
            self.thought_clock.stamp_end();
            self.flush_thinking_elapsed(None);
        }
        self.streaming_assistant.push_str(text);
    }

    pub fn append_thinking_delta(&mut self, text: &str) {
        if self.streaming_think_id.is_none() {
            self.streaming_think_id = Some(STREAMING_THINK_ID.into());
            self.thought_clock.stamp_start();
        }
        self.streaming_thinking.push_str(text);
    }

    pub fn live_think_idle(&self) -> bool {
        self.streaming_think_id.is_none() && self.streaming_thinking.is_empty()
    }

    pub fn streaming_thinking_latest_line(&self) -> &str {
        self.streaming_thinking.lines().last().unwrap_or("").trim()
    }

    pub fn apply_busy_label(&mut self, label: &str) {
        self.phase = UiPhase::Busy;
        if self.status_is_placeholder() {
            self.status = Some(label.to_string());
        }
    }

    pub fn apply_history_notice(
        &mut self,
        text: Option<String>,
        is_notice: impl Fn(&UiEntry) -> bool,
    ) {
        match (text, self.history_notice) {
            (Some(text), true) => {
                if let Some(UiEntry::ScrollNotice { text: current }) =
                    self.entries.iter_mut().find(|entry| is_notice(entry))
                {
                    *current = text;
                }
                self.history_notice = true;
            }
            (Some(text), false) => {
                self.entries.insert(0, UiEntry::ScrollNotice { text });
                self.history_notice = true;
            }
            (None, true) => {
                if let Some(pos) = self.entries.iter().position(is_notice) {
                    self.entries.remove(pos);
                }
                self.history_notice = false;
            }
            (None, false) => {}
        }
    }

    pub fn set_busy_status(&mut self, status: impl Into<String>) {
        self.set_busy_placeholder(status);
        self.status_placeholder = false;
    }

    pub fn set_busy_placeholder(&mut self, status: impl Into<String>) {
        self.phase = UiPhase::Busy;
        self.status = Some(status.into());
        self.status_placeholder = true;
    }

    pub fn status_is_placeholder(&self) -> bool {
        self.status_placeholder || self.status.is_none()
    }

    pub(crate) fn maybe_idle_after_agent_end(&mut self) {
        self.settle_after_turn_boundary();
    }
}
