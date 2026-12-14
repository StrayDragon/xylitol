use std::cell::RefCell;
use std::rc::Rc;

use tokio::sync::oneshot;
use xylitol_tui::{ChoicePrompt, ChoiceQuestion, ChoiceResult, Component, InputEvent};

use super::super::theme::LayoutTheme;
use xylitol_plugin_sdk::error::XyToolError;

pub struct AskSlot {
    prompt: Option<ChoicePrompt>,
    pending: Option<Rc<RefCell<Option<ChoiceResult>>>>,
    reply: Option<oneshot::Sender<Result<String, XyToolError>>>,
    chip_row: Option<usize>,
    submit_cols: Option<(usize, usize)>,
    skip_cols: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskChip {
    Submit,
    Skip,
}

impl AskSlot {
    pub fn empty() -> Self {
        Self {
            prompt: None,
            pending: None,
            reply: None,
            chip_row: None,
            submit_cols: None,
            skip_cols: None,
        }
    }

    pub fn mount(
        theme: LayoutTheme,
        questions: Vec<ChoiceQuestion>,
        reply: oneshot::Sender<Result<String, XyToolError>>,
    ) -> Self {
        let pending: Rc<RefCell<Option<ChoiceResult>>> = Rc::new(RefCell::new(None));
        let slot = pending.clone();
        let mut prompt_theme = theme.palette().choice_prompt_theme();
        prompt_theme.rail = Some(theme.palette().accent);
        let prompt = ChoicePrompt::new(questions, prompt_theme, move |r| {
            *slot.borrow_mut() = Some(r);
        });
        Self {
            prompt: Some(prompt),
            pending: Some(pending),
            reply: Some(reply),
            chip_row: None,
            submit_cols: None,
            skip_cols: None,
        }
    }

    pub fn has_prompt(&self) -> bool {
        self.prompt.is_some()
    }

    pub fn abort(&mut self) {
        if let Some(tx) = self.reply.take() {
            let _ = tx.send(Err(XyToolError::Aborted));
        }
        self.prompt = None;
        self.pending = None;
    }

    pub fn handle_esc(&mut self) -> bool {
        if let Some(ref mut prompt) = self.prompt {
            use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
            if !prompt.finished() {
                prompt.handle_input(InputEvent::Key(KeyEvent::new(
                    KeyCode::Esc,
                    KeyModifiers::NONE,
                )));
            }
            true
        } else {
            false
        }
    }

    pub fn handle_input(&mut self, event: InputEvent) {
        if let Some(ref mut prompt) = self.prompt {
            prompt.handle_input(event);
        }
    }

    pub fn complete_if_ready(&mut self) -> Option<String> {
        let pending = self.pending.as_ref()?;
        let result = pending.borrow_mut().take()?;
        let json = result.to_ask_payload_json();
        if let Some(tx) = self.reply.take() {
            let _ = tx.send(Ok(json.clone()));
        }
        self.prompt = None;
        self.pending = None;
        Some(json)
    }

    pub fn option_index_at_local_row(&self, row: usize) -> Option<usize> {
        self.prompt.as_ref()?.option_index_at_screen_row(row as u16)
    }

    pub fn click_option(&mut self, index: usize) {
        if let Some(prompt) = &mut self.prompt {
            prompt.click_option(index);
        }
    }

    pub fn chip_at(&self, row: usize, col: usize) -> Option<AskChip> {
        if self.chip_row != Some(row) {
            return None;
        }
        if let Some((start, end)) = self.submit_cols
            && col >= start
            && col < end
        {
            return Some(AskChip::Submit);
        }
        if let Some((start, end)) = self.skip_cols
            && col >= start
            && col < end
        {
            return Some(AskChip::Skip);
        }
        None
    }

    pub fn submit(&mut self) {
        if let Some(prompt) = &mut self.prompt {
            prompt.submit();
        }
    }

    pub fn skip(&mut self) {
        if let Some(prompt) = &mut self.prompt {
            prompt.skip();
        }
    }

    pub fn invalidate(&mut self) {
        if let Some(ref mut prompt) = self.prompt {
            prompt.invalidate();
        }
    }

    pub fn render(&mut self, width: usize) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(ref mut prompt) = self.prompt {
            lines.extend(prompt.render(width.max(1)));
        }
        if self.prompt.is_some() {
            let submit = "[提交]";
            let skip = "[跳过]";
            let submit_start = 0usize;
            let submit_end = xylitol_tui::visible_width(submit);
            let skip_start = submit_end + 1;
            let skip_end = skip_start + xylitol_tui::visible_width(skip);
            self.chip_row = Some(lines.len());
            self.submit_cols = Some((submit_start, submit_end));
            self.skip_cols = Some((skip_start, skip_end));
            lines.push(format!("{submit} {skip}"));
        } else {
            self.chip_row = None;
            self.submit_cols = None;
            self.skip_cols = None;
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xylitol_tui::{ChoiceMode, ChoiceOption, ChoiceQuestion};

    fn question() -> ChoiceQuestion {
        ChoiceQuestion {
            id: "q1".into(),
            label: "Pick".into(),
            prompt: "Which?".into(),
            mode: ChoiceMode::Single,
            options: vec![ChoiceOption::new("go", "go")],
            allow_other: false,
        }
    }

    #[test]
    fn chips_and_options_are_pointer_reachable() {
        let (tx, _rx) = oneshot::channel();
        let mut slot = AskSlot::mount(LayoutTheme::default(), vec![question()], tx);
        let lines = slot.render(80);
        let chip_row = slot.chip_row.expect("chip row");
        assert_eq!(chip_row, lines.len() - 1);
        let (submit_start, _) = slot.submit_cols.expect("submit cols");
        assert_eq!(slot.chip_at(chip_row, submit_start), Some(AskChip::Submit));
        let (skip_start, _) = slot.skip_cols.expect("skip cols");
        assert_eq!(slot.chip_at(chip_row, skip_start), Some(AskChip::Skip));

        let option_row = (0..lines.len())
            .find(|row| slot.option_index_at_local_row(*row) == Some(0))
            .expect("option row");
        assert_eq!(slot.option_index_at_local_row(option_row), Some(0));

        slot.click_option(0);
        assert!(
            slot.complete_if_ready().is_some(),
            "single-choice click must answer and finish"
        );
    }

    #[test]
    fn skip_chip_finishes_without_answer() {
        let (tx, _rx) = oneshot::channel();
        let mut slot = AskSlot::mount(LayoutTheme::default(), vec![question()], tx);
        let _ = slot.render(80);
        slot.skip();
        let payload = slot.complete_if_ready().expect("skip payload");
        assert!(payload.contains("\"status\":\"skipped\""), "{payload}");
    }
}
