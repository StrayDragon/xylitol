use xylitol_tui::components::select_list::{SelectItem, SelectList};
use xylitol_tui::{Component, InputEvent};

use super::super::theme::LayoutTheme;
use crate::keybindings::matches_binding;
use crate::layout::DEFAULT_MAX_VISIBLE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportConfirmDecision {
    Accepted { path: String },
    Rejected,
}

pub enum ImportAction {
    None,
    Decide(ImportConfirmDecision),
}

pub struct ImportSlot {
    list: SelectList,
    path: String,
    chip_row: Option<usize>,
    yes_cols: Option<(usize, usize)>,
    no_cols: Option<(usize, usize)>,
}

impl ImportSlot {
    pub fn mount(theme: LayoutTheme, path: &str) -> Self {
        Self {
            path: path.to_string(),
            list: import_confirm_list(theme),
            chip_row: None,
            yes_cols: None,
            no_cols: None,
        }
    }

    pub fn set_max_visible(&mut self, max_visible: usize) {
        self.list.max_visible = max_visible;
    }

    pub fn invalidate(&mut self) {
        self.list.invalidate();
    }

    pub fn retheme(&mut self, theme: LayoutTheme) {
        self.list = import_confirm_list(theme);
    }

    pub fn handle_input(&mut self, event: InputEvent) -> ImportAction {
        let InputEvent::Key(ref key) = event else {
            return ImportAction::None;
        };
        if matches_binding(key, "tui.select.confirm") {
            let accepted = self
                .list
                .get_selected_item()
                .is_some_and(|item| item.value == "yes");
            return ImportAction::Decide(if accepted {
                ImportConfirmDecision::Accepted {
                    path: self.path.clone(),
                }
            } else {
                ImportConfirmDecision::Rejected
            });
        }
        if super::is_select_nav_key(key) {
            self.list.handle_input(event);
        }
        ImportAction::None
    }

    pub fn render(&mut self, _width: usize, theme: LayoutTheme) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(theme.paint_muted(&format!(" Replace current session with {}?", self.path)));
        let selected = self
            .list
            .get_selected_item()
            .map(|item| item.value.as_str());
        let yes = theme.paint_chip("[是]", selected == Some("yes"));
        let no = theme.paint_chip("[否]", selected == Some("no"));
        let yes_start = 0usize;
        let yes_end = xylitol_tui::visible_width("[是]");
        let no_start = yes_end + 1;
        let no_end = no_start + xylitol_tui::visible_width("[否]");
        self.chip_row = Some(lines.len());
        self.yes_cols = Some((yes_start, yes_end));
        self.no_cols = Some((no_start, no_end));
        lines.push(format!("{yes} {no}"));
        lines
    }

    pub fn chip_at(&self, row: usize, col: usize) -> Option<ImportConfirmDecision> {
        if self.chip_row != Some(row) {
            return None;
        }
        if let Some((start, end)) = self.yes_cols
            && col >= start
            && col < end
        {
            return Some(ImportConfirmDecision::Accepted {
                path: self.path.clone(),
            });
        }
        if let Some((start, end)) = self.no_cols
            && col >= start
            && col < end
        {
            return Some(ImportConfirmDecision::Rejected);
        }
        None
    }
}

fn import_confirm_list(theme: LayoutTheme) -> SelectList {
    theme.select_list(
        vec![SelectItem::new("yes", "Yes"), SelectItem::new("no", "No")],
        DEFAULT_MAX_VISIBLE,
        (8, 24),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_are_pointer_reachable() {
        let theme = LayoutTheme::default();
        let mut slot = ImportSlot::mount(theme, "/tmp/session");
        let lines = slot.render(80, theme);
        let chip_row = slot.chip_row.expect("chip row");
        assert_eq!(chip_row, lines.len() - 1);
        let (yes_start, _) = slot.yes_cols.expect("yes cols");
        let (no_start, _) = slot.no_cols.expect("no cols");
        assert_eq!(
            slot.chip_at(chip_row, yes_start),
            Some(ImportConfirmDecision::Accepted {
                path: "/tmp/session".into()
            })
        );
        assert_eq!(
            slot.chip_at(chip_row, no_start),
            Some(ImportConfirmDecision::Rejected)
        );
    }
}
