use crossterm::event::KeyEvent;
use xylitol_tui::{Component, InputEvent};

use super::super::slots::{
    AskChip, CapabilitiesAction, EditorSlot, ImportAction, McpAction, McpPromptAction,
    McpResourceAction, ModelsAction, ScenesAction, ThemesAction, TreeAction,
};
use super::UiRoot;
use super::intent::UiIntent;
use crate::keybindings::matches_binding;
use crate::session_resume::SessionResumeAction;

impl UiRoot {
    fn handle_session_details_key(&mut self, key: &KeyEvent) -> bool {
        if matches_binding(key, "app.session.sidebarWidth") {
            self.session_sidebar_width_cycle();
            return true;
        }
        if matches_binding(key, "app.session.sidebar") {
            self.click_footer_action(crate::layout::root::footer_chips::FooterAction::Sidebar);
            return true;
        }
        false
    }

    pub(super) fn handle_slot_input(&mut self, event: InputEvent) {
        if let InputEvent::Mouse(mouse) = &event
            && self.handle_pointer_input(mouse)
        {
            return;
        }
        if let InputEvent::Key(ref key) = event
            && self.handle_session_details_key(key)
        {
            return;
        }
        if matches!(&self.slot, EditorSlot::Editor) {
            self.handle_editor_keys(event);
            return;
        }
        if self.capabilities_open() {
            if self.handle_capabilities_input(event) {
                self.close_slot();
            }
            return;
        }
        let close_slot = match &mut self.slot {
            EditorSlot::Editor => false,
            EditorSlot::Tree(tree) => {
                match tree.handle_input(event) {
                    TreeAction::None => {}
                    TreeAction::Travel(id) => self.intents.request(UiIntent::TreeTravel(id)),
                    TreeAction::Fork(id) => self.intents.request(UiIntent::TreeFork(id)),
                    TreeAction::Label { id, annotation } => {
                        self.intents.request(UiIntent::TreeLabel(id, annotation));
                    }
                }
                false
            }
            EditorSlot::Choice(ask) => {
                ask.handle_input(event);
                false
            }
            EditorSlot::Models(models) => {
                if let ModelsAction::Select(choice) = models.handle_input(event) {
                    self.intents.request(UiIntent::ModelSelect(choice));
                }
                false
            }
            EditorSlot::Scenes(scenes) => {
                if let ScenesAction::Select(id) = scenes.handle_input(event) {
                    self.intents.request(UiIntent::SceneSelect(id));
                }
                false
            }
            EditorSlot::Themes(themes) => {
                if let ThemesAction::Select(name) = themes.handle_input(event) {
                    self.intents.request(UiIntent::ThemeSelect(name));
                }
                false
            }
            EditorSlot::ImportConfirm(imp) => {
                if let ImportAction::Decide(decision) = imp.handle_input(event) {
                    self.intents.request(UiIntent::ImportDecision(decision));
                }
                false
            }
            EditorSlot::SessionResume(panel) => {
                match panel.handle_input(event) {
                    SessionResumeAction::Switch(id) => {
                        self.intents.request(UiIntent::SessionResumeSelect(id));
                    }
                    SessionResumeAction::Rename { id, name } => {
                        self.intents
                            .request(UiIntent::SessionResumeRename(id, name));
                    }
                    SessionResumeAction::Delete(id) => {
                        self.intents.request(UiIntent::SessionResumeDelete(id));
                    }
                    SessionResumeAction::None => {}
                }
                false
            }
            EditorSlot::Mcp(mcp) => match mcp.handle_input(event) {
                McpAction::Close => true,
                McpAction::Authorize(server) => {
                    self.intents.request(UiIntent::McpOAuthStart(server));
                    false
                }
                McpAction::None => false,
            },
            EditorSlot::McpPrompts(prompts) => {
                let action = prompts.handle_input(event);
                if let McpPromptAction::Select(index) = action
                    && let Some(entry) = prompts.entry(index)
                {
                    self.intents.request(UiIntent::McpPromptSelect(
                        entry.server.clone(),
                        entry.name.clone(),
                    ));
                }
                matches!(action, McpPromptAction::Close)
            }
            EditorSlot::McpResources(resources) => {
                let action = resources.handle_input(event);
                if let McpResourceAction::Add(index) = action
                    && let Some(entry) = resources.entry(index)
                    && let Some(uri) = entry.uri.clone()
                {
                    self.intents.request(UiIntent::McpResourceAdd(
                        xylitol_plugin_sdk::mcp::McpResourceRef {
                            server: entry.server.clone(),
                            uri,
                        },
                    ));
                }
                matches!(action, McpResourceAction::Close)
            }
            EditorSlot::Capabilities(_) => false,
        };
        if close_slot {
            self.close_slot();
        }
    }

    fn slot_list_row(&self, row: u16) -> Option<u16> {
        if !self.slot.is_overlay() {
            return None;
        }
        let top = self.last_slot_top_row?;
        let local = (row as usize).checked_sub(top)?;
        let header_rows = match &self.slot {
            EditorSlot::Models(_)
            | EditorSlot::Themes(_)
            | EditorSlot::Mcp(_)
            | EditorSlot::McpPrompts(_)
            | EditorSlot::McpResources(_) => 1,
            EditorSlot::Capabilities(_) => 1,
            EditorSlot::Tree(tree) => tree.header_rows(self.term_cols),
            EditorSlot::SessionResume(panel) => panel.header_rows(self.term_cols),
            _ => 0,
        };
        let list_row = local.checked_sub(header_rows)?;
        u16::try_from(list_row).ok()
    }

    fn toggle_capabilities_row(&mut self, list_row: u16) -> bool {
        let action = match &mut self.slot {
            EditorSlot::Capabilities(caps) => caps.toggle_row_at(list_row),
            _ => None,
        };
        let Some(action) = action else {
            return false;
        };
        let _ = self.handle_capabilities_action(action);
        true
    }

    fn handle_slot_row_click(&mut self, row: u16) -> bool {
        let Some(list_row) = self.slot_list_row(row) else {
            return false;
        };
        if self.capabilities_open() {
            return self.toggle_capabilities_row(list_row);
        }
        if let EditorSlot::Tree(tree) = &mut self.slot {
            let previous = tree.selected_id();
            let Some(id) = tree.select_row_at(list_row) else {
                return false;
            };
            if previous.as_deref() == Some(id.as_str()) {
                self.intents.request(UiIntent::TreeTravel(id));
            }
            return true;
        }
        if let EditorSlot::SessionResume(panel) = &mut self.slot {
            let previous = panel.selected_session_id();
            let Some(id) = panel.select_row_at(list_row as usize) else {
                return false;
            };
            if previous.as_deref() == Some(id.as_str()) {
                self.intents.request(UiIntent::SessionResumeSelect(id));
            }
            return true;
        }
        let choice_local = self.slot_list_row(row);
        if let EditorSlot::Choice(ask) = &mut self.slot {
            let Some(local) = choice_local else {
                return false;
            };
            let Some(index) = ask.option_index_at_local_row(local as usize) else {
                return false;
            };
            ask.click_option(index);
            return true;
        }
        match &mut self.slot {
            EditorSlot::Models(models) => {
                let previous = models.selected_id();
                let Some(id) = models.select_row_at(list_row) else {
                    return false;
                };
                if previous.as_deref() == Some(id)
                    && let Some((model_id, thinking)) = models.confirm_selected()
                {
                    self.intents.request(UiIntent::ModelSelect(
                        super::super::models_picker::PendingModelChoice { model_id, thinking },
                    ));
                }
                true
            }
            EditorSlot::Themes(themes) => {
                let previous = themes.selected_id();
                let Some(name) = themes.select_row_at(list_row) else {
                    return false;
                };
                if previous.as_deref() == Some(name) {
                    match themes.confirm_selected() {
                        Some(theme) => self.intents.request(UiIntent::ThemeSelect(theme)),
                        None => self
                            .intents
                            .cancel(|i| matches!(i, UiIntent::ThemeSelect(_))),
                    }
                }
                true
            }
            EditorSlot::Mcp(mcp) => mcp.select_row_at(list_row).is_some(),
            EditorSlot::McpPrompts(prompts) => {
                let previous = prompts.selected_index();
                let Some(index) = prompts.select_row_at(list_row) else {
                    return false;
                };
                if previous == index
                    && let Some(entry) = prompts.entry(index)
                {
                    self.intents.request(UiIntent::McpPromptSelect(
                        entry.server.clone(),
                        entry.name.clone(),
                    ));
                }
                true
            }
            EditorSlot::McpResources(resources) => {
                let previous = resources.selected_index();
                let Some(index) = resources.select_row_at(list_row) else {
                    return false;
                };
                if previous == index
                    && let Some(entry) = resources.entry(index)
                    && let Some(uri) = entry.uri.clone()
                {
                    self.intents.request(UiIntent::McpResourceAdd(
                        xylitol_plugin_sdk::mcp::McpResourceRef {
                            server: entry.server.clone(),
                            uri,
                        },
                    ));
                }
                true
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub fn handle_slot_row_click_for_test(&mut self, row: u16) -> bool {
        self.handle_slot_row_click(row)
    }

    #[cfg(test)]
    pub fn handle_close_chip_for_test(&mut self, col: usize, row: usize) -> bool {
        if Some(row) != self.last_slot_top_row {
            return false;
        }
        let Some((start, end)) = self.last_slot_close_hit else {
            return false;
        };
        if col < start || col >= end {
            return false;
        }
        self.close_slot();
        true
    }

    fn handle_tray_pointer(&mut self, mouse: &crossterm::event::MouseEvent) -> bool {
        if self.last_tray_rows == 0 {
            return false;
        }
        if !matches!(
            mouse.kind,
            crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left)
        ) {
            return false;
        }
        if mouse.row as usize != self.tray_strip_row {
            return false;
        }
        let col = mouse.column as usize;
        let Some(hit) = self
            .last_tray_hits
            .iter()
            .find(|h| col >= h.col_start && col < h.col_end)
            .copied()
        else {
            return false;
        };
        self.mcp_tray_remove_at(hit.index)
    }

    fn handle_overlay_pointer(&mut self, mouse: &crossterm::event::MouseEvent) -> bool {
        if !matches!(
            mouse.kind,
            crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left)
        ) {
            return false;
        }
        if self.pointer_hits_slot_close_chip(mouse) {
            self.close_slot();
            return true;
        }
        if self.handle_slot_chip(mouse) {
            return true;
        }
        self.handle_slot_row_click(mouse.row)
    }

    fn handle_slot_chip(&mut self, mouse: &crossterm::event::MouseEvent) -> bool {
        let Some(top) = self.last_slot_top_row else {
            return false;
        };
        let Some(local) = (mouse.row as usize).checked_sub(top) else {
            return false;
        };
        let col = mouse.column as usize;
        match &mut self.slot {
            EditorSlot::Choice(ask) => {
                let Some(chip) = ask.chip_at(local, col) else {
                    return false;
                };
                match chip {
                    AskChip::Submit => ask.submit(),
                    AskChip::Skip => ask.skip(),
                }
                self.slot_pointer_dirty = true;
                true
            }
            EditorSlot::ImportConfirm(imp) => {
                let Some(decision) = imp.chip_at(local, col) else {
                    return false;
                };
                self.intents.request(UiIntent::ImportDecision(decision));
                self.slot_pointer_dirty = true;
                true
            }
            _ => false,
        }
    }

    fn pointer_hits_slot_close_chip(&self, mouse: &crossterm::event::MouseEvent) -> bool {
        let Some((start, end)) = self.last_slot_close_hit else {
            return false;
        };
        Some(mouse.row as usize) == self.last_slot_top_row
            && (mouse.column as usize) >= start
            && (mouse.column as usize) < end
    }

    fn handle_pointer_input(&mut self, mouse: &crossterm::event::MouseEvent) -> bool {
        if self.handle_slot_detail_pointer(mouse) {
            return true;
        }
        if self.handle_tray_pointer(mouse) {
            return true;
        }
        if self.handle_overlay_pointer(mouse) {
            return true;
        }
        match mouse.kind {
            crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left)
                if self.click_todo_bar_at(mouse.column, mouse.row) =>
            {
                self.todo_selection.clear();
                self.todo_pointer_dirty = true;
                true
            }
            crossterm::event::MouseEventKind::ScrollUp
                if self.scroll_todo_bar_at(mouse.row, -1) =>
            {
                true
            }
            crossterm::event::MouseEventKind::ScrollDown
                if self.scroll_todo_bar_at(mouse.row, 1) =>
            {
                true
            }
            _ => self.handle_todo_bar_selection(mouse),
        }
    }

    pub(super) fn handle_slot_detail_pointer(
        &mut self,
        mouse: &crossterm::event::MouseEvent,
    ) -> bool {
        let EditorSlot::Mcp(mcp) = &mut self.slot else {
            return false;
        };
        let Some(top) = self.last_slot_top_row else {
            return false;
        };
        if mcp.pointer_event(mouse, top) {
            self.slot_pointer_dirty = true;
            true
        } else {
            false
        }
    }

    fn handle_capabilities_input(&mut self, event: InputEvent) -> bool {
        let EditorSlot::Capabilities(caps) = &mut self.slot else {
            return false;
        };
        match caps.handle_input(event) {
            CapabilitiesAction::Toggle { id, enabled } => {
                self.intents
                    .request(UiIntent::CapabilityToggle(id, enabled));
                false
            }
            CapabilitiesAction::Clear => {
                self.intents.request(UiIntent::CapabilityClear);
                false
            }
            CapabilitiesAction::Close => true,
            CapabilitiesAction::None => false,
        }
    }

    fn handle_capabilities_action(&mut self, action: CapabilitiesAction) -> bool {
        match action {
            CapabilitiesAction::Toggle { id, enabled } => {
                self.intents
                    .request(UiIntent::CapabilityToggle(id, enabled));
                false
            }
            CapabilitiesAction::Clear => {
                self.intents.request(UiIntent::CapabilityClear);
                false
            }
            CapabilitiesAction::Close => true,
            CapabilitiesAction::None => false,
        }
    }

    pub fn toggle_thinking_default(&mut self) {
        self.fold.defaults.thinking_expanded = !self.fold.defaults.thinking_expanded;
        self.fold.clear_thinking_overrides();
        self.scrollback_paint.invalidate();
        self.bump_upper_gen();
    }

    pub fn reset_tools_blocks(&mut self) {
        self.fold.defaults.tools_expanded = !self.fold.defaults.tools_expanded;
        self.fold.defaults.compaction_expanded = !self.fold.defaults.compaction_expanded;
        self.fold.clear_tools_overrides();
        self.scrollback_paint.invalidate();
        self.bump_upper_gen();
    }

    pub fn toggle_tools_output_default(&mut self) {
        self.fold.defaults.tools_output_expanded = !self.fold.defaults.tools_output_expanded;
        self.fold.clear_output_overrides();
        self.bump_upper_gen();
    }

    fn handle_editor_keys(&mut self, event: InputEvent) {
        if let InputEvent::Key(ref key) = event
            && self.handle_help_key(key)
        {
            return;
        }
        if let InputEvent::Key(ref key) = event
            && self.handle_fold_key(key)
        {
            return;
        }
        if let InputEvent::Key(ref key) = event
            && self.handle_tray_key(key)
        {
            return;
        }
        self.editor.handle_input(event);
        self.sync_editor_border();
        self.drain_mcp_completion_picks();
    }

    fn handle_tray_key(&mut self, key: &KeyEvent) -> bool {
        if self.mcp_tray_is_empty() || self.editor_autocomplete_open() {
            return false;
        }
        let ctrl = key
            .modifiers
            .contains(crossterm::event::KeyModifiers::CONTROL);
        let backspace = key.code == crossterm::event::KeyCode::Backspace;
        if !backspace {
            return false;
        }
        if ctrl || self.editor.get_text().is_empty() {
            return self.mcp_tray_remove_last();
        }
        false
    }

    fn handle_fold_key(&mut self, key: &KeyEvent) -> bool {
        if matches_binding(key, "app.thinking.toggle") {
            self.toggle_thinking_default();
            return true;
        }
        if matches_binding(key, "app.tools.blocks") {
            self.reset_tools_blocks();
            return true;
        }
        if matches_binding(key, "app.tools.expand") {
            self.toggle_tools_output_default();
            return true;
        }
        if matches_binding(key, "app.activity.expandNearest") {
            let _ = self.expand_nearest_activity();
            return true;
        }
        if matches_binding(key, "app.activity.collapseNearest") {
            let _ = self.collapse_nearest_activity();
            return true;
        }
        if matches_binding(key, "app.activity.displayLevel") {
            self.cycle_display_level();
            return true;
        }
        false
    }

    fn handle_todo_bar_selection(&mut self, mouse: &crossterm::event::MouseEvent) -> bool {
        let Some(rect) = self.todo_bar_screen_rect() else {
            return false;
        };
        let in_bar = rect.contains(mouse.column, mouse.row);
        if !in_bar && !self.todo_selection.is_dragging() {
            return false;
        }
        let mut scroll = xylitol_tui::ScrollView::new(self.last_todo_plain.len().max(1));
        scroll.set_lines(self.last_todo_plain.clone());
        let dock = xylitol_tui::ScreenRect {
            row: 0,
            col: 0,
            height: 0,
            width: 0,
        };
        let mut copied = Vec::new();
        let dirty = {
            let mut sink = TodoCopySink { out: &mut copied };
            self.todo_selection
                .handle_mouse(mouse, &mut scroll, rect, dock, &mut sink)
        };
        self.todo_clipboard.append(&mut copied);
        if dirty {
            self.todo_pointer_dirty = true;
        }
        if self.todo_selection.last_event_copied() {
            self.arm_copy_notice();
        }
        in_bar || dirty
    }

    fn todo_bar_screen_rect(&self) -> Option<xylitol_tui::ScreenRect> {
        if self.last_todo_rows == 0 || self.last_todo_plain.is_empty() {
            return None;
        }
        let dock = self.last_dock_rows.max(1).min(self.term_rows);
        let dock_top = self.term_rows.saturating_sub(dock);
        let row = dock_top.saturating_add(self.last_queue_rows);
        let width = self
            .last_todo_plain
            .first()
            .map(|l| xylitol_tui::visible_width(l) as u16)
            .unwrap_or(1)
            .max(1);
        Some(xylitol_tui::ScreenRect {
            row: row as u16,
            col: 0,
            height: self.last_todo_rows as u16,
            width,
        })
    }
}

struct TodoCopySink<'a> {
    out: &'a mut Vec<String>,
}

impl xylitol_tui::ClipboardSink for TodoCopySink<'_> {
    fn copy_text(&mut self, text: &str) {
        if let Some(seq) = xylitol_tui::format_osc52(text) {
            self.out.push(seq);
        }
    }
}
