use std::collections::{HashMap, HashSet};

use crossterm::event::KeyEvent;
use xylitol_tui::{
    Component, Input, InputEvent, matches_key_event, printable_from_key_event, truncate_to_width,
    visible_width, with_keybindings,
};

use crate::driver::SessionListEntry;
use crate::keybindings::{key_chord, matches_binding};
use crate::layout::LayoutTheme;
use xylitol_plugin_sdk::format_session_age;

use super::search::{NameFilter, SessionScope, SortMode, filter_and_sort};

const DEFAULT_MAX_VISIBLE_SESSIONS: usize = 10;

const PREVIEW_SOFT_CAP_NUM: usize = 60;
const PREVIEW_SOFT_CAP_DEN: usize = 100;

const COL_GAP: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionResumeAction {
    Switch(String),
    Rename { id: String, name: String },
    Delete(String),
    None,
}

enum PanelSubstate {
    Normal,
    Rename { id: String, input: Input },
    ConfirmDelete(String),
}

pub struct SessionResumePanel {
    all_entries: Vec<SessionListEntry>,
    scope: SessionScope,
    sort: SortMode,
    name_filter: NameFilter,
    show_path: bool,
    show_id: bool,
    selected: usize,
    folded_parents: HashSet<String>,
    substate: PanelSubstate,
    filter: Input,
    loading: bool,
    current_session_id: Option<String>,
    current_cwd: String,
    status_line: Option<String>,
    theme: LayoutTheme,
    max_visible: usize,
}

impl SessionResumePanel {
    pub fn new(theme: LayoutTheme) -> Self {
        Self {
            all_entries: Vec::new(),
            scope: SessionScope::Current,
            sort: SortMode::Threaded,
            name_filter: NameFilter::All,
            show_path: false,
            show_id: false,
            selected: 0,
            folded_parents: HashSet::new(),
            substate: PanelSubstate::Normal,
            filter: Input::new(),
            loading: false,
            current_session_id: None,
            current_cwd: ".".into(),
            status_line: None,
            theme,
            max_visible: DEFAULT_MAX_VISIBLE_SESSIONS,
        }
    }

    pub fn set_max_visible(&mut self, max_visible: usize) {
        self.max_visible = max_visible.max(1);
    }

    #[cfg(test)]
    pub fn max_visible(&self) -> usize {
        self.max_visible
    }

    pub fn set_current_cwd(&mut self, cwd: impl Into<String>) {
        self.current_cwd = cwd.into();
    }

    pub fn load_entries(&mut self, entries: Vec<SessionListEntry>, current_id: Option<String>) {
        self.all_entries = entries;
        self.current_session_id = current_id;
        self.loading = false;
        self.selected = 0;
        self.folded_parents.clear();
        self.substate = PanelSubstate::Normal;
        self.status_line = None;
        self.filter.set_value(String::new());
        self.clamp_selection();
    }

    pub fn set_loading(&mut self, loaded: usize, total: usize) {
        self.loading = true;
        self.all_entries.clear();
        self.substate = PanelSubstate::Normal;
        self.status_line = Some(if total == 0 {
            "Loading sessions…".into()
        } else {
            format!("Loading sessions… {loaded}/{total}")
        });
    }

    pub fn apply_rename(&mut self, id: &str, name: &str) {
        if let Some(entry) = self.all_entries.iter_mut().find(|e| e.id == id) {
            entry.name = Some(name.to_string());
        }
    }

    pub fn remove_entry(&mut self, id: &str) {
        self.all_entries.retain(|e| e.id != id);
        self.clamp_selection();
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_line = Some(msg.into());
    }

    pub fn status_line(&self) -> Option<&str> {
        self.status_line.as_deref()
    }

    pub fn invalidate(&mut self) {
        self.filter.invalidate();
    }

    pub fn cancel_substate(&mut self) -> bool {
        if matches!(self.substate, PanelSubstate::Normal) {
            return false;
        }
        self.substate = PanelSubstate::Normal;
        true
    }

    fn visible_rows(&self) -> Vec<SessionListEntry> {
        if self.loading {
            return Vec::new();
        }
        let rows = filter_and_sort(
            &self.all_entries,
            self.scope,
            &self.current_cwd,
            self.name_filter,
            self.sort,
            self.filter.value(),
        );
        if self.sort != SortMode::Threaded || self.folded_parents.is_empty() {
            return rows;
        }
        let by_id: HashMap<String, SessionListEntry> = self
            .all_entries
            .iter()
            .map(|e| (e.id.clone(), e.clone()))
            .collect();
        rows.into_iter()
            .filter(|e| !is_hidden_by_fold(e, &self.folded_parents, &by_id))
            .collect()
    }

    fn has_children(&self, id: &str) -> bool {
        self.all_entries
            .iter()
            .any(|e| e.parent_session_id.as_deref() == Some(id))
    }

    fn clamp_selection(&mut self) {
        let n = self.visible_rows().len();
        if n == 0 {
            self.selected = 0;
        } else if self.selected >= n {
            self.selected = n - 1;
        }
    }

    fn selected_entry(&self) -> Option<SessionListEntry> {
        self.visible_rows().get(self.selected).cloned()
    }

    fn scope_header_title(&self) -> &'static str {
        match self.scope {
            SessionScope::Current => "Current Folder",
            SessionScope::All => "All Sessions",
        }
    }

    pub fn header_rows(&self, _width: usize) -> usize {
        if self.loading {
            return if self.status_line.is_some() { 1 } else { 0 };
        }
        if matches!(self.substate, PanelSubstate::Rename { .. }) {
            return 2;
        }
        4 + usize::from(matches!(self.substate, PanelSubstate::ConfirmDelete(_)))
            + usize::from(self.status_line.is_some())
    }

    pub fn row_index_at(&self, list_row: usize) -> Option<usize> {
        let rows = self.visible_rows();
        if rows.is_empty() {
            return None;
        }
        let total = rows.len();
        let max_vis = self.max_visible.min(total);
        let start = self
            .selected
            .saturating_sub(max_vis / 2)
            .min(total.saturating_sub(max_vis));
        let end = (start + max_vis).min(total);
        let mut line = 0usize;
        for i in start..end {
            if line == list_row {
                return Some(i);
            }
            line += 1 + usize::from(self.show_path);
        }
        None
    }

    pub fn render(&self, width: usize) -> Vec<String> {
        let w = width.max(1);
        let mut lines = Vec::new();

        if self.loading {
            if let Some(s) = &self.status_line {
                lines.push(self.theme.paint_muted(s));
            }
            return lines;
        }

        let scope_title = self.scope_header_title();
        let header = format!(
            "Resume Session ({scope_title})  {} | {}  Name: {}  Sort: {}",
            if self.scope == SessionScope::Current {
                "◉ Current"
            } else {
                "○ Current"
            },
            if self.scope == SessionScope::All {
                "◉ All"
            } else {
                "○ All"
            },
            self.name_filter.label(),
            self.sort.label(),
        );
        lines.push(
            self.theme
                .paint_muted(&truncate_to_width(&header, w, "…", true)),
        );

        let hint = format!(
            "tab scope · {} id · {} sort · {} named · {} delete · {} path · {} rename · re:<pattern> · \"phrase\"",
            key_chord("app.session.toggleId"),
            key_chord("app.session.toggleSort"),
            key_chord("app.session.toggleNamedFilter"),
            key_chord("app.session.delete"),
            key_chord("app.session.togglePath"),
            key_chord("app.session.rename"),
        );
        lines.push(
            self.theme
                .paint_muted(&truncate_to_width(&hint, w, "…", true)),
        );
        lines.push(self.theme.paint_muted(&truncate_to_width(
            "> filter… (type to search; re: / \"phrase\" supported)",
            w,
            "…",
            true,
        )));

        let filter_line = if self.filter.value().is_empty() {
            "> ".to_string()
        } else {
            format!("> {}", self.filter.value())
        };
        lines.push(truncate_to_width(&filter_line, w, "…", true));

        if let PanelSubstate::Rename { id, input } = &self.substate {
            lines.push(self.theme.paint_muted(&truncate_to_width(
                &format!("Rename {id}: (Enter save, Esc cancel)"),
                w,
                "…",
                true,
            )));
            lines.push(truncate_to_width(
                &format!("> {}", input.value()),
                w,
                "…",
                true,
            ));
            return lines;
        }

        if let PanelSubstate::ConfirmDelete(id) = &self.substate {
            lines.push(self.theme.paint_muted(&truncate_to_width(
                &format!("Delete session {id}? Enter confirm · Esc cancel"),
                w,
                "…",
                true,
            )));
        }

        if let Some(s) = &self.status_line {
            lines.push(self.theme.paint_status(&truncate_to_width(s, w, "…", true)));
        }

        let rows = self.visible_rows();
        if rows.is_empty() {
            lines.push(self.theme.paint_muted(" (no matching sessions)"));
            return lines;
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let total = rows.len();
        let max_vis = self.max_visible.min(total);
        let start = self
            .selected
            .saturating_sub(max_vis / 2)
            .min(total.saturating_sub(max_vis));
        let end = (start + max_vis).min(total);

        let id_col_w = if self.show_id {
            rows[start..end]
                .iter()
                .map(|e| visible_width(e.id.as_str()))
                .max()
                .unwrap_or(0)
        } else {
            0
        };

        for (i, entry) in rows.iter().enumerate().take(end).skip(start) {
            let primary = entry
                .name
                .as_deref()
                .filter(|s| !s.is_empty())
                .or(entry.first_message.as_deref().filter(|s| !s.is_empty()))
                .unwrap_or("—");
            let mut label = format!("{}{primary}", entry.tree_prefix);
            if self.current_session_id.as_deref() == Some(entry.id.as_str()) {
                label.push_str(" *");
            }
            if self.sort == SortMode::Threaded
                && self.has_children(&entry.id)
                && self.folded_parents.contains(&entry.id)
            {
                label = format!("⊞ {label}");
            }
            let age = format_session_age(entry.modified_unix, now);
            let right = format!("{}  {age}", entry.message_count);
            let is_selected = i == self.selected;
            let id_for_row = if self.show_id {
                Some(entry.id.as_str())
            } else {
                None
            };
            let body = format_session_row_body(&label, id_for_row, &right, w, id_col_w);

            let line = if is_selected {
                let marked = format!("{}{body}", self.theme.paint_tool_name("› "));
                self.theme.paint_selected_row(&marked, w)
            } else {
                format!("  {body}")
            };
            lines.push(line);

            if self.show_path {
                let path = entry
                    .path
                    .as_deref()
                    .or(entry.cwd.as_deref())
                    .unwrap_or("—");
                let path_line = format!(
                    "  {}",
                    truncate_to_width(&format!("  {path}"), w.saturating_sub(2), "…", true)
                );
                if is_selected {
                    lines.push(
                        self.theme
                            .paint_selected_row(&self.theme.paint_muted(&path_line), w),
                    );
                } else {
                    lines.push(self.theme.paint_muted(&path_line));
                }
            }
        }

        if total > max_vis {
            lines.push(
                self.theme
                    .paint_muted(&format!(" ({}/{})", self.selected + 1, total)),
            );
        }
        lines
    }

    pub fn select_row_at(&mut self, list_row: usize) -> Option<String> {
        let index = self.row_index_at(list_row)?;
        self.selected = index;
        self.visible_rows().get(index).map(|e| e.id.clone())
    }

    pub fn selected_session_id(&self) -> Option<String> {
        self.visible_rows().get(self.selected).map(|e| e.id.clone())
    }

    pub fn handle_input(&mut self, event: InputEvent) -> SessionResumeAction {
        if self.loading {
            return SessionResumeAction::None;
        }

        let InputEvent::Key(ref key) = event else {
            return SessionResumeAction::None;
        };

        match &mut self.substate {
            PanelSubstate::Rename { id, input } => {
                if matches_binding(key, "tui.select.confirm") {
                    let id = id.clone();
                    let name = input.value().trim().to_string();
                    self.substate = PanelSubstate::Normal;
                    if name.is_empty() {
                        self.status_line = Some("Name cannot be empty".into());
                        return SessionResumeAction::None;
                    }
                    return SessionResumeAction::Rename { id, name };
                }
                if matches_binding(key, "app.interrupt") {
                    self.substate = PanelSubstate::Normal;
                    return SessionResumeAction::None;
                }
                input.handle_input(event);
                return SessionResumeAction::None;
            }
            PanelSubstate::ConfirmDelete(_) => {
                if matches_binding(key, "tui.select.confirm") {
                    let PanelSubstate::ConfirmDelete(id) =
                        std::mem::replace(&mut self.substate, PanelSubstate::Normal)
                    else {
                        unreachable!("matched ConfirmDelete above");
                    };
                    if self.current_session_id.as_deref() == Some(id.as_str()) {
                        self.status_line = Some("Cannot delete the active session".into());
                        return SessionResumeAction::None;
                    }
                    return SessionResumeAction::Delete(id);
                }
                if matches_binding(key, "app.interrupt") {
                    self.substate = PanelSubstate::Normal;
                    return SessionResumeAction::None;
                }
                return SessionResumeAction::None;
            }
            PanelSubstate::Normal => {}
        }

        if matches_binding(key, "tui.input.tab") {
            self.scope = self.scope.toggle();
            self.clamp_selection();
            return SessionResumeAction::None;
        }
        if matches_binding(key, "app.session.toggleSort") {
            self.sort = self.sort.cycle();
            if self.sort != SortMode::Threaded {
                self.folded_parents.clear();
            }
            self.clamp_selection();
            return SessionResumeAction::None;
        }
        if matches_binding(key, "app.session.toggleNamedFilter") {
            self.name_filter = self.name_filter.toggle();
            self.clamp_selection();
            return SessionResumeAction::None;
        }
        if matches_binding(key, "app.session.togglePath") {
            self.show_path = !self.show_path;
            return SessionResumeAction::None;
        }
        if matches_binding(key, "app.session.toggleId") {
            self.show_id = !self.show_id;
            return SessionResumeAction::None;
        }
        if matches_binding(key, "app.session.rename") {
            if let Some(entry) = self.selected_entry() {
                let mut input = Input::new();
                if let Some(name) = &entry.name {
                    input.set_value(name.clone());
                }
                self.substate = PanelSubstate::Rename {
                    id: entry.id,
                    input,
                };
            }
            return SessionResumeAction::None;
        }
        if matches_binding(key, "app.session.delete") {
            if let Some(entry) = self.selected_entry() {
                if self.current_session_id.as_deref() == Some(entry.id.as_str()) {
                    self.status_line = Some("Cannot delete the active session".into());
                } else {
                    self.substate = PanelSubstate::ConfirmDelete(entry.id);
                }
            }
            return SessionResumeAction::None;
        }

        if self.sort == SortMode::Threaded && matches_tree_fold_up(key) {
            if let Some(entry) = self.selected_entry()
                && self.has_children(&entry.id)
            {
                self.folded_parents.insert(entry.id);
                self.clamp_selection();
            }
            return SessionResumeAction::None;
        }
        if self.sort == SortMode::Threaded && matches_tree_unfold_down(key) {
            if let Some(entry) = self.selected_entry() {
                self.folded_parents.remove(&entry.id);
                self.clamp_selection();
            }
            return SessionResumeAction::None;
        }

        if matches_binding(key, "tui.select.confirm") {
            if let Some(entry) = self.selected_entry() {
                return SessionResumeAction::Switch(entry.id);
            }
            return SessionResumeAction::None;
        }

        if matches_binding(key, "tui.select.up") {
            if self.selected > 0 {
                self.selected -= 1;
            }
            return SessionResumeAction::None;
        }
        if matches_binding(key, "tui.select.down") {
            let n = self.visible_rows().len();
            if n > 0 && self.selected + 1 < n {
                self.selected += 1;
            }
            return SessionResumeAction::None;
        }
        if matches_binding(key, "tui.select.pageUp") {
            self.selected = self.selected.saturating_sub(self.max_visible);
            return SessionResumeAction::None;
        }
        if matches_binding(key, "tui.select.pageDown") {
            let n = self.visible_rows().len();
            if n > 0 {
                self.selected = (self.selected + self.max_visible).min(n - 1);
            }
            return SessionResumeAction::None;
        }

        if matches_key_event(key, "backspace") {
            let mut v = self.filter.value().to_string();
            v.pop();
            self.filter.set_value(v);
            self.clamp_selection();
            return SessionResumeAction::None;
        }
        if let Some(text) = printable_from_key_event(key) {
            let mut v = self.filter.value().to_string();
            v.push_str(&text);
            self.filter.set_value(v);
            self.clamp_selection();
            return SessionResumeAction::None;
        }

        SessionResumeAction::None
    }
}

fn format_session_row_body(
    label: &str,
    id: Option<&str>,
    right: &str,
    width: usize,
    id_col_w: usize,
) -> String {
    const PREFIX_W: usize = 2;
    let right_w = visible_width(right);
    let soft_cap = (width * PREVIEW_SOFT_CAP_NUM) / PREVIEW_SOFT_CAP_DEN;

    let (id_part, id_col, id_gaps) = if let Some(id) = id {
        let id_w = visible_width(id);
        let id_col = id_col_w.max(id_w);
        (Some((id, id_w)), id_col, COL_GAP * 2)
    } else {
        (None, 0, COL_GAP)
    };

    let fixed = PREFIX_W + id_gaps + id_col + right_w;
    let preview_budget = width.saturating_sub(fixed).min(soft_cap);
    let preview = if preview_budget == 0 {
        String::new()
    } else {
        truncate_to_width(label, preview_budget, "…", true)
    };
    let preview_pad = preview_budget.saturating_sub(visible_width(&preview));

    let mut body = String::with_capacity(width.saturating_sub(PREFIX_W) + 8);
    body.push_str(&preview);
    body.push_str(&" ".repeat(preview_pad + COL_GAP));
    if let Some((id, id_w)) = id_part {
        let id_pad = id_col.saturating_sub(id_w);
        body.push_str(id);
        body.push_str(&" ".repeat(id_pad + COL_GAP));
    }
    body.push_str(right);

    let content_w = PREFIX_W + visible_width(&body);
    if content_w < width {
        body.push_str(&" ".repeat(width - content_w));
    }
    body
}

fn is_hidden_by_fold(
    entry: &SessionListEntry,
    folded: &HashSet<String>,
    by_id: &HashMap<String, SessionListEntry>,
) -> bool {
    let mut cur = entry.parent_session_id.as_deref();
    while let Some(pid) = cur {
        if folded.contains(pid) {
            return true;
        }
        cur = by_id.get(pid).and_then(|e| e.parent_session_id.as_deref());
    }
    false
}

fn matches_tree_fold_up(key: &KeyEvent) -> bool {
    with_keybindings(|kb| kb.matches_event(key, "tui.tree.foldOrUp"))
}

fn matches_tree_unfold_down(key: &KeyEvent) -> bool {
    with_keybindings(|kb| kb.matches_event(key, "tui.tree.unfoldOrDown"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity_fold::strip_ansi_live_window as strip_ansi_codes;

    fn entry(id: &str, n: usize) -> SessionListEntry {
        SessionListEntry {
            id: id.into(),
            name: Some(format!("session-{id}")),
            first_message: None,
            message_count: n,
            modified_unix: Some(1_700_000_000 + n as u64),
            parent_session_id: None,
            tree_prefix: String::new(),
            cwd: Some(".".into()),
            path: None,
        }
    }

    #[test]
    fn resume_panel_lines_fit_narrow_and_wide_widths() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..12).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, Some("s0".into()));
        panel.scope = SessionScope::All;
        panel.show_id = true;
        for w in [40usize, 80, 120] {
            for line in panel.render(w) {
                let vis = visible_width(&line);
                assert!(vis <= w, "overflow at width {w}: vis={vis} line={line:?}");
            }
        }
    }

    #[test]
    fn resume_panel_viewport_caps_rows_and_shows_scroll_info() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..30).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, None);
        panel.scope = SessionScope::All;

        let text = panel.render(80).join("\n");
        let plain = strip_ansi_codes(&text);
        let body_hits = (0..30)
            .filter(|i| plain.contains(&format!("session-s{i}")))
            .count();
        assert!(
            body_hits <= DEFAULT_MAX_VISIBLE_SESSIONS || body_hits <= panel.max_visible(),
            "viewport must cap visible sessions; got {body_hits}:\n{plain}"
        );
        assert!(
            plain.contains("(1/30)") || plain.contains("/30)"),
            "expected scroll indicator: {plain}"
        );
        assert!(
            plain.contains('›') || text.contains('›'),
            "selected row should show › cursor"
        );
        assert!(
            !text.contains("\x1b[7m"),
            "selection must not use reverse video"
        );
    }

    #[test]
    fn resume_panel_selection_moves_viewport_window() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..25).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, None);
        panel.scope = SessionScope::All;
        panel.selected = 20;
        let plain = strip_ansi_codes(&panel.render(80).join("\n"));
        assert!(
            plain.contains("session-s20"),
            "selected entry must stay in viewport: {plain}"
        );
        assert!(
            plain.contains("(21/25)"),
            "scroll info follows selection: {plain}"
        );
        assert!(
            !plain.contains("session-s0"),
            "early rows should scroll off: {plain}"
        );
    }

    #[test]
    fn resume_row_shows_full_id_when_enabled_and_soft_caps_preview() {
        let uuid = "550e8400-e29b-41d4-a716-446655440000";
        let long_title = "请给我一个表格markdown的示例以及更多说明文字用于撑满预览列";
        let width = 100usize;
        let soft_cap = (width * PREVIEW_SOFT_CAP_NUM) / PREVIEW_SOFT_CAP_DEN;
        let body =
            format_session_row_body(long_title, Some(uuid), "2  9m", width, visible_width(uuid));
        assert!(
            body.contains(uuid),
            "full session id must appear untruncated: {body}"
        );
        assert!(
            !body.contains(long_title),
            "long preview must be capped: {body}"
        );
        assert!(
            body.contains('…'),
            "capped preview should use ellipsis: {body}"
        );
        let preview_part = body.split(uuid).next().unwrap_or("");
        assert!(
            visible_width(preview_part) <= soft_cap + COL_GAP,
            "preview column budget exceeded: width={} soft_cap={soft_cap} body={body}",
            visible_width(preview_part)
        );
    }

    #[test]
    fn resume_row_never_truncates_id_when_narrow() {
        let uuid = "550e8400-e29b-41d4-a716-446655440000";
        let body = format_session_row_body(
            "very-long-preview-title",
            Some(uuid),
            "99  13h",
            48,
            visible_width(uuid),
        );
        assert!(
            body.contains(uuid),
            "id must remain complete under narrow width: {body}"
        );
        assert!(
            !body.contains("very-long-preview-title"),
            "preview yields first under pressure: {body}"
        );
    }

    #[test]
    fn resume_panel_hides_id_by_default_and_toggles_with_ctrl_u() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use xylitol_tui::InputEvent;

        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let uuid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let mut e = entry(uuid, 3);
        e.name = Some("短标题".into());
        panel.load_entries(vec![e], None);
        panel.scope = SessionScope::All;

        let plain_off = strip_ansi_codes(&panel.render(100).join("\n"));
        assert!(
            !plain_off.contains(uuid),
            "default must hide full session id: {plain_off}"
        );
        assert!(
            plain_off.contains("短标题"),
            "preview title still shown: {plain_off}"
        );
        assert!(
            plain_off.contains("ctrl+u"),
            "header should hint ctrl+u id toggle: {plain_off}"
        );

        let key = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        panel.handle_input(InputEvent::Key(key));
        let plain_on = strip_ansi_codes(&panel.render(100).join("\n"));
        assert!(
            plain_on.contains(uuid),
            "ctrl+u must show full session id: {plain_on}"
        );

        panel.handle_input(InputEvent::Key(key));
        let plain_again = strip_ansi_codes(&panel.render(100).join("\n"));
        assert!(
            !plain_again.contains(uuid),
            "second ctrl+u must hide id again: {plain_again}"
        );
    }

    #[test]
    fn resume_panel_header_rows_cover_loading_rename_confirm_and_status() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_loading(2, 5);
        assert_eq!(
            panel.header_rows(80),
            1,
            "loading keeps the status line row"
        );
        panel.status_line = None;
        assert_eq!(
            panel.header_rows(80),
            0,
            "loading without status line is empty"
        );
        panel.loading = false;
        assert_eq!(panel.header_rows(80), 4, "plain header is four rows");

        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..3).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, None);
        panel.scope = SessionScope::All;
        assert_eq!(panel.header_rows(80), 4, "entries do not change the header");

        panel.substate = PanelSubstate::Rename {
            id: "s0".into(),
            input: Input::new(),
        };
        assert_eq!(
            panel.header_rows(80),
            2,
            "rename collapses the header to two rows"
        );
        panel.substate = PanelSubstate::Normal;

        panel.substate = PanelSubstate::ConfirmDelete("s1".into());
        assert_eq!(panel.header_rows(80), 5, "confirming delete adds one row");
        panel.set_status("boom");
        assert_eq!(
            panel.header_rows(80),
            6,
            "confirm and status stack to six rows"
        );
        panel.substate = PanelSubstate::Normal;
        assert_eq!(panel.header_rows(80), 5, "status line alone adds one row");
    }

    #[test]
    fn resume_panel_row_index_at_is_none_without_visible_rows() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        assert_eq!(panel.row_index_at(0), None, "no entries loaded");
        panel.set_loading(0, 3);
        assert_eq!(panel.row_index_at(0), None, "loading hides all rows");
    }

    #[test]
    fn resume_panel_row_index_at_steps_one_row_per_entry_without_path() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..3).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, None);
        panel.scope = SessionScope::All;
        assert_eq!(panel.row_index_at(0), Some(0));
        assert_eq!(panel.row_index_at(1), Some(1));
        assert_eq!(panel.row_index_at(2), Some(2));
        assert_eq!(panel.row_index_at(3), None, "row past the last entry");
    }

    #[test]
    fn resume_panel_row_index_at_spans_two_rows_per_entry_with_path() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..3).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, None);
        panel.scope = SessionScope::All;
        panel.show_path = true;
        assert_eq!(panel.row_index_at(0), Some(0));
        assert_eq!(panel.row_index_at(1), None, "path line of the first entry");
        assert_eq!(panel.row_index_at(2), Some(1));
        assert_eq!(panel.row_index_at(3), None, "path line of the second entry");
        assert_eq!(panel.row_index_at(4), Some(2));
        assert_eq!(
            panel.row_index_at(5),
            None,
            "path line of the last entry is not selectable"
        );
    }

    #[test]
    fn resume_panel_row_index_at_clamps_window_to_tail() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..25).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, None);
        panel.scope = SessionScope::All;
        panel.set_max_visible(10);
        panel.selected = 24;
        assert_eq!(
            panel.row_index_at(0),
            Some(15),
            "window start clamps to the tail"
        );
        assert_eq!(
            panel.row_index_at(9),
            Some(24),
            "last entry ends the window"
        );
        assert_eq!(panel.row_index_at(10), None, "row past the window");
    }

    #[test]
    fn resume_panel_select_row_at_updates_selection_on_hit() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..3).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, None);
        panel.scope = SessionScope::All;
        assert_eq!(panel.select_row_at(2), Some("s2".to_string()));
        assert_eq!(panel.selected_session_id(), Some("s2".to_string()));
    }

    #[test]
    fn resume_panel_select_row_at_keeps_selection_on_miss() {
        let mut panel = SessionResumePanel::new(LayoutTheme::product_dark());
        panel.set_current_cwd(".");
        let entries: Vec<_> = (0..3).map(|i| entry(&format!("s{i}"), i)).collect();
        panel.load_entries(entries, None);
        panel.scope = SessionScope::All;
        assert_eq!(panel.select_row_at(7), None, "row past the entries");
        assert_eq!(panel.selected_session_id(), Some("s0".to_string()));
    }
}
