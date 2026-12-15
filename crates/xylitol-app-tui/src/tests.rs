use super::bridge::{UiModel, UiPhase, apply_xy_event};
use super::harness::{TestTerminal, alt_enter_event, enter_event, esc_event};
use super::host::{HostEvent, HostSession, LayoutMode, TOO_SMALL_HINT, is_too_small};
use super::layout::{UiRoot, build_root};
use super::widgets::FoldTarget;
use crate::driver::XyEvent;
use xylitol_tui::utils::strip_ansi_codes as strip_ansi;
use xylitol_tui::{Component, InputEvent, MockClock, Terminal};

// ==== Shared fixtures ==== ~keep
fn mouse_at(
    kind: crossterm::event::MouseEventKind,
    col: u16,
    row: u16,
) -> crossterm::event::MouseEvent {
    use crossterm::event::{KeyModifiers, MouseEvent};
    MouseEvent {
        kind,
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn footer_line(lines: &[String]) -> String {
    let plain: Vec<String> = lines.iter().map(|l| strip_ansi(l)).collect();
    if plain
        .last()
        .is_some_and(|l| l.contains("? shortcuts") || l.contains("? / Esc close"))
    {
        plain
            .get(plain.len().saturating_sub(2))
            .cloned()
            .unwrap_or_default()
    } else {
        plain.last().cloned().unwrap_or_default()
    }
}

fn step_left_click(session: &mut HostSession<TestTerminal>, col: u16, row: u16) {
    use crossterm::event::{MouseButton, MouseEventKind};
    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Down(MouseButton::Left),
            col,
            row,
        ))))
        .unwrap();
    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Up(MouseButton::Left),
            col,
            row,
        ))))
        .unwrap();
}

fn painted_row(session: &HostSession<TestTerminal>, needle: &str) -> u16 {
    session
        .tui
        .last_painted_lines()
        .iter()
        .position(|line| strip_ansi(line).contains(needle))
        .unwrap_or_else(|| {
            panic!(
                "painted transcript must contain {needle:?}; lines={:?}",
                session
                    .tui
                    .last_painted_lines()
                    .iter()
                    .map(|line| strip_ansi(line))
                    .collect::<Vec<_>>()
            )
        }) as u16
}

fn painted_fold_header_row(
    session: &HostSession<TestTerminal>,
    root: &std::rc::Rc<std::cell::RefCell<UiRoot>>,
    target: &FoldTarget,
    needle: &str,
) -> (u16, u16) {
    let row = painted_row(session, needle);
    let region = root
        .borrow()
        .fold_hits()
        .regions
        .iter()
        .find(|region| &region.target == target)
        .cloned()
        .unwrap_or_else(|| panic!("fold target {target:?} must be registered"));
    let col = region.col_start as u16;
    let hit = session
        .tui
        .hit_id_at(col, row)
        .unwrap_or_else(|| panic!("painted row {row} ({needle:?}) must hit {target:?}"));
    assert_eq!(
        root.borrow().fold_hits().target_for_hit(hit),
        Some(target.clone()),
        "painted row {row} ({needle:?}) must map to {target:?}"
    );
    (row, col)
}

fn click_fold_header(
    session: &mut HostSession<TestTerminal>,
    root: &std::rc::Rc<std::cell::RefCell<UiRoot>>,
    target: &FoldTarget,
    needle: &str,
) -> u16 {
    let (row, col) = painted_fold_header_row(session, root, target, needle);
    step_left_click(session, col, row);
    row
}

fn fold_hit_screen_row(
    session: &HostSession<TestTerminal>,
    root: &std::rc::Rc<std::cell::RefCell<UiRoot>>,
    target: &FoldTarget,
) -> u16 {
    let hits = root.borrow();
    let region = hits
        .fold_hits()
        .regions
        .iter()
        .find(|region| &region.target == target)
        .cloned()
        .unwrap_or_else(|| panic!("fold target {target:?} must be registered"));
    let transcript_rows = hits.fold_hits().transcript_rows as usize;
    let content_len = session
        .tui
        .application_owned_content_lines()
        .map(|lines| lines.len())
        .unwrap_or(0);
    let pad = transcript_rows.saturating_sub(content_len.min(transcript_rows));
    let row = (region.content_row + pad).saturating_sub(hits.fold_hits().scroll_top) as u16;
    let hit = session
        .tui
        .hit_id_at(region.col_start as u16, row)
        .unwrap_or_else(|| panic!("computed row {row} must hit {target:?}"));
    assert_eq!(
        hits.fold_hits().target_for_hit(hit),
        Some(target.clone()),
        "computed row {row} must map to {target:?}"
    );
    row
}

fn fold_hit_col(root: &std::rc::Rc<std::cell::RefCell<UiRoot>>, target: &FoldTarget) -> u16 {
    root.borrow()
        .fold_hits()
        .regions
        .iter()
        .find(|region| &region.target == target)
        .map(|region| region.col_start as u16)
        .unwrap_or_else(|| panic!("fold target {target:?} must be registered"))
}

fn ctrl_c_event() -> InputEvent {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    InputEvent::Key(KeyEvent {
        code: KeyCode::Char('c'),
        modifiers: KeyModifiers::CONTROL,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    })
}

fn alt_up_event() -> InputEvent {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    InputEvent::Key(KeyEvent {
        code: KeyCode::Up,
        modifiers: KeyModifiers::ALT,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    })
}

fn ctrl_v_event() -> InputEvent {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    InputEvent::Key(KeyEvent {
        code: KeyCode::Char('v'),
        modifiers: KeyModifiers::CONTROL,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    })
}

fn arrow_up_event() -> InputEvent {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    InputEvent::Key(KeyEvent {
        code: KeyCode::Up,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    })
}

fn char_key_event(ch: char) -> InputEvent {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    InputEvent::Key(KeyEvent {
        code: KeyCode::Char(ch),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    })
}

fn activity_turn(user: &str, tool_id: &str, path: &str, asst: &str) -> Vec<super::bridge::UiEntry> {
    vec![
        super::bridge::UiEntry::User { text: user.into() },
        super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: tool_id.into(),
            name: "read".into(),
            args_preview: path.into(),
            args_full: String::new(),
            tool_path: Some(path.into()),
            write_content: None,
            display_diff: None,
            output: "ok".into(),
            is_error: false,
            done: true,
        },
        super::bridge::UiEntry::Assistant { text: asst.into() },
    ]
}

fn ask_args_fixture() -> xylitol_plugin_sdk::ask::AskArgs {
    use xylitol_plugin_sdk::ask::{AskModeArg, AskOptionArg, AskQuestionArg};
    xylitol_plugin_sdk::ask::AskArgs {
        questions: vec![AskQuestionArg {
            id: "next".into(),
            prompt: "continue?".into(),
            label: Some("Next".into()),
            mode: AskModeArg::Single,
            options: vec![
                AskOptionArg {
                    value: "go".into(),
                    label: "Go on".into(),
                    description: None,
                    recommended: true,
                },
                AskOptionArg {
                    value: "halt".into(),
                    label: "Halt".into(),
                    description: None,
                    recommended: false,
                },
            ],
            allow_other: false,
        }],
    }
}

fn history_message(
    id: &str,
    parent: Option<&str>,
    text: &str,
) -> xylitol_plugin_sdk::session::SessionEntry {
    use xylitol_plugin_sdk::session::{
        EntryBase, MessageEntry, SessionEntry, fixture_message_json,
    };

    SessionEntry::Message(MessageEntry {
        base: EntryBase {
            entry_type: "message".into(),
            id: id.into(),
            parent_id: parent.map(str::to_string),
            timestamp: 0,
        },
        message: fixture_message_json("user", text),
    })
}

fn request_load_earlier(session: &HostSession<TestTerminal>) {
    session
        .ui_root()
        .expect("product ui")
        .borrow_mut()
        .toggle_fold_target(crate::FoldTarget::LoadEarlier);
}

fn question_key_event() -> InputEvent {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    InputEvent::Key(KeyEvent {
        code: KeyCode::Char('?'),
        modifiers: KeyModifiers::SHIFT,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    })
}

struct ScriptedLines {
    state: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

impl Component for ScriptedLines {
    fn render(&mut self, _width: usize) -> Vec<String> {
        self.state.borrow().clone()
    }
    fn handle_input(&mut self, _event: InputEvent) {}
    fn invalidate(&mut self) {}
}

fn scripted_lines_session(
    state: &std::rc::Rc<std::cell::RefCell<Vec<String>>>,
) -> HostSession<TestTerminal> {
    let lines = state.clone();
    HostSession::new(TestTerminal::new(80, 24), move |_| {
        vec![Box::new(ScriptedLines {
            state: lines.clone(),
        })]
    })
}

fn set_scripted_lines(state: &std::rc::Rc<std::cell::RefCell<Vec<String>>>, lines: &[&str]) {
    *state.borrow_mut() = lines.iter().map(|s| s.to_string()).collect();
}

mod render_degrade_log {
    use std::sync::{Mutex, OnceLock};

    static RECORDS: OnceLock<Mutex<Vec<(log::Level, String, String)>>> = OnceLock::new();

    fn records() -> &'static Mutex<Vec<(log::Level, String, String)>> {
        RECORDS.get_or_init(|| Mutex::new(Vec::new()))
    }

    struct Capture;

    impl log::Log for Capture {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.level() <= log::Level::Warn
        }

        fn log(&self, record: &log::Record<'_>) {
            records()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((
                    record.level(),
                    record.target().to_string(),
                    record.args().to_string(),
                ));
        }

        fn flush(&self) {}
    }

    pub(crate) fn install() {
        let _ = log::set_boxed_logger(Box::new(Capture));
        log::set_max_level(log::LevelFilter::Warn);
    }

    pub(crate) fn warnings_for(target: &str) -> Vec<String> {
        records()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .filter(|(level, t, _)| *level == log::Level::Warn && t == target)
            .map(|(_, _, m)| m.clone())
            .collect()
    }
}

struct OverwideFrameStub;

impl Component for OverwideFrameStub {
    fn render(&mut self, _width: usize) -> Vec<String> {
        vec!["x".repeat(90)]
    }

    fn handle_input(&mut self, _event: InputEvent) {}

    fn invalidate(&mut self) {}
}

struct MinimalFrameStub;

impl Component for MinimalFrameStub {
    fn render(&mut self, _width: usize) -> Vec<String> {
        vec!["degraded hint frame".to_string()]
    }

    fn handle_input(&mut self, _event: InputEvent) {}

    fn invalidate(&mut self) {}
}

fn mount_fixed_zone(cols: u16, rows: u16) -> String {
    let session = HostSession::new_product_ui(TestTerminal::new(cols, rows));
    let root = session.ui_root().expect("ui root").clone();
    {
        let mut root = root.borrow_mut();
        // Pin the layout meta so the baseline is machine-independent (no $HOME ~keep
        // or repo-path leakage into the snapshot). ~keep
        root.set_layout_meta("~/Projects/xylitol".to_string(), "NOT-SET".to_string());
        root.set_term_rows(rows as usize);
        root.set_term_cols(cols as usize);
    }
    // Trim trailing padding per line: the terminal fills rows with spaces and ~keep
    // that padding carries no layout meaning, while snapshot files must stay ~keep
    // free of trailing whitespace for the prek whitespace hook. ~keep
    root.borrow_mut()
        .render(cols as usize)
        .into_iter()
        .map(|line| line.trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

// ==== Terminal lifecycle, TooSmall & render gating ==== ~keep
#[test]
fn too_small_predicate() {
    assert!(is_too_small(39, 24));
    assert!(is_too_small(80, 5));
    assert!(!is_too_small(40, 6));
}

#[test]
fn harness_min_size_shows_hint() {
    let mut session = HostSession::new(TestTerminal::new(20, 3), build_root);
    assert_eq!(session.mode(), LayoutMode::TooSmall);
    session.render_now().expect("render");
    let joined = session.tui.terminal.frames().concat();
    assert!(
        joined.contains(TOO_SMALL_HINT),
        "expected hint in writes, got: {joined:?}"
    );
}

#[test]
fn harness_resize_to_ready() {
    let mut session = HostSession::new(TestTerminal::new(20, 3), build_root);
    assert_eq!(session.mode(), LayoutMode::TooSmall);
    session
        .step(HostEvent::Resize { cols: 80, rows: 24 })
        .unwrap();
    session.render_now().unwrap();
    assert_eq!(session.mode(), LayoutMode::Ready);
    let joined = session.tui.terminal.frames().concat();
    assert!(
        joined.contains('─') || joined.contains("model-name") || joined.contains("~/"),
        "expected editor border or footer layout, got: {joined:?}"
    );
}

#[test]
fn harness_too_small_hint_safe_at_cjk_underfull_width() {
    for cols in [1u16, 5, 9, 10, 12] {
        let mut session = HostSession::new(TestTerminal::new(cols, 3), build_root);
        assert_eq!(session.mode(), LayoutMode::TooSmall);
        session
            .render_now()
            .unwrap_or_else(|e| panic!("TooSmallHint must render at width {cols}: {e}"));
    }
}

#[test]
fn harness_extreme_shrink_then_restore_recovers_ready() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.render_now().unwrap();
    assert_eq!(session.mode(), LayoutMode::Ready);

    session
        .step(HostEvent::Resize { cols: 8, rows: 3 })
        .expect("tiny resize must not exit");
    assert_eq!(session.mode(), LayoutMode::TooSmall);
    session.render_now().expect("hint at tiny size");

    session
        .step(HostEvent::Resize { cols: 80, rows: 24 })
        .expect("restore must not exit");
    session.render_now().unwrap();
    assert_eq!(session.mode(), LayoutMode::Ready);
}

#[test]
fn harness_never_calls_terminal_start() {
    let mut session = HostSession::new(TestTerminal::new(80, 24), build_root);
    session.render_now().unwrap();
    session
        .step(HostEvent::Input(InputEvent::Paste("hi".into())))
        .unwrap();
    assert!(
        !session.tui.terminal.started(),
        "HostSession must not call Terminal::start"
    );
}

#[test]
fn mouse_moved_does_not_request_render_by_default() {
    use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.render_now().unwrap();
    assert!(!session.tui.is_render_requested());
    let selection_row = painted_row(&session, "XYlitol");

    session
        .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        })))
        .unwrap();
    assert!(
        !session.tui.is_render_requested(),
        "Moved must not schedule a frame"
    );

    session
        .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: selection_row,
            modifiers: KeyModifiers::NONE,
        })))
        .unwrap();
    assert!(
        session.tui.is_render_requested(),
        "ApplicationOwned Left Down begins selection and must schedule a frame"
    );
    session.render_now().unwrap();
    assert!(!session.tui.is_render_requested());

    let frames = session.engine_frame_count();
    session
        .step(HostEvent::Input(InputEvent::Key(
            crossterm::event::KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
        )))
        .unwrap();
    assert!(
        session.engine_frame_count() > frames || session.tui.is_render_requested(),
        "Key path must still schedule or paint a frame"
    );
}

#[test]
fn application_owned_host_coalesced_wheel_paints_once_without_tick_tail() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 12));
    let mut clock = MockClock::new();
    let t0 = clock.peek();
    session.tui.set_clock(Box::new(clock.clone()));
    for i in 0..40 {
        session.push_scroll_notice(format!("wheel-history-{i:02}"));
    }
    session.render_now().expect("seed long AO viewport");
    session.tui.terminal.clear_frames();
    let frames_before = session.tui.frame_count();
    let notch = session.tui.application_owned_wheel_notch();

    session
        .apply_ao_wheel_delta(-(notch * 2))
        .expect("coalesced wheel delta");

    assert_eq!(session.tui.frame_count(), frames_before + 1);
    assert!(
        session.tui.last_render_perf().ao_reprojected,
        "host coalesce should take the cached AO reproject path"
    );
    assert!(!session.tui.is_render_requested());
    assert!(
        !session.wants_busy_tick(),
        "normal wheel motion must not leave a residual busy-tick tail"
    );
    assert!(
        !session.tui.terminal.frames().is_empty(),
        "the coalesced viewport delta should paint immediately"
    );

    let frames_after_first = session.tui.frame_count();
    clock.advance(std::time::Duration::from_millis(5));
    session.tui.set_clock(Box::new(clock.clone()));
    session.tui.request_render(true);
    session.tui.try_render().expect("forced repaint");
    let frames_after_forced = session.tui.frame_count();
    assert_eq!(
        frames_after_forced,
        frames_after_first + 1,
        "forced repaint must paint"
    );
    clock.advance(std::time::Duration::from_millis(1));
    session.tui.set_clock(Box::new(clock.clone()));
    session
        .apply_ao_wheel_delta(-notch)
        .expect("continuous wheel delta");
    assert_eq!(
        session.tui.frame_count(),
        frames_after_forced,
        "continuous wheel paint should respect the independent 60fps cap"
    );
    let deadline = session
        .tui
        .application_owned_wheel_render_deadline()
        .expect("capped wheel paint must expose its exact deadline");
    assert_eq!(
        deadline,
        t0 + std::time::Duration::from_millis(16),
        "wheel deadline must be based on the previous paint, not a fresh host tick"
    );
    session
        .apply_ao_wheel_delta(-notch)
        .expect("additional wheel delta before deadline");
    clock.advance(std::time::Duration::from_millis(5));
    session.tui.set_clock(Box::new(clock.clone()));
    assert_eq!(
        session.tui.application_owned_wheel_render_deadline(),
        Some(deadline),
        "new wheel input must not restart the existing paint deadline"
    );
    assert!(
        !session.wants_busy_tick(),
        "wheel deadline owns this wake; the generic busy ticker must not add delay"
    );
    session.tui.render_now().expect("flush capped wheel paint");
    assert!(
        session
            .tui
            .application_owned_wheel_render_deadline()
            .is_none()
    );
    assert!(!session.wants_busy_tick());
}

#[test]
fn inline_unhandled_mouse_down_does_not_request_render() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut session = HostSession::new_product_ui_with_meta_mode(
        TestTerminal::new(80, 24),
        "/tmp".into(),
        "model".into(),
        xylitol_tui::InteractionMode::Inline,
    );
    session.render_now().unwrap();
    assert!(!session.tui.is_render_requested());

    session
        .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 2,
            modifiers: KeyModifiers::NONE,
        })))
        .unwrap();
    assert!(
        !session.tui.is_render_requested(),
        "Inline unhandled mouse Down must not schedule a frame"
    );
}

#[test]
fn product_tui_source_has_no_tui_start_call() {
    let sources = [
        ("lib.rs", include_str!("lib.rs")),
        ("host/mod.rs", include_str!("host/mod.rs")),
        ("effects/mod.rs", include_str!("effects/mod.rs")),
        ("effects/slash/mod.rs", include_str!("effects/slash/mod.rs")),
        (
            "effects/slash/misc.rs",
            include_str!("effects/slash/misc.rs"),
        ),
        (
            "effects/slash/compact.rs",
            include_str!("effects/slash/compact.rs"),
        ),
        ("effects/designing.rs", include_str!("effects/designing.rs")),
        (
            "effects/slash/model.rs",
            include_str!("effects/slash/model.rs"),
        ),
        (
            "effects/slash/session.rs",
            include_str!("effects/slash/session.rs"),
        ),
        (
            "effects/pending_ui/mod.rs",
            include_str!("effects/pending_ui/mod.rs"),
        ),
        (
            "effects/pending_ui/clipboard.rs",
            include_str!("effects/pending_ui/clipboard.rs"),
        ),
        (
            "effects/pending_ui/import.rs",
            include_str!("effects/pending_ui/import.rs"),
        ),
        (
            "effects/pending_ui/models.rs",
            include_str!("effects/pending_ui/models.rs"),
        ),
        (
            "effects/pending_ui/resume.rs",
            include_str!("effects/pending_ui/resume.rs"),
        ),
        (
            "effects/pending_ui/theme.rs",
            include_str!("effects/pending_ui/theme.rs"),
        ),
        (
            "effects/pending_ui/tree.rs",
            include_str!("effects/pending_ui/tree.rs"),
        ),
        (
            "effects/pending_ui/scenes.rs",
            include_str!("effects/pending_ui/scenes.rs"),
        ),
        ("effects/bang.rs", include_str!("effects/bang.rs")),
        ("commands.rs", include_str!("commands.rs")),
        ("layout/root/mod.rs", include_str!("layout/root/mod.rs")),
        (
            "layout/root/slot_input.rs",
            include_str!("layout/root/slot_input.rs"),
        ),
        ("layout/slots/mod.rs", include_str!("layout/slots/mod.rs")),
        ("terminal_guard.rs", include_str!("terminal_guard.rs")),
        ("bridge/mod.rs", include_str!("bridge/mod.rs")),
        ("bridge/model.rs", include_str!("bridge/model.rs")),
    ];
    for (name, src) in sources {
        for line in src.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") || trimmed.starts_with("//!") || trimmed.starts_with('*') {
                continue;
            }
            assert!(
                !trimmed.contains("TUI::start")
                    && !trimmed.contains(".start_with_flag")
                    && !trimmed.contains("tui.start("),
                "{name}: product must not call TUI::start — line: {trimmed}"
            );
        }
    }
}

#[test]
fn quit_event_stops_session() {
    let mut session = HostSession::new(TestTerminal::new(80, 24), build_root);
    session.step(HostEvent::Quit).unwrap();
    assert!(session.should_quit());
}

#[test]
fn idle_tick_skips_paint_when_clean() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.render_now().expect("warm");
    let frames = session.tui.frame_count();
    session.step(HostEvent::Tick).expect("tick");
    assert!(
        !session.tui.is_render_requested(),
        "idle Tick must not schedule a frame"
    );
    assert_eq!(
        session.tui.frame_count(),
        frames,
        "idle Tick must not paint when nothing is dirty"
    );
}

#[test]
fn interaction_mode_defaults_to_application_owned() {
    let session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    assert_eq!(
        session.tui.interaction_mode(),
        xylitol_tui::InteractionMode::ApplicationOwned
    );
    assert!(
        session.tui.application_session_active(),
        "product default MUST begin ApplicationOwned session"
    );
    assert!(session.tui.mouse_capture_enabled());
    assert_eq!(
        crate::TuiRunOptions::default().interaction_mode,
        xylitol_tui::InteractionMode::ApplicationOwned
    );
}

#[test]
fn lab_inline_env_selects_inline_at_construction() {
    assert_eq!(
        crate::lab_interaction_mode(Some("1")),
        xylitol_tui::InteractionMode::Inline
    );
    assert_eq!(
        crate::lab_interaction_mode(Some(" true ")),
        xylitol_tui::InteractionMode::Inline
    );
    assert_eq!(
        crate::lab_interaction_mode(Some("YES")),
        xylitol_tui::InteractionMode::Inline
    );
    assert_eq!(
        crate::lab_interaction_mode(Some("0")),
        xylitol_tui::InteractionMode::ApplicationOwned
    );
    assert_eq!(
        crate::lab_interaction_mode(None),
        xylitol_tui::InteractionMode::ApplicationOwned
    );
}

#[test]
fn interaction_application_owned_at_construction_registers_dock() {
    let mut session = HostSession::new_product_ui_with_meta_mode(
        TestTerminal::new(80, 24),
        "/tmp".into(),
        "model".into(),
        xylitol_tui::InteractionMode::ApplicationOwned,
    );
    assert!(session.tui.application_session_active());
    assert!(session.tui.mouse_capture_enabled());
    assert!(session.tui.dock_rows() >= 4);
    session.render_now().unwrap();
    assert!(session.tui.dock_rows() >= 4);
}

// ==== Harness pump: keys, slash & steering ==== ~keep
#[test]
fn harness_ctrl_c_clears_editor_then_quits() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text("keep me");

    session.step(HostEvent::Input(ctrl_c_event())).unwrap();
    assert!(
        !session.should_quit(),
        "non-empty editor must clear, not quit"
    );
    assert!(
        root.borrow().editor_text().is_empty(),
        "Ctrl+C should clear editor"
    );

    session.step(HostEvent::Input(ctrl_c_event())).unwrap();
    assert!(
        session.should_quit(),
        "second Ctrl+C on empty editor should quit"
    );
}

#[test]
fn harness_ctrl_c_consumed_before_editor_insert() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text("x");
    session.step(HostEvent::Input(ctrl_c_event())).unwrap();
    assert_eq!(root.borrow().editor_text(), "");
    assert!(!session.should_quit());
}

#[test]
fn harness_busy_enter_queues_steer() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    root.borrow_mut().set_editor_text("nudge");
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert_eq!(session.take_steer().as_deref(), Some("nudge"));
    assert!(root.borrow().editor_text().is_empty());
    assert_eq!(session.ui_model().pending_steer, vec!["nudge".to_string()]);
    assert!(
        !session.ui_model().entries.iter().any(
            |e| matches!(e, super::bridge::UiEntry::ScrollNotice { text } if text.contains("[steer]"))
        ),
        "steer must not be a scrollback system wall: {:?}",
        session.ui_model().entries
    );
    let frame = root.borrow_mut().render(80);
    assert!(
        frame
            .iter()
            .any(|l| l.contains("Steering") && l.contains("nudge")),
        "missing Steering strip: {frame:?}"
    );
    assert!(
        frame.iter().any(|l| l.contains("click a row to recall it")),
        "missing dequeue hint: {frame:?}"
    );
    assert!(!root.borrow().tree_open());
}

#[test]
fn harness_busy_steer_expands_paste_marker() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    let pasted = (0..12)
        .map(|i| format!("steer{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    session
        .step(HostEvent::Input(InputEvent::Paste(pasted.clone())))
        .unwrap();
    assert!(
        root.borrow()
            .editor_display_text()
            .contains("[paste #1 +12 lines]")
    );
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert_eq!(session.take_steer().as_deref(), Some(pasted.as_str()));
}

#[test]
fn harness_busy_alt_enter_queues_follow_up() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    root.borrow_mut().set_editor_text("later");
    session.step(HostEvent::Input(alt_enter_event())).unwrap();
    assert_eq!(session.take_follow_up().as_deref(), Some("later"));
    assert!(root.borrow().editor_text().is_empty());
    assert_eq!(
        session.ui_model().pending_follow_up,
        vec!["later".to_string()]
    );
    let frame = root.borrow_mut().render(80);
    let follow_idx = frame
        .iter()
        .position(|l| l.contains("Follow-up") && l.contains("later"))
        .unwrap_or_else(|| panic!("missing Follow-up strip: {frame:?}"));
    let status_idx = frame
        .iter()
        .position(|l| l.contains("Assembling") || l.contains("Working"))
        .unwrap_or_else(|| panic!("missing busy status: {frame:?}"));
    assert!(
        follow_idx < status_idx,
        "Follow-up must sit above status/spinner; follow={follow_idx} status={status_idx}; {frame:?}"
    );
    assert!(
        status_idx - follow_idx <= 4,
        "Follow-up must be docked next to status (not under startup card); gap={}; {frame:?}",
        status_idx - follow_idx
    );
}

#[test]
fn harness_busy_alt_up_restores_queued_to_editor() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    root.borrow_mut().set_editor_text("nudge");
    session.step(HostEvent::Input(enter_event())).unwrap();
    let _ = session.take_steer();
    root.borrow_mut().set_editor_text("draft");
    session.step(HostEvent::Input(alt_up_event())).unwrap();
    assert!(session.take_dequeue_one());
    assert!(session.ui_model().pending_steer.is_empty());
    assert_eq!(
        root.borrow().editor_text(),
        "nudge",
        "Alt+Up recalls the newest queued message over the draft"
    );
}

#[tokio::test]
async fn busy_follow_ups_accumulate_and_recall_lifo() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");

    for text in ["hi", "你是谁", "你有什么工具"] {
        root.borrow_mut().set_editor_text(text);
        session.step(HostEvent::Input(alt_enter_event())).unwrap();
    }
    assert_eq!(
        session.ui_model().pending_follow_up,
        vec![
            "hi".to_string(),
            "你是谁".to_string(),
            "你有什么工具".to_string()
        ],
        "every follow-up must accumulate, not overwrite"
    );
    let frame = root.borrow_mut().render(80);
    let follow_rows: Vec<&String> = frame.iter().filter(|l| l.contains("Follow-up")).collect();
    assert!(
        follow_rows.iter().any(|l| l.contains("hi")),
        "queued row must show: {frame:?}"
    );
    assert!(
        follow_rows.iter().any(|l| l.contains("你是谁")),
        "queued row must show: {frame:?}"
    );
    assert!(
        frame
            .iter()
            .any(|l| l.contains("Follow-up") && l.contains("你有什么工具"))
    );

    root.borrow_mut().set_editor_text("draft");
    session.step(HostEvent::Input(alt_up_event())).unwrap();
    assert_eq!(
        root.borrow().editor_text(),
        "你有什么工具",
        "Alt+Up recalls the newest queued message"
    );
    session.step(HostEvent::Input(alt_up_event())).unwrap();
    assert_eq!(root.borrow().editor_text(), "你是谁");
    session.step(HostEvent::Input(alt_up_event())).unwrap();
    assert_eq!(root.borrow().editor_text(), "hi");
    assert!(session.ui_model().pending_follow_up.is_empty());
}

#[tokio::test]
async fn queue_row_click_recalls_that_row_only() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    root.borrow_mut().set_editor_text("nudge");
    session.step(HostEvent::Input(enter_event())).unwrap();
    root.borrow_mut().set_editor_text("later");
    session.step(HostEvent::Input(alt_enter_event())).unwrap();
    assert_eq!(session.ui_model().pending_steer.len(), 1);
    assert_eq!(session.ui_model().pending_follow_up.len(), 1);

    assert!(session.recall_queue_row(1));
    assert_eq!(root.borrow().editor_text(), "later");
    assert_eq!(
        session.ui_model().pending_steer.len(),
        1,
        "steer row untouched"
    );
    assert!(session.ui_model().pending_follow_up.is_empty());
}

#[tokio::test]
async fn idle_alt_enter_queues_follow_up_not_submit() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text("later");
    session.step(HostEvent::Input(alt_enter_event())).unwrap();
    assert!(
        session.take_follow_up().is_some(),
        "idle Alt+Enter must queue a follow-up"
    );
    assert_eq!(
        session.ui_model().pending_follow_up,
        vec!["later".to_string()],
        "the queued follow-up must show in the strip"
    );
    assert!(root.borrow().editor_text().is_empty());
}

#[tokio::test]
async fn assembly_gate_queues_every_submit() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = crate::harness::ScriptedDriver::new();
    driver.set_tools_frozen(false);
    session.latch_assembly_gate();

    for text in ["hi", "你是谁", "你有什么工具"] {
        root.borrow_mut().set_editor_text(text);
        session.step(HostEvent::Input(enter_event())).unwrap();
    }
    let mut stream = None;
    crate::effects::drain_pending(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    assert_eq!(
        session.ui_model().pending_steer,
        vec![
            "hi".to_string(),
            "你是谁".to_string(),
            "你有什么工具".to_string()
        ],
        "every Enter during the assembly gate must queue as steering"
    );
    let frame = root.borrow_mut().render(80);
    let steer_rows: Vec<&String> = frame.iter().filter(|l| l.contains("Steering")).collect();
    assert!(
        steer_rows.iter().any(|l| l.contains("hi")),
        "queued row must show: {frame:?}"
    );
    assert!(
        steer_rows.iter().any(|l| l.contains("你是谁")),
        "queued row must show: {frame:?}"
    );
    assert!(
        frame
            .iter()
            .any(|l| l.contains("Steering") && l.contains("你有什么工具"))
    );
}

#[tokio::test]
async fn gated_row_recall_keeps_other_rows() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = crate::harness::ScriptedDriver::new();
    driver.set_tools_frozen(false);
    session.latch_assembly_gate();
    for text in ["hi", "你是谁", "你有什么工具"] {
        root.borrow_mut().set_editor_text(text);
        session.step(HostEvent::Input(enter_event())).unwrap();
    }
    let mut stream = None;
    crate::effects::drain_pending(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    assert!(session.recall_queue_row(1));
    assert_eq!(root.borrow().editor_text(), "你是谁");
    assert_eq!(
        session.ui_model().pending_steer,
        vec!["hi".to_string(), "你有什么工具".to_string()],
        "recalling one row must not clear the rest"
    );
}

#[test]
fn assembly_gate_expires_after_max_hold() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.latch_assembly_gate();
    assert!(session.assembly_gate_latched());
    assert!(!session.assembly_gate_expired());
    session.release_assembly_gate();
    assert!(!session.assembly_gate_latched());
    assert!(!session.assembly_gate_expired());
}

#[test]
fn harness_busy_esc_requests_abort_not_tree() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    session.step(HostEvent::Input(esc_event())).unwrap();
    assert!(session.take_abort());
    assert!(
        !root.borrow().tree_open(),
        "busy Esc must not open stub tree"
    );
}

#[test]
fn harness_busy_ctrl_c_aborts_not_quit() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text(String::new());
    session.on_turn_started("hello");
    session.step(HostEvent::Input(ctrl_c_event())).unwrap();
    assert!(session.take_abort(), "busy Ctrl+C must latch abort");
    assert!(
        !session.should_quit(),
        "busy Ctrl+C must not quit even with empty editor"
    );
    assert!(!root.borrow().tree_open());
}

#[test]
fn harness_busy_ctrl_c_with_draft_still_aborts() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text("steer draft");
    session.on_turn_started("hello");
    session.step(HostEvent::Input(ctrl_c_event())).unwrap();
    assert!(session.take_abort());
    assert!(!session.should_quit());
    assert_eq!(root.borrow().editor_text(), "steer draft");
}

#[test]
fn harness_idle_slash_exit_quits() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text("/exit");
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert!(session.should_quit());
    assert!(session.take_submit().is_none());
}

#[test]
fn harness_idle_unknown_slash_stays_alive() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text("/nope");
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert!(!session.should_quit());
    assert!(session.take_submit().is_none());
    assert!(
        session.ui_model().entries.iter().any(
            |e| matches!(e, super::bridge::UiEntry::ScrollNotice { text } if text.contains("unknown"))
        ),
        "unknown slash note missing: {:?}",
        session.ui_model().entries
    );
}

#[test]
fn harness_idle_slash_model_pending() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text("/model");
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert_eq!(
        session.take_slash(),
        Some(super::commands::PendingSlash::OpenModels)
    );
}

#[tokio::test]
async fn harness_double_esc_opens_session_tree() {
    use super::harness::{ScriptedDriver, harness_sample_message_history_tree, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_message_history_tree(harness_sample_message_history_tree());
    let mut stream = None;
    root.borrow_mut().set_editor_text("");
    session.step(HostEvent::Input(esc_event())).unwrap();
    assert!(!root.borrow().tree_open(), "single Esc must not open tree");
    session.step(HostEvent::Input(esc_event())).unwrap();
    assert!(
        !root.borrow().tree_open(),
        "tree opens after async XyDriver fetch"
    );
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    assert_eq!(driver.session_tree_calls(), 1);
    assert!(
        root.borrow().tree_open(),
        "double Esc on empty editor should open session tree"
    );
    session.render_now().unwrap();
    let joined = session.tui.terminal.frames().concat();
    assert!(
        joined.contains("Session tree"),
        "expected tree layout; got: {joined}"
    );
    assert!(
        joined.contains("user:") && joined.contains("hello"),
        "live tree must render themed kind prefix + plain label; got: {joined}"
    );
}

#[test]
fn harness_esc_closes_session_tree() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut()
        .open_session_tree_for_test(super::layout::sample_tree_nodes_for_test(), Some("u2"));
    assert!(root.borrow().tree_open());
    session.step(HostEvent::Input(esc_event())).unwrap();
    assert!(!root.borrow().tree_open());
}

#[tokio::test]
async fn harness_enter_travel_closes_tree() {
    use super::harness::{ScriptedDriver, harness_sample_session_messages, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_session_messages(harness_sample_session_messages());
    let mut stream = None;
    root.borrow_mut()
        .open_session_tree_at_for_test(super::layout::sample_tree_nodes_for_test(), "u2");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    assert!(!root.borrow().tree_open());
    assert_eq!(driver.travel_calls(), vec!["u2".to_string()]);
    session.render_now().unwrap();
    let joined = session.tui.terminal.frames().concat();
    assert!(
        joined.contains("history @ u2"),
        "expected travel transcript banner; got: {joined}"
    );
    let entries = &session.ui_model().entries;
    assert!(
        !matches!(
            entries.first(),
            Some(super::bridge::UiEntry::ScrollNotice { text }) if text.contains("history @")
        ),
        "history @ MUST NOT be prepended as entries[0]; got: {entries:?}"
    );
    assert!(
        matches!(
            entries.last(),
            Some(super::bridge::UiEntry::ScrollNotice { text }) if text.contains("history @ u2")
        ),
        "history @ MUST trail (above input); got: {entries:?}"
    );
}

#[tokio::test]
async fn harness_enter_user_prefills_editor() {
    use super::harness::{ScriptedDriver, harness_sample_session_messages, pump_host_driver};
    use xylitol_plugin_sdk::session::{SessionTreeKind, SessionTreeTravel};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_session_messages(harness_sample_session_messages());
    driver.set_travel_override(
        "u1",
        SessionTreeTravel {
            kind: SessionTreeKind::MessageHistory,
            selected_id: "u1".into(),
            leaf_id: None,
            editor_text: Some("hello".into()),
        },
    );
    let mut stream = None;
    root.borrow_mut()
        .open_session_tree_at_for_test(super::layout::sample_tree_nodes_for_test(), "u1");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    assert!(!root.borrow().tree_open());
    assert_eq!(
        root.borrow().editor_text(),
        "hello",
        "user travel must prefill editor_text from XyDriver travel"
    );
    assert_eq!(driver.travel_calls(), vec!["u1".to_string()]);
}

#[tokio::test]
async fn harness_enter_assistant_does_not_prefill() {
    use super::harness::{ScriptedDriver, harness_sample_session_messages, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_session_messages(harness_sample_session_messages());
    let mut stream = None;
    root.borrow_mut()
        .open_session_tree_at_for_test(super::layout::sample_tree_nodes_for_test(), "a1");
    assert!(
        root.borrow().editor_text().is_empty(),
        "tree open clears editor before travel"
    );
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    assert!(!root.borrow().tree_open());
    assert!(
        root.borrow().editor_text().is_empty(),
        "non-user travel must not prefill; got {:?}",
        root.borrow().editor_text()
    );
    assert_eq!(driver.travel_calls(), vec!["a1".to_string()]);
}

#[test]
fn harness_editor_slot_mutex_and_esc_closes() {
    use super::layout::{EditorSlot, EditorSlotKind};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();

    root.borrow_mut()
        .open_slot_for_test(EditorSlot::choice_shell());
    assert_eq!(root.borrow().slot(), EditorSlotKind::Choice);
    let frame = root.borrow_mut().render(80);
    assert!(
        !frame.iter().any(|l| l.contains("Session tree")),
        "slots are mutually exclusive: {frame:?}"
    );

    root.borrow_mut()
        .open_session_tree_for_test(super::layout::sample_tree_nodes_for_test(), Some("u2"));
    assert_eq!(root.borrow().slot(), EditorSlotKind::Tree);
    assert!(root.borrow().tree_open());

    session.step(HostEvent::Input(esc_event())).unwrap();
    assert_eq!(root.borrow().slot(), EditorSlotKind::Editor);

    root.borrow_mut()
        .open_slot_for_test(EditorSlot::choice_shell());
    session.step(HostEvent::Input(esc_event())).unwrap();
    assert_eq!(root.borrow().slot(), EditorSlotKind::Editor);
}

#[test]
fn harness_busy_esc_aborts_not_tree_slot() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    assert_eq!(root.borrow().slot(), super::layout::EditorSlotKind::Editor);
    session.step(HostEvent::Input(esc_event())).unwrap();
    assert!(session.take_abort());
    assert_eq!(
        root.borrow().slot(),
        super::layout::EditorSlotKind::Editor,
        "busy Esc must abort and MUST NOT open Tree"
    );
}

#[test]
fn harness_xy_events_update_ui_model_and_transcript() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.on_turn_started("hello");
    session
        .step(HostEvent::Xy(Box::new(XyEvent::TextDelta("Hi".into()))))
        .unwrap();
    session
        .step(HostEvent::Xy(Box::new(XyEvent::QueueUpdate {
            items: vec![xylitol_plugin_sdk::session::QueueItem {
                id: "qs0".into(),
                kind: xylitol_plugin_sdk::session::QueueItemKind::Steer,
                preview: "s0".into(),
            }],
        })))
        .unwrap();
    assert_eq!(session.ui_model().phase, UiPhase::Busy);
    assert_eq!(session.ui_model().queue.steer_count, 1);

    session
        .step(HostEvent::Xy(Box::new(XyEvent::AgentEnd {
            reason: None,
            messages: vec![],
        })))
        .unwrap();
    assert_eq!(session.ui_model().phase, UiPhase::Idle);
    assert!(!session.run_active());

    session.render_now().unwrap();
    let joined = session.tui.terminal.frames().concat();
    assert!(
        joined.contains("hello") && joined.contains("Hi"),
        "expected bridge scrollback; got: {joined}"
    );
    assert!(
        joined.contains('❯') || joined.contains("> hello"),
        "expected user glyph prefix; got: {joined}"
    );
}

#[test]
fn harness_middle_turn_end_keeps_busy() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.on_turn_started("x");
    session
        .step(HostEvent::Xy(Box::new(XyEvent::StepEnd { step_index: 0 })))
        .unwrap();
    assert_eq!(session.ui_model().phase, UiPhase::Busy);
    assert!(session.run_active());
}

#[test]
fn harness_idle_enter_queues_submit() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    for i in 0..40 {
        session.push_scroll_notice(format!("submit-scroll-{i:02}"));
    }
    session.render_now().expect("seed long transcript");
    let notch = session.tui.application_owned_wheel_notch();
    assert!(session.tui.application_owned_scroll_by(-(notch * 2)));

    root.borrow_mut().set_editor_text("run me");
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert_eq!(session.take_submit().as_deref(), Some("run me"));
    assert!(root.borrow().editor_text().is_empty());
    assert!(
        !session.tui.application_owned_scroll_by(notch),
        "successful Enter submit must already be following the transcript bottom"
    );
}

#[test]
fn harness_empty_enter_follows_bottom_without_submit() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    for i in 0..40 {
        session.push_scroll_notice(format!("empty-enter-scroll-{i:02}"));
    }
    session.render_now().expect("seed long transcript");
    let notch = session.tui.application_owned_wheel_notch();
    assert!(session.tui.application_owned_scroll_by(-(notch * 2)));

    session.step(HostEvent::Input(enter_event())).unwrap();

    assert!(session.take_submit().is_none());
    assert!(
        !session.tui.application_owned_scroll_by(notch),
        "empty Enter must follow the transcript bottom without submitting"
    );

    assert!(session.tui.application_owned_scroll_by(-(notch * 2)));
    root.borrow_mut()
        .open_slot_for_test(super::layout::EditorSlot::choice_shell());
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert!(
        session.tui.application_owned_scroll_by(notch),
        "Enter in a non-Editor slot must not force the transcript to the bottom"
    );
}

#[test]
fn harness_app_thinking_toggle_action_unbound_by_default() {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    assert!(!root.borrow().fold().defaults.thinking_expanded);
    session
        .step(HostEvent::Input(InputEvent::Key(KeyEvent {
            code: KeyCode::Char('t'),
            modifiers: KeyModifiers::CONTROL,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        })))
        .unwrap();
    assert!(
        !root.borrow().fold().defaults.thinking_expanded,
        "ctrl+t default chord is contracted (mat32)"
    );
}

// ==== Harness: copy, trust & reload gates ==== ~keep
#[tokio::test]
async fn harness_idle_slash_reload_keeps_history_and_calls_runtime() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.push_scroll_notice("seed history");
    let before = session.ui_model().entries.len();

    let mut driver = ScriptedDriver::new();
    driver.set_dollar_skill_catalog_for_driver(vec![("demo".into(), "demo skill".into())]);
    let mut stream = None;

    root.borrow_mut().set_editor_text("/reload");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(driver.reload_runtime_calls(), 1);
    assert_eq!(
        session.ui_model().entries.len(),
        before + 1,
        "reload must append one scroll notice, not clear history"
    );
    assert!(
        session.ui_model().entries.iter().any(
            |e| matches!(e, UiEntry::ScrollNotice { text } if text.contains("Reload:") && text.contains("skills:"))
        ),
        "expected reload system report; got {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn harness_history_copy_last_copies_assistant() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("prompt");
    session
        .step(HostEvent::Xy(Box::new(XyEvent::TextDelta(
            "copy-me-please".into(),
        ))))
        .unwrap();
    session
        .step(HostEvent::Xy(Box::new(XyEvent::AgentEnd {
            reason: None,
            messages: Vec::new(),
        })))
        .unwrap();
    session.push_scroll_notice("trailing scroll notice");

    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    root.borrow_mut().set_editor_text("/history-copy-last");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(driver.copy_text_calls(), vec!["copy-me-please".to_string()]);
    assert!(
        root.borrow()
            .client_notice_bodies_for_test()
            .iter()
            .any(|b| b == "Copied Last Msg"),
        "success must arm Copied Last Msg stack: {:?}",
        root.borrow().client_notice_bodies_for_test()
    );
    assert!(
        session.ui_model().entries.iter().all(
            |e| !matches!(e, UiEntry::ScrollNotice { text } if text.contains("Copied last assistant"))
        ),
        "success must not trail Copied last assistant: {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn harness_history_copy_last_empty_prompts() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    root.borrow_mut().set_editor_text("/history-copy-last");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert!(driver.copy_text_calls().is_empty());
    assert!(
        session.ui_model().entries.iter().any(
            |e| matches!(e, UiEntry::ScrollNotice { text } if text.contains("no assistant message"))
        ),
        "expected empty note; got {:?}",
        session.ui_model().entries
    );
    assert!(
        root.borrow()
            .client_notice_bodies_for_test()
            .iter()
            .all(|b| b != "Copied Last Msg"),
        "empty list must not arm the stack: {:?}",
        root.borrow().client_notice_bodies_for_test()
    );
}

#[tokio::test]
async fn harness_busy_history_copy_last_still_copies() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("first");
    session
        .step(HostEvent::Xy(Box::new(XyEvent::TextDelta("A".into()))))
        .unwrap();
    session
        .step(HostEvent::Xy(Box::new(XyEvent::AgentEnd {
            reason: None,
            messages: Vec::new(),
        })))
        .unwrap();
    session.on_turn_started("busy again");
    assert!(session.is_busy());

    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    root.borrow_mut().set_editor_text("/history-copy-last");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(driver.copy_text_calls(), vec!["A".to_string()]);
    assert!(
        root.borrow()
            .client_notice_bodies_for_test()
            .iter()
            .any(|b| b == "Copied Last Msg"),
        "busy must still arm Copied Last Msg: {:?}",
        root.borrow().client_notice_bodies_for_test()
    );
}

#[tokio::test]
async fn harness_history_copy_emits_pending_osc52_on_terminal() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("prompt");
    session
        .step(HostEvent::Xy(Box::new(XyEvent::TextDelta(
            "osc52-payload".into(),
        ))))
        .unwrap();
    session
        .step(HostEvent::Xy(Box::new(XyEvent::AgentEnd {
            reason: None,
            messages: Vec::new(),
        })))
        .unwrap();

    let mut driver = ScriptedDriver::new();
    let osc = "\x1b]52;c;dGVzdA==\x07";
    driver.set_next_copy_pending_osc52(Some(osc.into()));
    let mut stream = None;
    root.borrow_mut().set_editor_text("/history-copy-last");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert!(
        session
            .tui
            .terminal
            .frames()
            .iter()
            .any(|f| f.contains(osc)),
        "host must write deferred OSC 52 via Terminal before render; frames={:?}",
        session.tui.terminal.frames()
    );
}

#[tokio::test]
async fn harness_idle_slash_trust_persists_without_reload() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;
    use crate::driver::ProjectTrustMode;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    let mut stream = None;

    root.borrow_mut().set_editor_text("/trust");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(
        driver.persist_project_trust_calls(),
        vec![ProjectTrustMode::TrustCwd]
    );
    assert_eq!(driver.reload_runtime_calls(), 0);
    assert!(
        session.ui_model().entries.iter().any(|e| matches!(
            e,
            UiEntry::ScrollNotice { text }
                if text.contains("trusted")
                    && (text.contains("/reload") || text.contains("restart"))
        )),
        "expected trust+reload hint; got {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn harness_busy_slash_trust_refused() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    assert!(session.is_busy());

    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    root.borrow_mut().set_editor_text("/trust");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert!(driver.persist_project_trust_calls().is_empty());
    assert_eq!(driver.reload_runtime_calls(), 0);
    assert!(
        session.ui_model().entries.iter().any(
            |e| matches!(e, UiEntry::ScrollNotice { text } if text.contains("agent busy") && text.contains("/trust"))
        ),
        "expected busy refuse; got {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn harness_busy_slash_reload_refused() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    assert!(session.is_busy());

    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    root.borrow_mut().set_editor_text("/reload");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(driver.reload_runtime_calls(), 0);
    assert!(
        session.ui_model().entries.iter().any(
            |e| matches!(e, UiEntry::ScrollNotice { text } if text.contains("agent busy") && text.contains("/reload"))
        ),
        "expected busy refuse note; got {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn harness_busy_slash_session_name_allows_not_steer() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    assert!(session.is_busy());

    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    root.borrow_mut().set_editor_text("/session-name my-run");
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert!(
        session.take_steer().is_none(),
        "Allow slash must not enqueue steer"
    );
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(driver.set_session_name_calls(), vec!["my-run".to_string()]);
    assert!(
        session.ui_model().entries.iter().any(|e| matches!(
            e,
            UiEntry::ScrollNotice { text } if text.contains("Session name set")
        )),
        "expected name set note; got {:?}",
        session.ui_model().entries
    );
}

#[test]
fn harness_busy_unknown_slash_not_steered() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    session.on_turn_started("hello");
    root.borrow_mut().set_editor_text("/totally-unknown");
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert!(session.take_steer().is_none());
    assert!(
        session.ui_model().entries.iter().any(|e| matches!(
            e,
            super::bridge::UiEntry::ScrollNotice { text }
                if text.contains("unknown command not steered")
        )),
        "got {:?}",
        session.ui_model().entries
    );
}

// ==== Harness: paste, history seed & resume ==== ~keep
#[test]
fn harness_keybindings_reload_keeps_old_on_bad_json() {
    use crate::keybindings::{ReloadOutcome, matches_binding};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keybindings.json");
    std::fs::write(&path, r#"{ "app.interrupt": ["ctrl+x"] }"#).unwrap();
    assert!(matches!(
        session.reload_keybindings(dir.path()),
        ReloadOutcome::Applied { .. }
    ));
    assert!(matches_binding(
        &KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
        "app.interrupt"
    ));
    std::fs::write(&path, "{ broken").unwrap();
    assert!(matches!(
        session.reload_keybindings(dir.path()),
        ReloadOutcome::Failed { .. }
    ));
    assert!(matches_binding(
        &KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
        "app.interrupt"
    ));
}

#[test]
fn harness_long_paste_collapses_display_and_submit_expands() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let pasted = (0..15)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    session
        .step(HostEvent::Input(InputEvent::Paste(pasted.clone())))
        .unwrap();
    let display = root.borrow().editor_display_text();
    assert!(
        display.contains("[paste #1 +15 lines]"),
        "display should collapse: {display}"
    );
    assert_eq!(root.borrow().editor_text(), pasted);
    session.step(HostEvent::Input(enter_event())).unwrap();
    assert_eq!(session.take_submit().as_deref(), Some(pasted.as_str()));
}

#[tokio::test]
async fn harness_paste_image_inserts_abs_path() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_clipboard_image(b"\x89PNG\r\n\x1a\nfake".to_vec(), "image/png");
    let mut stream = None;

    session.step(HostEvent::Input(ctrl_v_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    let text = root.borrow().editor_text();
    assert!(
        text.contains("xylitol-paste-") && text.ends_with(".png"),
        "expected tempfile path in editor, got {text:?}"
    );
    assert!(
        !text.contains("base64") && text.len() < 500,
        "must not embed base64: {text:?}"
    );
    assert_eq!(driver.staged_paste_paths().len(), 1);
}

#[tokio::test]
async fn harness_paste_image_submit_stays_text() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_clipboard_image(b"\x89PNG\r\n\x1a\nfake".to_vec(), "image/png");
    let mut stream = None;

    session.step(HostEvent::Input(ctrl_v_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    let path_text = root.borrow().editor_text();
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(driver.runs.len(), 1);
    assert_eq!(driver.runs[0], path_text);
    assert!(
        driver.runs[0].contains("xylitol-paste-"),
        "run must be path text: {:?}",
        driver.runs[0]
    );
}

#[tokio::test]
async fn harness_paste_image_miss_error() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let mut driver = ScriptedDriver::new();
    let mut stream = None;

    session.step(HostEvent::Input(ctrl_v_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert!(
        session
            .ui_model()
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::Error { text } if text.contains("no image or text"))),
        "expected empty-clipboard error; got {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn harness_paste_text_fallback_inserts() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_clipboard_text("hello from clipboard");
    let mut stream = None;

    session.step(HostEvent::Input(ctrl_v_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(root.borrow().editor_text(), "hello from clipboard");
    assert!(
        !session
            .ui_model()
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::Error { .. })),
        "text fallback must not error; got {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn harness_paste_image_driver_err_falls_back_then_errors() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let mut driver = ScriptedDriver::new();
    driver.set_clipboard_image_error("wl-paste exploded");
    let mut stream = None;

    session.step(HostEvent::Input(ctrl_v_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert!(
        session
            .ui_model()
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::Error { text } if text.contains("no image or text"))),
        "image Err + no text → empty error; got {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn harness_paste_image_err_with_text_fallback() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::bridge::UiEntry;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_clipboard_image_error("wl-paste exploded");
    driver.set_clipboard_text("recovered text");
    let mut stream = None;

    session.step(HostEvent::Input(ctrl_v_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert_eq!(root.borrow().editor_text(), "recovered text");
    assert!(
        !session
            .ui_model()
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::Error { .. })),
        "text after image err must not error; got {:?}",
        session.ui_model().entries
    );
}

#[test]
fn harness_error_after_streaming_flushes_partial_before_error() {
    use super::bridge::UiEntry;

    let mut model = UiModel::new();
    model.begin_run("prompt");
    apply_xy_event(
        &mut model,
        &XyEvent::MessageStart {
            role: "assistant".into(),
            message: None,
        },
    );
    apply_xy_event(&mut model, &XyEvent::TextDelta("half".into()));
    apply_xy_event(
        &mut model,
        &XyEvent::Error(xylitol_plugin_sdk::lifecycle::XyEventError::new(
            "ProviderError",
            "stream error: connection reset",
        )),
    );

    let entries = &model.entries;
    let assistant_idx = entries
        .iter()
        .position(|e| matches!(e, UiEntry::TruncatedAssistant { text } if text == "half"));
    let error_idx = entries
        .iter()
        .position(|e| matches!(e, UiEntry::Error { .. }));
    assert!(
        assistant_idx.is_some(),
        "partial reply must be flushed as TruncatedAssistant: {entries:?}"
    );
    assert!(error_idx.is_some(), "error must be pushed: {entries:?}");
    assert!(
        assistant_idx < error_idx,
        "error must follow the truncated reply: {entries:?}"
    );
    assert!(
        matches!(
            &entries[error_idx.expect("error entry")],
            UiEntry::Error { text } if text.contains("回复已截断")
        ),
        "error must flag truncation: {entries:?}"
    );
}

#[test]
fn harness_idle_up_recalls_submit_history() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut().set_editor_text("run me");
    session.step(HostEvent::Input(enter_event())).unwrap();
    let _ = session.take_submit();
    assert!(root.borrow().editor_text().is_empty());
    session.step(HostEvent::Input(arrow_up_event())).unwrap();
    assert_eq!(root.borrow().editor_text(), "run me");
}

#[tokio::test]
async fn capabilities_clear_all_key_clears_overlay() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use xylitol_plugin_sdk::session::{CapabilityEntry, CapabilityKind};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.seed_capabilities(vec![
        CapabilityEntry::new("a".into(), CapabilityKind::Tool, "a".into(), false, true),
        CapabilityEntry::new("b".into(), CapabilityKind::Tool, "b".into(), false, true),
    ]);
    let mut stream = None;

    root.borrow_mut().set_editor_text("/capabilities");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("open pump");
    assert!(root.borrow().capabilities_open(), "capabilities slot opens");

    session.step(HostEvent::Input(char_key_event('c'))).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("clear pump");

    assert_eq!(driver.clear_capabilities_calls(), 1);
    assert!(root.borrow().capabilities_open(), "slot stays open");
    let text = root
        .borrow()
        .capabilities_panel_text_for_test()
        .expect("capabilities panel");
    assert!(text.contains("2/2 enabled"), "{text}");
    assert!(text.contains("pending next turn"), "{text}");
}

#[tokio::test]
async fn harness_new_session_seeds_prior_user_prompt() {
    use crate::driver::SessionListEntry;
    use xylitol_plugin_sdk::session::{
        EntryBase, MessageEntry, SessionEntry, fixture_message_json,
    };

    let cwd = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut driver = super::harness::ScriptedDriver::new();
    driver.set_session_list(vec![SessionListEntry {
        id: "prior".into(),
        name: None,
        first_message: Some("prior prompt".into()),
        message_count: 1,
        modified_unix: Some(100),
        parent_session_id: None,
        tree_prefix: String::new(),
        cwd: Some(cwd),
        path: None,
    }]);
    driver.set_session_messages(vec![SessionEntry::Message(MessageEntry {
        base: EntryBase {
            entry_type: "message".into(),
            id: "u1".into(),
            parent_id: None,
            timestamp: 0,
        },
        message: fixture_message_json("user", "prior prompt"),
    })]);

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.set_editor_history_seed_sessions(1);
    session
        .seed_editor_history_for_new_session(&mut driver)
        .await;
    let root = session.ui_root().expect("product ui").clone();
    assert!(root.borrow().editor_text().is_empty());
    session.step(HostEvent::Input(arrow_up_event())).unwrap();
    assert_eq!(root.borrow().editor_text(), "prior prompt");
}

#[test]
fn harness_resume_seeds_only_entry_users() {
    use xylitol_plugin_sdk::session::{
        EntryBase, MessageEntry, SessionEntry, fixture_message_json,
    };

    let entries = vec![
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "u1".into(),
                parent_id: None,
                timestamp: 0,
            },
            message: fixture_message_json("user", "only me"),
        }),
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "a1".into(),
                parent_id: None,
                timestamp: 0,
            },
            message: fixture_message_json("assistant", "nope"),
        }),
    ];
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.seed_editor_history_from_entries(&entries);
    let root = session.ui_root().expect("product ui").clone();
    session.step(HostEvent::Input(arrow_up_event())).unwrap();
    assert_eq!(root.borrow().editor_text(), "only me");
}

#[test]
fn harness_resume_snapshot_rebuild_renders_full_history_once_idle() {
    use super::bridge::UiEntry;
    use xylitol_plugin_sdk::session::{
        EntryBase, MessageEntry, SessionEntry, fixture_message_json,
    };

    let entries = vec![
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "r-u1".into(),
                parent_id: None,
                timestamp: 0,
            },
            message: fixture_message_json("user", "first question"),
        }),
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "r-a1".into(),
                parent_id: Some("r-u1".into()),
                timestamp: 0,
            },
            message: fixture_message_json("assistant", "full answer one"),
        }),
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "r-u2".into(),
                parent_id: Some("r-a1".into()),
                timestamp: 0,
            },
            message: fixture_message_json("user", "follow-up"),
        }),
    ];
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_resume_session("sid-resume", entries, false);
    let model = session.ui_model();
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::User { text } if text.contains("first question")
        )) && model.entries.iter().any(|e| matches!(
            e,
            UiEntry::Assistant { text, .. } if text.contains("full answer one")
        )) && model.entries.iter().any(|e| matches!(
            e,
            UiEntry::User { text } if text.contains("follow-up")
        )),
        "resume rebuild MUST project full history in one shot: {:?}",
        model.entries
    );
    assert!(
        !session.is_busy(),
        "snapshot projection MUST leave the session Idle (no fake spinner)"
    );
}

#[test]
fn harness_cli_restored_session_rebuilds_transcript() {
    use super::bridge::UiEntry;
    use xylitol_plugin_sdk::session::{
        EntryBase, MessageEntry, SessionEntry, fixture_message_json,
    };

    let entries = vec![
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "u1".into(),
                parent_id: None,
                timestamp: 0,
            },
            message: fixture_message_json("user", "hi"),
        }),
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "a1".into(),
                parent_id: Some("u1".into()),
                timestamp: 0,
            },
            message: fixture_message_json("assistant", "hello there"),
        }),
    ];
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_cli_restored_session("sid-restored", entries, false);
    let model = session.ui_model();
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::User { text } if text.contains("hi")
        )),
        "CLI restore must show user turn: {:?}",
        model.entries
    );
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::Assistant { text, .. } if text.contains("hello there")
        )),
        "CLI restore must show assistant turn: {:?}",
        model.entries
    );
    assert!(
        model.entries.iter().any(
            |e| matches!(e, UiEntry::ScrollNotice { text } if text.contains("restored → session sid-restored"))
        ),
        "restored note must trail as ScrollNotice: {:?}",
        model.entries
    );
    let root = session.ui_root().expect("product ui").clone();
    assert!(
        root.borrow()
            .client_notice_bodies_for_test()
            .iter()
            .all(|t| !t.contains("restored →")),
        "restored note must not be on the notice stack: {:?}",
        root.borrow().client_notice_bodies_for_test()
    );
    session.step(HostEvent::Input(arrow_up_event())).unwrap();
    assert_eq!(root.borrow().editor_text(), "hi");
}

// ==== Harness: mouse, pointer & folds ==== ~keep
#[tokio::test]
async fn dock_chip_click_toggles_popup_in_host() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    async fn click_chip(
        session: &mut HostSession<TestTerminal>,
        driver: &mut ScriptedDriver,
        chip: &str,
    ) -> bool {
        session.render_now().expect("chip render");
        let lines: Vec<String> = session.tui.last_painted_lines().to_vec();
        let coord = lines.iter().enumerate().find_map(|(idx, line)| {
            let plain = xylitol_tui::utils::strip_ansi_codes(line);
            plain
                .find(chip)
                .map(|pos| (xylitol_tui::visible_width(&plain[..pos]) as u16, idx as u16))
        });
        let Some((col, row)) = coord else {
            return false;
        };
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            session
                .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
                    kind,
                    column: col,
                    row,
                    modifiers: crossterm::event::KeyModifiers::NONE,
                })))
                .expect("mouse step");
        }
        let mut stream = None;
        pump_host_driver(session, driver, &mut stream)
            .await
            .expect("chip pump");
        true
    }
    let mut session = HostSession::new_product_ui(TestTerminal::new(120, 40));
    let mut driver = ScriptedDriver::new();
    assert!(
        !click_chip(&mut session, &mut driver, "[详情]").await,
        "[详情] chip must not be painted"
    );
}

#[test]
fn tools_per_block_override_and_reset_action_clears() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;
    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "t1".into(),
        name: "read".into(),
        args_preview: "a.rs".into(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: "body-one".into(),
        is_error: false,
        done: true,
    });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "t2".into(),
        name: "read".into(),
        args_preview: "b.rs".into(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: "body-two".into(),
        is_error: false,
        done: true,
    });
    root.apply_ui_model(&model);
    let _ = root.render(80);
    assert!(root.fold().tools_effective("t1"));
    assert!(root.fold().tools_effective("t2"));

    root.toggle_fold_target(FoldTarget::Tool("t1".into()));
    assert!(!root.fold().tools_effective("t1"));
    assert!(root.fold().tools_effective("t2"));
    assert_eq!(root.fold().overrides.tools.len(), 1);

    assert!(
        !root.fold().overrides.tools.is_empty(),
        "alt+e default chord is contracted (mat32)"
    );
    root.reset_tools_blocks();
    assert!(root.fold().overrides.tools.is_empty());
    assert!(!root.fold().tools_effective("t1"));
    assert!(!root.fold().tools_effective("t2"));
}

#[test]
fn thinking_per_id_override_and_default_action_clears() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;
    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    let t1 = "alpha thought".to_string();
    let t2 = "beta thought".to_string();
    let id1 = super::bridge::allocate_thinking_id(&[], &t1);
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: id1.clone(),
        text: t1,
        elapsed_secs: None,
    });
    let id2 = super::bridge::allocate_thinking_id(&model.entries, &t2);
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: id2.clone(),
        text: t2,
        elapsed_secs: None,
    });
    root.apply_ui_model(&model);
    let _ = root.render(80);
    assert!(!root.fold().thinking_effective(&id1));
    assert!(!root.fold().thinking_effective(&id2));

    root.toggle_fold_target(FoldTarget::Thinking(id1.clone()));
    assert!(root.fold().thinking_effective(&id1));
    assert!(!root.fold().thinking_effective(&id2));

    assert!(
        !root.fold().overrides.thinking.is_empty(),
        "ctrl+t default chord is contracted (mat32)"
    );
    root.toggle_thinking_default();
    assert!(root.fold().overrides.thinking.is_empty());
    assert!(root.fold().thinking_effective(&id1));
    assert!(root.fold().thinking_effective(&id2));
}

#[test]
fn single_tool_toggle_does_not_miss_unrelated_assistant() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    for i in 0..8 {
        model.entries.push(super::bridge::UiEntry::Assistant {
            text: format!("history-{i}\n\nparagraph"),
        });
    }
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "only".into(),
        name: "bash".into(),
        args_preview: "ls".into(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: "out".into(),
        is_error: false,
        done: true,
    });
    root.apply_ui_model(&model);
    let _ = root.render(80);
    root.clear_scrollback_entry_misses_for_test();

    root.toggle_fold_target(FoldTarget::Tool("only".into()));
    let _ = root.render(80);
    let misses = root.scrollback_entry_misses_for_test();
    assert!(
        misses <= 1,
        "single-block toggle must not re-Markdown assistants; misses={misses}"
    );
}

#[test]
fn harness_mouse_triangle_toggles_tool_fold() {
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: "click-me".into(),
            name: "read".into(),
            args_preview: "x.rs".into(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "tool-body-visible".into(),
            is_error: false,
            done: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let hit = {
        let r = root.borrow();
        r.fold_hits()
            .regions
            .iter()
            .find(|reg| matches!(&reg.target, FoldTarget::Tool(id) if id == "click-me"))
            .cloned()
    };
    let Some(region) = hit else {
        panic!(
            "expected tool triangle hit region; regions={:?}",
            root.borrow().fold_hits().regions
        );
    };
    assert!(root.borrow().fold().tools_effective("click-me"));

    let (screen_row, screen_col) = painted_fold_header_row(
        &session,
        &root,
        &FoldTarget::Tool("click-me".into()),
        "Read x.rs",
    );
    step_left_click(&mut session, screen_col, screen_row);
    assert!(
        !root.borrow().fold().tools_effective("click-me"),
        "triangle click must toggle tools override"
    );
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    let after = root.borrow_mut().render(80).join("\n");
    assert!(
        !after.contains("tool-body-visible"),
        "AO paint must collapse tool body after triangle toggle: {after}"
    );

    let (screen_row, _) = painted_fold_header_row(
        &session,
        &root,
        &FoldTarget::Tool("click-me".into()),
        "Read x.rs",
    );
    let header_mid = region.col_end.saturating_sub(1).min(12) as u16;
    step_left_click(&mut session, header_mid, screen_row);
    assert!(
        root.borrow().fold().tools_effective("click-me"),
        "header full-width click must toggle"
    );
}

#[test]
fn harness_mouse_empty_body_collapses_tool() {
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: "body-click".into(),
            name: "read".into(),
            args_preview: "z.rs".into(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "line-a\nline-b\nline-c\nline-d".into(),
            is_error: false,
            done: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    assert!(root.borrow().fold().tools_effective("body-click"));

    let region = root
        .borrow()
        .fold_hits()
        .regions
        .iter()
        .find(|reg| matches!(&reg.target, FoldTarget::Tool(id) if id == "body-click"))
        .cloned()
        .expect("tool hit");
    assert!(
        region.height > 1,
        "expanded tool must register a tall click body"
    );
    let (header_row, _) = painted_fold_header_row(
        &session,
        &root,
        &FoldTarget::Tool("body-click".into()),
        "Read z.rs",
    );
    step_left_click(&mut session, 8, header_row.saturating_add(1));
    assert!(
        !root.borrow().fold().tools_effective("body-click"),
        "empty-selection body click must collapse"
    );
}

#[test]
fn harness_mouse_moved_armed_probe_sets_hover_without_full_stale() {
    use super::widgets::FoldTarget;
    use crossterm::event::MouseEventKind;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: "hover-me".into(),
            name: "read".into(),
            args_preview: "h.rs".into(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "hover-body".into(),
            is_error: false,
            done: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    session.render_now().unwrap();
    assert!(!session.tui.is_render_requested());
    assert!(session.tui.pointer_probe_armed());

    let (screen_row, screen_col) = painted_fold_header_row(
        &session,
        &root,
        &FoldTarget::Tool("hover-me".into()),
        "Read h.rs",
    );
    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Moved,
            screen_col,
            screen_row,
        ))))
        .unwrap();
    assert!(
        session.tui.pointer_hover_id().is_some(),
        "armed probe must record hover id"
    );
    assert!(
        session.tui.last_render_perf().ao_reprojected,
        "hover change must cheap-reproject, not stale the component tree"
    );
    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Moved,
            screen_col,
            screen_row,
        ))))
        .unwrap();
    assert!(
        !session.tui.is_render_requested(),
        "same hover id must not request another frame"
    );
}

#[test]
fn harness_hovering_todo_summary_sets_a_hover_id() {
    use crossterm::event::MouseEventKind;
    use xylitol_plugin_sdk::session::{TodoItem, TodoList, TodoStatus};

    let mut session = HostSession::new_product_ui(TestTerminal::new(100, 30));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.todo = TodoList::new(vec![
            TodoItem {
                id: "t1".into(),
                content: "doing thing".into(),
                status: TodoStatus::InProgress,
            },
            TodoItem {
                id: "t2".into(),
                content: "later thing".into(),
                status: TodoStatus::Pending,
            },
        ]);
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    session.render_now().unwrap();
    assert!(session.tui.pointer_probe_armed(), "AO probe must be armed");

    let summary_row = {
        let root = root.borrow();
        root.overlay_hover_hits(100, 20)
            .into_iter()
            .map(|hit| hit.into_region())
            .find(|region| region.id == super::layout::UiRoot::TODO_SUMMARY_HOVER_HIT_ID)
            .expect("todo summary hover region")
            .content_row
    };

    let summary_line = |s: &HostSession<TestTerminal>| {
        s.tui
            .last_painted_lines()
            .iter()
            .find(|line| xylitol_tui::utils::strip_ansi_codes(line).contains("待办 0/"))
            .cloned()
            .unwrap_or_default()
    };

    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Moved,
            2,
            1,
        ))))
        .unwrap();
    session.render_now().unwrap();
    let resting = summary_line(&session);
    assert!(!resting.is_empty(), "summary row must be painted");

    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Moved,
            2,
            summary_row as u16,
        ))))
        .unwrap();
    assert_eq!(
        session.tui.pointer_hover_id(),
        Some(super::layout::UiRoot::TODO_SUMMARY_HOVER_HIT_ID),
        "hovering the todo summary must record its hover id"
    );
    session.render_now().unwrap();
    let hovered = summary_line(&session);
    assert_ne!(
        hovered, resting,
        "the hovered summary row must be repainted, not merely tracked"
    );

    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Moved,
            2,
            1,
        ))))
        .unwrap();
    assert!(
        session.tui.pointer_hover_id().is_none(),
        "moving off the bar must clear the hover id"
    );
    session.render_now().unwrap();
    assert_eq!(
        summary_line(&session),
        resting,
        "leaving the bar must restore the resting paint byte for byte"
    );
}

#[test]
fn hovering_a_fold_block_mid_scroll_keeps_the_viewport_anchored() {
    use super::widgets::FoldTarget;
    use crossterm::event::MouseEventKind;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    for i in 0..40 {
        session.push_scroll_notice(format!("head-{i:03}"));
    }
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: "hover-fold-mid".into(),
            name: "read".into(),
            args_preview: "a.rs".into(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "line-a
line-b
line-c
line-d"
                .into(),
            is_error: false,
            done: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    for i in 0..40 {
        session.push_scroll_notice(format!("tail-{i:03}"));
    }
    session.render_now().unwrap();

    let notch = session.tui.application_owned_wheel_notch();
    assert!(
        session.tui.application_owned_scroll_by(-(notch * 5)),
        "fixture must be scrollable"
    );
    session.render_now().unwrap();

    let fold_target = FoldTarget::Tool("hover-fold-mid".into());
    let region = root
        .borrow()
        .fold_hits()
        .regions
        .iter()
        .find(|region| region.target == fold_target)
        .cloned()
        .expect("tool fold region must be registered");
    let _ = session
        .tui
        .application_owned_set_scroll_top(region.content_row.saturating_sub(3));
    session.render_now().unwrap();
    let (screen_row, region_col) =
        painted_fold_header_row(&session, &root, &fold_target, "Read a.rs");

    let snapshot = |s: &HostSession<TestTerminal>| -> Vec<String> {
        s.tui
            .last_painted_lines()
            .iter()
            .map(|l| xylitol_tui::utils::strip_ansi_codes(l))
            .collect()
    };
    let scroll_before = session.tui.application_owned_scroll_top();
    let before = snapshot(&session);

    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Moved,
            region_col + 1,
            screen_row,
        ))))
        .unwrap();
    session.render_now().unwrap();

    let after = snapshot(&session);
    assert_eq!(
        session.tui.application_owned_scroll_top(),
        scroll_before,
        "hovering a fold block must not change scroll_top"
    );
    assert_eq!(
        after,
        before,
        "hovering a fold block must not move any row; first difference at {:?}",
        before
            .iter()
            .zip(after.iter())
            .position(|(a, b)| a != b)
            .map(|i| (i, before.get(i), after.get(i)))
    );
}

#[test]
fn harness_fold_click_clears_stale_hover() {
    use super::widgets::FoldTarget;
    use crossterm::event::MouseEventKind;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: "hover-fold".into(),
            name: "read".into(),
            args_preview: "f.rs".into(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "line-a\nline-b\nline-c\nline-d".into(),
            is_error: false,
            done: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    session.render_now().unwrap();

    let region = root
        .borrow()
        .fold_hits()
        .regions
        .iter()
        .find(|reg| matches!(&reg.target, FoldTarget::Tool(id) if id == "hover-fold"))
        .cloned()
        .expect("tool hit");
    assert!(
        region.height > 1,
        "expanded tool must register a tall click body"
    );
    let (header_row, _) = painted_fold_header_row(
        &session,
        &root,
        &FoldTarget::Tool("hover-fold".into()),
        "Read f.rs",
    );
    let body_row = header_row.saturating_add(1);
    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Moved,
            8,
            body_row,
        ))))
        .unwrap();
    assert!(
        session.tui.pointer_hover_id().is_some(),
        "armed probe must highlight the fold region under the pointer"
    );

    step_left_click(&mut session, 8, body_row);
    assert!(
        !root.borrow().fold().tools_effective("hover-fold"),
        "body click must collapse"
    );
    assert!(
        session.tui.pointer_hover_id().is_none(),
        "fold layout change must clear hover so tint does not stick to a shifted row"
    );
}

#[test]
fn harness_mouse_drag_across_triangle_does_not_toggle_fold() {
    use super::widgets::FoldTarget;
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: "drag-me".into(),
            name: "read".into(),
            args_preview: "y.rs".into(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "drag-body".into(),
            is_error: false,
            done: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let region = root
        .borrow()
        .fold_hits()
        .regions
        .iter()
        .find(|reg| matches!(&reg.target, FoldTarget::Tool(id) if id == "drag-me"))
        .cloned()
        .expect("tool triangle hit region");
    let (screen_row, tri_col) = painted_fold_header_row(
        &session,
        &root,
        &FoldTarget::Tool("drag-me".into()),
        "Read y.rs",
    );
    let body_col = (region.col_end + 4) as u16;
    assert!(root.borrow().fold().tools_effective("drag-me"));

    session
        .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: body_col,
            row: screen_row,
            modifiers: KeyModifiers::NONE,
        })))
        .unwrap();
    assert!(
        root.borrow().fold().tools_effective("drag-me"),
        "body Down must not toggle"
    );

    session
        .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: tri_col,
            row: screen_row,
            modifiers: KeyModifiers::NONE,
        })))
        .unwrap();
    assert!(
        root.borrow().fold().tools_effective("drag-me"),
        "Drag over triangle must not toggle fold"
    );

    session
        .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: tri_col,
            row: screen_row,
            modifiers: KeyModifiers::NONE,
        })))
        .unwrap();
    assert!(
        root.borrow().fold().tools_effective("drag-me"),
        "release after drag across triangle must not toggle fold"
    );
}

#[test]
fn harness_mouse_triangle_toggles_thinking_fold() {
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let thinking_text = "think-body-visible".to_string();
    let thinking_id = {
        let mut model = session.ui_model().clone();
        let id = super::bridge::allocate_thinking_id(&model.entries, &thinking_text);
        model.entries.push(super::bridge::UiEntry::Thinking {
            id: id.clone(),
            text: thinking_text.clone(),
            elapsed_secs: None,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
        id
    };
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    assert!(!root.borrow().fold().thinking_effective(&thinking_id));
    click_fold_header(
        &mut session,
        &root,
        &FoldTarget::Thinking(thinking_id.clone()),
        "Thought",
    );
    assert!(
        root.borrow().fold().thinking_effective(&thinking_id),
        "thinking triangle click must toggle per-id override"
    );
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    let after = root.borrow_mut().render(80).join("\n");
    assert!(
        after.contains(&thinking_text),
        "AO paint must show thinking body after triangle expand: {after}"
    );
}

#[test]
fn harness_mouse_click_hidden_thinking_while_streaming() {
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    let thinking_text = "hidden-think-body".to_string();
    let thinking_id = {
        let mut model = session.ui_model().clone();
        model.phase = UiPhase::Busy;
        model.entries.push(super::bridge::UiEntry::User {
            text: "hello".into(),
        });
        let id = super::bridge::allocate_thinking_id(&model.entries, &thinking_text);
        model.entries.push(super::bridge::UiEntry::Thinking {
            id: id.clone(),
            text: thinking_text.clone(),
            elapsed_secs: None,
        });
        model.streaming_assistant = "partial answer".into();
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
        id
    };
    root.borrow_mut()
        .toggle_fold_target(FoldTarget::Thinking(thinking_id.clone()));
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let plain_lines = |session: &HostSession<TestTerminal>| -> Vec<String> {
        session
            .tui
            .last_painted_lines()
            .iter()
            .map(|line| strip_ansi(line))
            .collect()
    };
    let cluster_row = plain_lines(&session)
        .iter()
        .position(|line| line.contains("Thought"))
        .expect("thought cluster header must be painted") as u16;
    step_left_click(&mut session, 0, cluster_row);
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let expanded = plain_lines(&session);
    assert!(
        expanded
            .iter()
            .any(|line| line.trim_start().starts_with("▾ Thought")),
        "click must expand the thought cluster: {expanded:?}"
    );
    assert!(
        expanded
            .iter()
            .any(|line| line.trim() == "hidden-think-body"),
        "expanded cluster must reveal the thinking body: {expanded:?}"
    );

    let cluster_row = expanded
        .iter()
        .position(|line| line.trim_start().starts_with("▾ Thought"))
        .expect("expanded cluster header must be painted") as u16;
    step_left_click(&mut session, 0, cluster_row);
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let collapsed = plain_lines(&session);
    assert!(
        collapsed
            .iter()
            .any(|line| line.trim_start().starts_with("▸ Thought")),
        "second click must collapse the thought cluster: {collapsed:?}"
    );
    assert!(
        !collapsed
            .iter()
            .any(|line| line.trim() == "hidden-think-body"),
        "collapsed cluster must hide the thinking body: {collapsed:?}"
    );
}

#[test]
fn harness_mouse_triangle_toggles_diff_fold() {
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Diff {
            summary: "edit unique-diff.rs".into(),
            display_diff: "+ unique-diff-body-line\n- old\n".into(),
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let key = {
        let r = root.borrow();
        let region = r
            .fold_hits()
            .regions
            .iter()
            .find(|reg| matches!(&reg.target, FoldTarget::Diff(_)))
            .cloned()
            .unwrap_or_else(|| {
                panic!(
                    "expected Diff triangle hit; regions={:?}",
                    r.fold_hits().regions
                )
            });
        let FoldTarget::Diff(key) = region.target.clone() else {
            unreachable!("matched Diff above");
        };
        key
    };
    assert!(root.borrow().fold().tools_effective(&key));

    click_fold_header(
        &mut session,
        &root,
        &FoldTarget::Diff(key.clone()),
        "edit unique-diff.rs",
    );
    assert!(
        !root.borrow().fold().tools_effective(&key),
        "Diff triangle click must toggle tools override"
    );
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    let after = root.borrow_mut().render(80).join("\n");
    assert!(
        !after.contains("unique-diff-body-line"),
        "AO paint must hide Diff body after triangle collapse: {after}"
    );
}

#[test]
fn harness_mouse_triangle_toggles_ask_fold() {
    use super::bridge::AskPhase;
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Ask {
            id: "ask-click".into(),
            summary: "Ask · choose".into(),
            detail_lines: vec!["ask-detail-visible".into()],
            phase: AskPhase::Answered,
            expanded: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    assert!(root.borrow().fold().tools_effective("ask-click"));
    click_fold_header(
        &mut session,
        &root,
        &FoldTarget::Ask("ask-click".into()),
        "Ask · choose",
    );
    assert!(
        !root.borrow().fold().tools_effective("ask-click"),
        "Ask triangle click must toggle tools override"
    );
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    let after = root.borrow_mut().render(80).join("\n");
    assert!(
        !after.contains("ask-detail-visible"),
        "AO paint must hide Ask detail after triangle collapse: {after}"
    );
}

#[test]
fn harness_mouse_triangle_toggles_compaction_fold() {
    use super::bridge::CompactionBlockStatus;
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: "keep-override".into(),
            name: "read".into(),
            args_preview: "z.rs".into(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "tool-keep".into(),
            is_error: false,
            done: true,
        });
        model.entries.push(super::bridge::UiEntry::Compaction {
            id: "compaction-test".into(),
            status: CompactionBlockStatus::Complete,
            summary: "compaction-summary-body".into(),
            tokens_before: 12_345,
            detail: None,

            tokens_after: None,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    root.borrow_mut()
        .toggle_fold_target(FoldTarget::Tool("keep-override".into()));
    assert!(!root.borrow().fold().tools_effective("keep-override"));
    let overrides_before = root.borrow().fold().overrides.tools.len();
    assert!(!root.borrow().fold().defaults.compaction_expanded);
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    click_fold_header(&mut session, &root, &FoldTarget::Compaction, "[compaction]");
    assert!(
        root.borrow().fold().defaults.compaction_expanded,
        "Compaction triangle must flip compaction_expanded"
    );
    assert_eq!(
        root.borrow().fold().overrides.tools.len(),
        overrides_before,
        "Compaction click MUST NOT clear tools overrides"
    );
    assert!(
        !root.borrow().fold().tools_effective("keep-override"),
        "tools override must survive Compaction toggle"
    );
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    let after = root.borrow_mut().render(80).join("\n");
    assert!(
        after.contains("compaction-summary-body"),
        "AO paint must show Compaction summary after expand: {after}"
    );

    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    click_fold_header(&mut session, &root, &FoldTarget::Compaction, "[compaction]");
    assert!(
        !root.borrow().fold().defaults.compaction_expanded,
        "Compaction triangle must collapse after a second click"
    );
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    let collapsed_again = root.borrow_mut().render(80).join("\n");
    assert!(
        !collapsed_again.contains("compaction-summary-body"),
        "AO paint must hide Compaction summary after triangle collapse: {collapsed_again}"
    );

    click_fold_header(&mut session, &root, &FoldTarget::Compaction, "[compaction]");
    assert!(root.borrow().fold().defaults.compaction_expanded);
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let (header_row, _) =
        painted_fold_header_row(&session, &root, &FoldTarget::Compaction, "[compaction]");
    let before = root.borrow().fold().defaults.compaction_expanded;
    step_left_click(&mut session, 8, header_row.saturating_add(1));
    assert_eq!(
        root.borrow().fold().defaults.compaction_expanded,
        before,
        "Compaction body click must not toggle"
    );
}

#[test]
fn harness_mouse_hint_toggles_output_viewport() {
    use super::widgets::FoldTarget;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        let mut output = String::new();
        for i in 0..8 {
            output.push_str(&format!("viewport-line-{i}\n"));
        }
        model.entries.push(super::bridge::UiEntry::Bash {
            id: "bash-a".into(),
            command: "big-a".into(),
            status: super::bridge::BashBlockStatus::Success,
            output: output.clone(),
            exclude_from_context: false,
        });
        model.entries.push(super::bridge::UiEntry::Bash {
            id: "bash-b".into(),
            command: "big-b".into(),
            status: super::bridge::BashBlockStatus::Success,
            output,
            exclude_from_context: false,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    assert!(
        !root
            .borrow()
            .fold_hits()
            .regions
            .iter()
            .any(|r| matches!(r.target, FoldTarget::Tool(_))),
        "Bash MUST NOT register L1 Tool triangle"
    );
    let band = FoldTarget::OutputViewport("bash-a".into());
    assert!(!root.borrow().fold().defaults.tools_output_expanded);
    assert!(!root.borrow().fold().output_effective("bash-a"));

    let hint_screen_row = fold_hit_screen_row(&session, &root, &band);
    let hint_col = fold_hit_col(&root, &band);
    step_left_click(&mut session, hint_col, hint_screen_row);
    assert!(
        root.borrow().fold().output_effective("bash-a"),
        "hint click must expand the clicked block"
    );
    assert!(
        !root.borrow().fold().output_effective("bash-b"),
        "sibling block must stay collapsed"
    );
    assert!(
        !root.borrow().fold().defaults.tools_output_expanded,
        "hint click must not flip the global default"
    );
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    let expanded = root.borrow_mut().render(80).join("\n");
    assert!(
        expanded.contains("viewport-line-0"),
        "expanded viewport must show early lines: {expanded}"
    );

    let fold_row_screen = fold_hit_screen_row(&session, &root, &band);
    let fold_col = fold_hit_col(&root, &band);
    step_left_click(&mut session, fold_col, fold_row_screen);
    assert!(
        !root.borrow().fold().output_effective("bash-a"),
        "fold band must collapse the block"
    );
    assert!(!root.borrow().fold().output_effective("bash-b"));

    root.borrow_mut().toggle_tools_output_default();
    assert!(
        root.borrow().fold().defaults.tools_output_expanded,
        "viewport default action flips the global default"
    );
    root.borrow_mut()
        .handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('o'),
            KeyModifiers::CONTROL,
        )));
    assert!(
        root.borrow().fold().defaults.tools_output_expanded,
        "ctrl+o default chord is contracted (mat32)"
    );
    root.borrow_mut().toggle_tools_output_default();
    assert!(!root.borrow().fold().defaults.tools_output_expanded);
}

#[test]
fn harness_mouse_segment_marker_toggles_one_step() {
    use super::activity_fold::SegmentLevel;
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(100, 32));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model
            .entries
            .extend(activity_turn("u0", "tool-l2", "old.rs", "a0"));
        model
            .entries
            .extend(activity_turn("u1", "tool-l1", "new.rs", "a1"));
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    {
        let mut r = root.borrow_mut();
        r.activity_mut().force_level("seg-0", SegmentLevel::L3);
        let _ = r.activity_mut().toggle_cluster("seg-3:c0");
        r.touch_activity();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    assert_eq!(root.borrow().activity().level_of("seg-0"), SegmentLevel::L3);
    assert!(
        !root
            .borrow()
            .fold_hits()
            .regions
            .iter()
            .any(|r| matches!(&r.target, FoldTarget::Tool(id) if id == "tool-l2")),
        "L3 envelope MUST NOT register L1 hits for collapsed middles"
    );
    let seg_target = FoldTarget::Segment("seg-0".into());
    let seg_row = fold_hit_screen_row(&session, &root, &seg_target);
    let seg_col = fold_hit_col(&root, &seg_target);
    step_left_click(&mut session, seg_col, seg_row);
    assert_eq!(
        root.borrow().activity().level_of("seg-0"),
        SegmentLevel::L2,
        "Segment marker click MUST expand one step (L3→L2)"
    );

    {
        let mut r = root.borrow_mut();
        r.activity_mut().force_level("seg-0", SegmentLevel::L3);
        r.touch_activity();
    }
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    let seg_region = root
        .borrow()
        .fold_hits()
        .regions
        .iter()
        .find(|reg| reg.target == seg_target)
        .cloned()
        .expect("Segment hit after re-collapse");
    let seg_row = fold_hit_screen_row(&session, &root, &seg_target);
    let header_mid = seg_region.col_end.saturating_sub(1).min(12) as u16;
    step_left_click(&mut session, header_mid, seg_row);
    assert_eq!(
        root.borrow().activity().level_of("seg-0"),
        SegmentLevel::L2,
        "envelope header full-width click MUST toggle segment"
    );

    {
        let mut r = root.borrow_mut();
        r.activity_mut().force_level("seg-0", SegmentLevel::L3);
        r.touch_activity();
    }
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let tool_target = FoldTarget::Tool("tool-l1".into());
    let tool_row = fold_hit_screen_row(&session, &root, &tool_target);
    let tool_col = fold_hit_col(&root, &tool_target);
    let before = root.borrow().fold().tools_effective("tool-l1");
    step_left_click(&mut session, tool_col, tool_row);
    assert_ne!(
        root.borrow().fold().tools_effective("tool-l1"),
        before,
        "coexisting L1 Tool triangle must still toggle"
    );
    assert_eq!(
        root.borrow().activity().level_of("seg-0"),
        SegmentLevel::L3,
        "L1 tool click MUST NOT change L3 envelope level"
    );
}

#[test]
fn harness_l2_ignores_l1_override_after_segment_present() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .extend(activity_turn("u0", "hidden-tool", "x.rs", "a0"));
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    root.toggle_fold_target(FoldTarget::Thinking("noise".into()));
    let before = strip_ansi(&root.render(100).join("\n"));
    assert!(
        before.contains("Explored") || before.contains("file"),
        "L2 summary expected: {before}"
    );
    root.toggle_fold_target(FoldTarget::Tool("hidden-tool".into()));
    let after = strip_ansi(&root.render(100).join("\n"));
    assert_eq!(
        before, after,
        "L1 override MUST NOT change L2 segment appearance"
    );
    assert_eq!(root.activity().level_of("seg-0"), SegmentLevel::L2);
}

#[test]
fn segment_toggle_one_step_and_local_paint_misses() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    for i in 0..6 {
        model.entries.push(super::bridge::UiEntry::Assistant {
            text: format!("history-{i}\n\nparagraph"),
        });
    }
    model
        .entries
        .extend(activity_turn("u", "only", "x.rs", "tail"));
    root.apply_ui_model(&model);
    let _ = root.render(80);
    root.activity_mut().force_level("seg-6", SegmentLevel::L3);
    root.touch_activity();
    let _ = root.render(80);
    root.clear_scrollback_entry_misses_for_test();

    root.toggle_fold_target(FoldTarget::Segment("seg-6".into()));
    assert_eq!(root.activity().level_of("seg-6"), SegmentLevel::L2);
    let _ = root.render(80);
    let misses = root.scrollback_entry_misses_for_test();
    assert!(
        misses <= 3,
        "Segment one-step toggle must stay local; misses={misses}"
    );

    let mut model2 = UiModel::new();
    model2
        .entries
        .extend(activity_turn("u0", "t0", "a.rs", "a0"));
    model2
        .entries
        .extend(activity_turn("u1", "t1", "b.rs", "a1"));
    let mut root2 = UiRoot::new();
    root2.apply_ui_model(&model2);
    root2.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root2.activity_mut().force_level("seg-3", SegmentLevel::L2);
    root2.touch_activity();
    root2.toggle_fold_target(FoldTarget::Segment("seg-0".into()));
    assert_eq!(root2.activity().level_of("seg-0"), SegmentLevel::L3);
    assert_eq!(
        root2.activity().level_of("seg-3"),
        SegmentLevel::L2,
        "must not use expandNearest"
    );
}

#[test]
fn compaction_and_viewport_toggle_miss_bound() {
    use super::bridge::CompactionBlockStatus;
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    for i in 0..8 {
        model.entries.push(super::bridge::UiEntry::Assistant {
            text: format!("history-{i}\n\nparagraph"),
        });
    }
    model.entries.push(super::bridge::UiEntry::Compaction {
        id: "compaction-test".into(),
        status: CompactionBlockStatus::Complete,
        summary: "sum".into(),
        tokens_before: 100,
        detail: None,

        tokens_after: None,
    });
    let mut output = String::new();
    for i in 0..20 {
        output.push_str(&format!("line-{i}\n"));
    }
    model.entries.push(super::bridge::UiEntry::Bash {
        id: "bash-x".into(),
        command: "x".into(),
        status: super::bridge::BashBlockStatus::Success,
        output,
        exclude_from_context: false,
    });
    root.apply_ui_model(&model);
    let _ = root.render(80);
    root.clear_scrollback_entry_misses_for_test();

    root.toggle_fold_target(FoldTarget::Compaction);
    let _ = root.render(80);
    let misses_compaction = root.scrollback_entry_misses_for_test();
    assert!(
        misses_compaction <= 2,
        "Compaction toggle must not re-Markdown assistants; misses={misses_compaction}"
    );

    root.clear_scrollback_entry_misses_for_test();
    root.toggle_fold_target(FoldTarget::OutputViewport("bash-x".into()));
    let _ = root.render(80);
    let misses_viewport = root.scrollback_entry_misses_for_test();
    assert!(
        misses_viewport <= 2,
        "OutputViewport toggle must not re-Markdown assistants; misses={misses_viewport}"
    );
}

#[test]
fn harness_ready_narrow_with_long_cwd_does_not_hang() {
    let long_cwd = super::host::display_path(env!("CARGO_MANIFEST_DIR"));
    let mut session = HostSession::new_product_ui_with_meta(
        TestTerminal::new(80, 24),
        long_cwd,
        "fake-model-with-a-very-long-name".into(),
    );
    session.render_now().expect("warm");
    for cols in [50u16, 45, 44, 42, 40] {
        session
            .step(HostEvent::Resize { cols, rows: 24 })
            .unwrap_or_else(|e| panic!("step {cols}: {e}"));
        session
            .render_now()
            .unwrap_or_else(|e| panic!("render_now {cols}: {e}"));
        assert_eq!(session.mode(), LayoutMode::Ready, "cols={cols}");
    }
    session
        .step(HostEvent::Resize { cols: 8, rows: 3 })
        .expect("too small");
    session.render_now().expect("hint");
    assert_eq!(session.mode(), LayoutMode::TooSmall);
    session
        .step(HostEvent::Resize { cols: 80, rows: 24 })
        .expect("restore");
    session.render_now().expect("ready again");
    assert_eq!(session.mode(), LayoutMode::Ready);
}

#[test]
fn gutter_host_click_jumps_and_selection_stays_clean() {
    use crossterm::event::MouseButton;

    let mut session = HostSession::new_product_ui(TestTerminal::new(40, 12));
    for i in 0..40 {
        session.push_scroll_notice(format!("hist{i:02}xx"));
    }
    session.render_now().expect("seed long AO");
    let notch = session.tui.application_owned_wheel_notch();
    session
        .apply_ao_wheel_delta(-(notch * 2))
        .expect("scroll up");
    let top0 = session.tui.application_owned_scroll_top();
    assert!(top0 > 0, "must be away from head, got {top0}");

    step_left_click(&mut session, 39, 0);
    assert_eq!(
        session.tui.application_owned_scroll_top(),
        0,
        "gutter top click jumps to head"
    );
    assert!(!session.tui.application_owned_has_selection());

    session
        .apply_ao_wheel_delta(-(notch * 2))
        .expect("up again");
    let rows = 12;
    let dock = session.tui.dock_rows();
    let bottom_row = (rows - dock as u16).saturating_sub(1);
    step_left_click(&mut session, 39, bottom_row);
    let content = session
        .tui
        .application_owned_content_lines()
        .map(<[String]>::len)
        .unwrap_or(0);
    assert_eq!(
        session.tui.application_owned_scroll_top(),
        content.saturating_sub(rows as usize - dock),
        "gutter bottom call lands at bottom"
    );

    let drag = |session: &mut HostSession<TestTerminal>, kind, col, row| {
        session
            .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
                kind, col, row,
            ))))
            .unwrap();
    };
    use crossterm::event::MouseEventKind as K;
    drag(&mut session, K::Down(MouseButton::Left), 39, 1);
    drag(&mut session, K::Drag(MouseButton::Left), 39, 3);
    drag(&mut session, K::Up(MouseButton::Left), 39, 3);
    assert!(
        !session.tui.application_owned_has_selection(),
        "drag ending on gutter must not select"
    );
}

#[test]
fn harness_hover_survives_streaming_full_render() {
    use super::widgets::FoldTarget;
    use crossterm::event::MouseEventKind;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: "hover-stream".into(),
            name: "read".into(),
            args_preview: "s.rs".into(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "body".into(),
            is_error: false,
            done: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();
    session.render_now().unwrap();

    let (screen_row, screen_col) = painted_fold_header_row(
        &session,
        &root,
        &FoldTarget::Tool("hover-stream".into()),
        "Read s.rs",
    );
    session
        .step(HostEvent::Input(InputEvent::Mouse(mouse_at(
            MouseEventKind::Moved,
            screen_col,
            screen_row,
        ))))
        .unwrap();
    assert!(
        session.tui.pointer_hover_id().is_some(),
        "hover must arm before streaming"
    );

    session.on_turn_started("stream");
    session
        .step(HostEvent::Xy(Box::new(XyEvent::ThinkingDelta(
            "stream".into(),
        ))))
        .unwrap();
    assert!(
        session.tui.ao_components_stale(),
        "stream must mark components stale"
    );
    session.render_now().unwrap();
    assert!(
        session.tui.pointer_hover_id().is_some(),
        "stream-driven full render must not drop hover"
    );
}

// ==== Layout, scrollback & history window ==== ~keep
#[test]
fn build_root_ready_is_component() {
    let mut kids = build_root(LayoutMode::Ready);
    assert_eq!(kids.len(), 1);
    let lines = kids[0].render(80);
    assert!(!lines.is_empty());
}

#[test]
fn apply_xy_event_sequence_snapshot() {
    let mut model = UiModel::new();
    model.begin_run("prompt");
    apply_xy_event(
        &mut model,
        &XyEvent::AgentStart {
            session_id: "s".into(),
            model: "m".into(),
        },
    );
    apply_xy_event(&mut model, &XyEvent::StepStart { step_index: 0 });
    apply_xy_event(&mut model, &XyEvent::TextDelta("A".into()));
    apply_xy_event(&mut model, &XyEvent::StepEnd { step_index: 0 });
    apply_xy_event(&mut model, &XyEvent::StepStart { step_index: 1 });
    apply_xy_event(
        &mut model,
        &XyEvent::MessageEnd {
            role: "assistant".into(),
            message: None,
        },
    );
    apply_xy_event(&mut model, &XyEvent::QueueUpdate { items: vec![] });
    apply_xy_event(
        &mut model,
        &XyEvent::AgentEnd {
            reason: None,
            messages: vec![],
        },
    );

    let lines = model.scrollback_lines();
    assert!(lines.iter().any(|l| l.contains("user: prompt")));
    assert!(lines.iter().any(|l| l.contains("assistant: A")));
    assert_eq!(model.phase, UiPhase::Idle);
    assert!(model.status.is_none());
}

#[test]
fn idle_scrollback_is_silent_no_placeholder_wall() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta("~/x", "m");
    root.apply_ui_model(&UiModel::new());
    let joined = root.render(80).join("\n");
    assert!(
        !joined.contains("empty — submit"),
        "idle must not shout placeholder: {joined}"
    );
    assert!(joined.contains('─'), "editor operation-zone border missing");
    assert!(joined.contains("~/x"), "footer missing");
}

#[test]
fn idle_editor_operation_zone_is_compact() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta("~/x", "m");
    root.apply_ui_model(&UiModel::new());
    let lines = root.render(80);
    assert!(
        lines.iter().any(|l| l.contains("XYlitol")),
        "idle must show startup resources card: {lines:?}"
    );
    let border_rows = lines.iter().filter(|l| l.contains('─')).count();
    assert!(
        border_rows >= 2,
        "operation-zone borders missing: {lines:?}"
    );

    root.set_editor_text("line1\nline2\nline3\nline4\nline5\nline6");
    let grown = root.render(80);
    assert!(
        grown.len() > lines.len(),
        "multi-line draft must grow editor slot: idle={} grown={}",
        lines.len(),
        grown.len()
    );
}

#[test]
fn layout_idle_status_is_one_blank_above_editor() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta("~/xylitol", "model-name");
    root.apply_ui_model(&UiModel::new());
    let lines = root.render(80);
    assert!(
        !lines.iter().any(|l| l.contains("Working")),
        "idle must not show busy status: {lines:?}"
    );
    let editor_border = lines
        .iter()
        .rposition(|l| xylitol_tui::utils::strip_ansi_codes(l).contains('╭'))
        .expect("editor top border");
    assert!(
        editor_border > 0 && lines[editor_border - 1].is_empty(),
        "idle must keep one blank above editor: {lines:?}"
    );
    let footer = footer_line(&lines);
    assert!(footer.contains("~/xylitol"), "{footer}");
    assert!(footer.contains("model-name"), "{footer}");
    assert!(
        !footer.contains("enter submit"),
        "footer must not be a key-chord wall: {footer}"
    );
}

#[test]
fn layout_busy_status_stays_one_row() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta("~/xylitol", "model-name");
    let mut model = UiModel::new();
    model.begin_run("hello");
    root.apply_ui_model(&model);
    let lines = root.render(80);
    let working: Vec<_> = lines.iter().filter(|l| l.contains("Working")).collect();
    assert_eq!(
        working.len(),
        1,
        "busy status must stay one spinner row: {lines:?}"
    );
}

#[test]
fn layout_compacting_and_retry_stay_single_status_row() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta("~/xylitol", "model-name");

    let mut compacting = UiModel::new();
    compacting.begin_run("hi");
    compacting.status = Some("Compacting".into());
    root.apply_ui_model(&compacting);
    let compact_lines = root.render(80);
    let compact_status: Vec<_> = compact_lines
        .iter()
        .filter(|l| l.contains("Compacting"))
        .collect();
    assert_eq!(
        compact_status.len(),
        1,
        "Compacting must be a single status row: {compact_lines:?}"
    );
    let footer = footer_line(&compact_lines);
    assert!(
        !footer.contains("Compacting"),
        "Compacting must not live in footer: {footer}"
    );

    let mut retrying = UiModel::new();
    retrying.begin_run("hi");
    retrying.status = Some("Retry 1/3".into());
    root.apply_ui_model(&retrying);
    let retry_lines = root.render(80);
    let retry_status: Vec<_> = retry_lines.iter().filter(|l| l.contains("Retry")).collect();
    assert_eq!(
        retry_status.len(),
        1,
        "Retry must be a single status row: {retry_lines:?}"
    );
    let footer = footer_line(&retry_lines);
    assert!(
        !footer.contains("Retry"),
        "Retry must not live in footer: {footer}"
    );
}

#[test]
fn layout_busy_status_is_separate_from_footer() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta("~/xylitol", "model-name");
    let mut model = UiModel::new();
    model.begin_run("hello");
    root.apply_ui_model(&model);
    let lines = root.render(80);
    assert!(
        lines.iter().any(|l| l.contains("Working")),
        "busy status row missing: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| {
            l.contains('⠋')
                || l.contains('⠙')
                || l.contains('⠹')
                || l.contains('⠸')
                || l.contains('⠼')
                || l.contains('⠴')
                || l.contains('⠦')
                || l.contains('⠧')
                || l.contains('⠇')
                || l.contains('⠏')
                || l.contains('⬢')
        }),
        "busy status must include spinner frame: {lines:?}"
    );
    let footer = footer_line(&lines);
    assert!(
        !footer.contains("Working"),
        "Working must not live in footer: {footer}"
    );
    assert!(
        !footer.contains('⠋') && !footer.contains('⠙'),
        "spinner must not live in footer: {footer}"
    );
    assert!(
        footer.contains("~/xylitol") && footer.contains("model-name"),
        "{footer}"
    );

    let _ = root.tick();
    let after = root.render(80);
    assert!(
        after.iter().any(|l| l.contains("Working")),
        "tick must keep busy status: {after:?}"
    );
}

#[test]
fn scrollback_user_message_no_wash_bg() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta(".", "m");
    let mut model = UiModel::new();
    model.entries.push(super::bridge::UiEntry::User {
        text: "hello bg".into(),
    });
    root.apply_ui_model(&model);
    let joined = root.render(80).join("\n");
    assert!(joined.contains("hello bg"), "user text missing: {joined}");
    let user_line = joined
        .lines()
        .find(|l| strip_ansi(l).contains("hello bg"))
        .expect("user line");
    assert!(
        !user_line.contains("\x1b[48;2;"),
        "user row MUST NOT apply user-message-bg wash: {user_line:?}"
    );
}

#[test]
fn scrollback_bash_block_tint_and_gap() {
    use super::bridge::BashBlockStatus;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta(".", "m");
    let mut model = UiModel::new();
    model.entries.push(super::bridge::UiEntry::User {
        text: "before".into(),
    });
    model.entries.push(super::bridge::UiEntry::Bash {
        id: "bash-t".into(),
        command: "echo hi".into(),
        status: BashBlockStatus::Success,
        output: "hi".into(),
        exclude_from_context: false,
    });
    root.apply_ui_model(&model);
    let lines = root.render(80);
    let is_inter_spacer = |l: &str| l.contains("\x1b[49m") && !l.contains("\x1b[48;2");
    let before = lines
        .iter()
        .position(|l| strip_ansi(l).contains("before"))
        .expect("user");
    let bash = lines
        .iter()
        .position(|l| strip_ansi(l).contains("$ echo hi"))
        .expect("bash");
    assert!(before < bash);
    let spacer_run = lines[before + 1..bash]
        .iter()
        .filter(|l| is_inter_spacer(l))
        .count();
    assert!(
        spacer_run >= 1,
        "att10 untinted spacer between blocks: {spacer_run}"
    );
    let joined = lines.join("\n");
    assert!(
        joined.contains("\x1b[48;2;"),
        "bash success status rail missing: {joined:?}"
    );
    let bash_line = lines
        .iter()
        .find(|l| strip_ansi(l).contains("$ echo hi"))
        .expect("$ echo");
    let wash = {
        let p = xylitol_tui::Palette::dark();
        format!(
            "\x1b[48;2;{};{};{}m",
            p.tool_success_bg.r, p.tool_success_bg.g, p.tool_success_bg.b
        )
    };
    assert!(
        !bash_line.contains(&wash),
        "bash MUST NOT use full tool-success-bg wash: {bash_line:?}"
    );
}

#[test]
fn scrollback_bash_ctrl_o_viewport_keeps_rail() {
    use super::bridge::BashBlockStatus;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta(".", "m");
    let mut model = UiModel::new();
    let long_out: String = (0..20).map(|i| format!("line-{i}\n")).collect();
    model.entries.push(super::bridge::UiEntry::Bash {
        id: "bash-t".into(),
        command: "seq".into(),
        status: BashBlockStatus::Success,
        output: long_out,
        exclude_from_context: false,
    });
    root.apply_ui_model(&model);

    let collapsed = root.render(160);
    let joined = collapsed.join("\n");
    assert!(
        strip_ansi(&joined).contains("click to expand"),
        "collapsed viewport hint missing"
    );
    let bash_line = collapsed
        .iter()
        .find(|l| strip_ansi(l).contains("$ seq"))
        .expect("$ seq");
    assert!(
        bash_line.contains("\x1b[48;2;"),
        "bash header must have status rail"
    );
    assert!(
        xylitol_tui::visible_width(bash_line) >= 160,
        "railed row must span terminal width, got {}",
        xylitol_tui::visible_width(bash_line)
    );

    root.toggle_tools_output_default();
    assert!(root.fold().defaults.tools_output_expanded);
    let expanded = root.render(160).join("\n");
    assert!(
        !strip_ansi(&expanded).contains("click to expand"),
        "expanded viewport should not show collapse hint"
    );
    assert!(strip_ansi(&expanded).contains("line-0"));
    assert!(strip_ansi(&expanded).contains("line-19"));
}

#[test]
fn layout_ascii_user_glyph() {
    use super::layout::UiRoot;
    use super::widgets::GlyphSet;

    let mut root = UiRoot::new();
    root.set_glyphs(GlyphSet::Ascii);
    root.set_layout_meta(".", "m");
    let mut model = UiModel::new();
    model.begin_run("hi");
    root.apply_ui_model(&model);
    let lines = root.render(80);
    let joined = lines.join("\n");
    assert!(
        joined.contains("> hi") || joined.contains(">\x1b") || joined.contains("> "),
        "ascii user glyph missing: {joined}"
    );
    assert!(!joined.contains('❯'), "{joined}");
}

#[test]
fn scrollback_assistant_uses_markdown_not_plain_prefix() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta(".", "m");
    let mut model = UiModel::new();
    model.entries.push(super::bridge::UiEntry::Assistant {
        text: "**bold** hi".into(),
    });
    root.apply_ui_model(&model);
    let joined = root.render(80).join("\n");
    assert!(
        !joined.contains("assistant:"),
        "must not use plain assistant: prefix: {joined}"
    );
    assert!(joined.contains("hi"), "{joined}");
}

#[test]
fn scrollback_thinking_fold_shows_no_key_hint() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;
    use xylitol_tui::InputEvent;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: super::bridge::allocate_thinking_id(&[], "secret plan"),
        text: "secret plan".into(),
        elapsed_secs: None,
    });
    root.apply_ui_model(&model);
    let idle = root.render(80).join("\n");
    assert!(!idle.contains("(Ctrl+T)"), "{idle}");
    assert!(
        idle.contains("Thought"),
        "flushed thinking L1 is Thought: {idle}"
    );
    assert!(
        !idle.contains("secret plan"),
        "collapsed must hide body: {idle}"
    );

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    root.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Char('t'),
        KeyModifiers::CONTROL,
    )));
    let after_unbound = root.render(80).join("\n");
    assert!(
        !after_unbound.contains("secret plan"),
        "ctrl+t default chord contracted: {after_unbound}"
    );
    root.toggle_fold_target(FoldTarget::Thinking(super::bridge::allocate_thinking_id(
        &[],
        "secret plan",
    )));
    let open = root.render(80).join("\n");
    assert!(open.contains("secret plan"), "{open}");
}

#[test]
fn scrollback_diff_header_tint_and_body() {
    use super::layout::UiRoot;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.entries.push(super::bridge::UiEntry::Diff {
        summary: "edit foo.rs".into(),
        display_diff: "+ hello\n- world\n".into(),
    });
    root.apply_ui_model(&model);
    let collapsed = root.render(80).join("\n");
    assert!(!collapsed.contains("(Alt+E)"), "{collapsed}");
    assert!(collapsed.contains("edit foo.rs"), "{collapsed}");

    root.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Char('e'),
        KeyModifiers::ALT,
    )));
    let still_collapsed = root.render(80).join("\n");
    assert!(
        still_collapsed.contains("edit foo.rs"),
        "alt+e contracted; diff header stays: {still_collapsed}"
    );
    let open = root.render(80).join("\n");
    assert!(
        open.contains("hello") || open.contains('+'),
        "expanded diff body missing: {open}"
    );
}

#[test]
fn scrollback_entry_cache_limits_misses_under_streaming() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.begin_run("hello");
    for i in 0..30 {
        model.entries.push(super::bridge::UiEntry::Assistant {
            text: format!("history-{i}\n\nparagraph"),
        });
    }
    root.apply_ui_model(&model);
    let _ = root.render(80);
    root.clear_scrollback_entry_misses_for_test();

    for i in 0..20 {
        model.streaming_assistant.push_str(&format!("x{i}"));
        root.apply_ui_model(&model);
        let _ = root.render(80);
    }
    let misses = root.scrollback_entry_misses_for_test();
    assert!(
        misses <= 2,
        "TextDelta must not re-Markdown all history; misses={misses}"
    );
}

#[tokio::test]
async fn load_earlier_prepends_page_from_store() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_resume_session(
        "s1",
        vec![history_message("u2", Some("u1"), "current")],
        true,
    );
    request_load_earlier(&session);
    let mut driver = ScriptedDriver::new();
    driver.set_session_messages(vec![history_message("u1", None, "older")]);
    let mut stream = None;
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert!(!session.loaded_history_has_more());
    assert!(
        session.ui_model().entries.iter().any(
            |entry| matches!(entry, super::bridge::UiEntry::User { text } if text.contains("older"))
        ),
        "loaded page must be prepended: {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn load_earlier_keeps_the_scroll_anchor_on_the_same_content_row() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let mut entries = Vec::new();
    let mut prev: Option<String> = None;
    for i in 0..60 {
        let id = format!("e{i:02}");
        let body = if i == 30 {
            "anchored-body".to_string()
        } else {
            format!("filler-{i:02}")
        };
        entries.push(history_message(&id, prev.as_deref(), &body));
        prev = Some(id);
    }
    session.apply_resume_session("s1", entries, true);
    session.render_now().unwrap();
    session.render_now().unwrap();
    let notch = session.tui.application_owned_wheel_notch();
    assert!(
        session.tui.application_owned_scroll_by(-(notch * 6)),
        "fixture must be scrollable"
    );
    session.render_now().unwrap();
    let lines = session
        .tui
        .application_owned_content_lines()
        .unwrap_or_default();
    if let Some(known) = lines
        .iter()
        .position(|line| strip_ansi(line).contains("filler-20"))
    {
        session.tui.application_owned_set_scroll_top(known);
        session.render_now().unwrap();
    }

    let marker = |s: &HostSession<TestTerminal>| {
        s.tui
            .application_owned_content_lines()
            .map(|lines| {
                lines
                    .iter()
                    .position(|l| xylitol_tui::utils::strip_ansi_codes(l).contains("anchored-body"))
            })
            .unwrap_or(None)
    };
    let before = marker(&session).expect("anchored row must be rendered");
    let scroll_before = session.tui.application_owned_scroll_top();
    assert!(scroll_before > 0, "must be scrolled off the content top");

    request_load_earlier(&session);
    let mut driver = ScriptedDriver::new();
    driver.set_session_messages(vec![history_message("u1", None, "older-body")]);
    let mut stream = None;
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    session.render_now().unwrap();

    let after = marker(&session).expect("anchored row must survive the prepend");
    let scroll_after = session.tui.application_owned_scroll_top();
    let offset_before = before as isize - scroll_before as isize;
    let offset_after = after as isize - scroll_after as isize;
    assert_eq!(
        offset_after, offset_before,
        "prepending a page must keep the anchored row at the same screen offset          (before row={before} top={scroll_before}, after row={after} top={scroll_after})"
    );
}

#[tokio::test]
async fn load_earlier_expands_buffer_when_store_exhausted() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crate::history_window::{HISTORY_PAGE, HISTORY_WINDOW};

    let entries: Vec<_> = (0..HISTORY_WINDOW + HISTORY_PAGE)
        .map(|i| {
            let parent = (i > 0).then(|| format!("u{}", i - 1));
            history_message(&format!("u{i}"), parent.as_deref(), "body")
        })
        .collect();
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_resume_session("s1", entries, false);
    let before = session.ui_model().entries.len();
    request_load_earlier(&session);
    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();

    assert!(
        session.ui_model().entries.len() > before,
        "collapsed buffer must expand: before={before} after={}",
        session.ui_model().entries.len()
    );
}

#[tokio::test]
async fn load_earlier_reports_driver_error_and_clears_hint_on_empty_page() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_resume_session(
        "s1",
        vec![history_message("u2", Some("u1"), "current")],
        true,
    );
    request_load_earlier(&session);
    let mut driver = ScriptedDriver::new();
    driver.set_get_messages_error(Some("boom".into()));
    let mut stream = None;
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    assert!(
        session
            .ui_model()
            .entries
            .iter()
            .any(|entry| matches!(entry, super::bridge::UiEntry::ScrollNotice { text } if text.contains("boom"))),
        "driver error must surface as a scroll notice: {:?}",
        session.ui_model().entries
    );

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_resume_session(
        "s1",
        vec![history_message("u2", Some("u1"), "current")],
        true,
    );
    request_load_earlier(&session);
    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .unwrap();
    assert!(
        !session.ui_model().entries.iter().any(
            |entry| matches!(entry, super::bridge::UiEntry::ScrollNotice { text } if text.contains("加载更早"))
        ),
        "empty page must clear the load-earlier hint: {:?}",
        session.ui_model().entries
    );
}

// ==== Paint cache, streaming & viewport anchoring ==== ~keep
#[test]
fn bang_chunk_marks_dirty_and_paints_on_tick() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let mut clock = MockClock::new();
    session.tui.set_clock(Box::new(clock.clone()));
    session.begin_bash_exec("echo hi", false);
    session.render_now().expect("warm");
    let frames = session.tui.frame_count();
    session.append_bash_chunk(b"hi from bang\n");
    assert_eq!(
        session.tui.frame_count(),
        frames,
        "chunk must not force immediate paint"
    );
    clock.advance(std::time::Duration::from_millis(20));
    session.tui.set_clock(Box::new(clock));
    session.step(HostEvent::Tick).expect("tick");
    assert!(
        session.tui.frame_count() > frames,
        "Tick must paint after paint_dirty bang chunk"
    );
    let text = session.tui.terminal.frames().join("\n");
    assert!(
        session
            .ui_model()
            .entries
            .iter()
            .any(|e| matches!(e, super::bridge::UiEntry::Bash { output, .. } if output.contains("hi from bang")))
            || text.contains("hi from bang"),
        "bash chunk must land in model/viewport"
    );
}

#[test]
fn upper_cache_reused_across_spinner_ticks() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    root.set_layout_meta("~/xylitol", "model-name");
    let mut model = UiModel::new();
    model.begin_run("hello");
    for i in 0..40 {
        model.entries.push(super::bridge::UiEntry::Assistant {
            text: format!("line-{i}"),
        });
    }
    root.apply_ui_model(&model);
    let _ = root.render(80);
    let rebuilt = root.upper_rebuild_count_for_test();
    assert!(rebuilt >= 1);
    for _ in 0..5 {
        let _ = root.tick();
        let _ = root.render(80);
    }
    assert_eq!(
        root.upper_rebuild_count_for_test(),
        rebuilt,
        "spinner ticks must reuse upper cache"
    );
    model.entries.push(super::bridge::UiEntry::Assistant {
        text: "extra".into(),
    });
    root.apply_ui_model(&model);
    let _ = root.render(80);
    assert!(
        root.upper_rebuild_count_for_test() > rebuilt,
        "apply_ui_model must invalidate upper cache"
    );
}

#[test]
fn set_loaded_resources_skips_identical_snap_upper_bump() {
    use crate::driver::LoadedResourcesSnapshot;
    use xylitol_tui::Component;

    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let snap = LoadedResourcesSnapshot {
        mcp_configured: 2,
        mcp_connecting_label: Some("connecting 0/2".into()),
        ..LoadedResourcesSnapshot::default()
    };
    root.set_loaded_resources(snap.clone());
    let _ = root.render(80);
    let rebuilt = root.upper_rebuild_count_for_test();
    root.set_loaded_resources(snap);
    let _ = root.render(80);
    assert_eq!(
        root.upper_rebuild_count_for_test(),
        rebuilt,
        "identical loaded-resources snap MUST NOT invalidate upper"
    );
    root.set_loaded_resources(LoadedResourcesSnapshot {
        mcp_configured: 2,
        mcp_connecting_label: Some("connecting 1/2".into()),
        ..LoadedResourcesSnapshot::default()
    });
    let _ = root.render(80);
    assert!(
        root.upper_rebuild_count_for_test() > rebuilt,
        "label change MUST invalidate upper"
    );
}

#[test]
fn streaming_assistant_reuses_stable_prefix_under_deltas() {
    use super::layout::{LayoutTheme, UiRoot};
    use super::widgets::{
        FoldHitTable, GlyphSet, ScrollbackFold, ScrollbackPaintCache,
        find_stable_markdown_prefix_end, render_scrollback,
    };

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.begin_run("hello");
    model.streaming_assistant = "alpha para\n\nbeta para\n\n".into();
    root.apply_ui_model(&model);
    let _ = root.render(80);
    root.clear_streaming_assistant_parse_counts_for_test();

    for i in 0..40 {
        model.streaming_assistant.push_str(&format!("tok{i} "));
        if i % 10 == 9 {
            model.streaming_assistant.push_str("\n\n");
        }
        root.apply_ui_model(&model);
        let _ = root.render(80);
    }

    let full = root.streaming_assistant_full_parses_for_test();
    assert!(
        full <= 8,
        "stable prefix must limit full Markdown parses; full_parses={full}"
    );
    assert!(
        find_stable_markdown_prefix_end(&model.streaming_assistant) > 0,
        "fixture must keep a stable prefix"
    );

    let theme = LayoutTheme::product_dark();
    let glyphs = GlyphSet::from_env();
    let fold = ScrollbackFold::default();
    let mut warm = ScrollbackPaintCache::default();
    let mut growing = UiModel::new();
    growing.streaming_assistant = "alpha para\n\nbeta para\n\n".into();
    let _ = render_scrollback(
        &growing,
        glyphs,
        theme,
        &fold,
        &mut crate::activity_fold::ActivityFoldState::default(),
        80,
        &mut warm,
        &mut FoldHitTable::default(),
    );
    for i in 0..40 {
        growing.streaming_assistant.push_str(&format!("tok{i} "));
        if i % 10 == 9 {
            growing.streaming_assistant.push_str("\n\n");
        }
        let _ = render_scrollback(
            &growing,
            glyphs,
            theme,
            &fold,
            &mut crate::activity_fold::ActivityFoldState::default(),
            80,
            &mut warm,
            &mut FoldHitTable::default(),
        );
    }
    assert_eq!(
        growing.streaming_assistant, model.streaming_assistant,
        "warm growth must match root fixture text"
    );
    assert!(
        warm.streaming_assistant.full_parses <= 8,
        "warm cache full_parses={}",
        warm.streaming_assistant.full_parses
    );
    let got = render_scrollback(
        &growing,
        glyphs,
        theme,
        &fold,
        &mut crate::activity_fold::ActivityFoldState::default(),
        80,
        &mut warm,
        &mut FoldHitTable::default(),
    );
    let mut cold = ScrollbackPaintCache::default();
    let expected = render_scrollback(
        &growing,
        glyphs,
        theme,
        &fold,
        &mut crate::activity_fold::ActivityFoldState::default(),
        80,
        &mut cold,
        &mut FoldHitTable::default(),
    );
    assert_eq!(
        got, expected,
        "warm incremental paint must match cold full Markdown + stream ellipsis"
    );
}

#[test]
fn streaming_assistant_partial_fence_keeps_height() {
    use super::layout::{LayoutTheme, UiRoot};
    use super::widgets::{
        FoldHitTable, GlyphSet, ScrollbackFold, ScrollbackPaintCache, render_scrollback,
    };
    use xylitol_tui::utils::strip_ansi_codes;

    let theme = LayoutTheme::product_dark();
    let glyphs = GlyphSet::from_env();
    let fold = ScrollbackFold::default();
    let body = "```rust\nprint(1)\n";

    let paint = |text: &str| {
        let mut model = UiModel::new();
        model.begin_run("hi");
        model.streaming_assistant = text.into();
        render_scrollback(
            &model,
            glyphs,
            theme,
            &fold,
            &mut crate::activity_fold::ActivityFoldState::default(),
            80,
            &mut ScrollbackPaintCache::default(),
            &mut FoldHitTable::default(),
        )
    };

    let complete = paint(&format!("{body}```"));
    for partial in ["`", "``"] {
        let got = paint(&format!("{body}{partial}"));
        assert_eq!(
            got.len(),
            complete.len(),
            "partial {partial:?} scrollback height {} != complete {}",
            got.len(),
            complete.len()
        );
        let vis = got.iter().map(|l| strip_ansi_codes(l)).collect::<Vec<_>>();
        let vis_text = vis.join("\n");
        assert!(
            vis.iter().any(|l| l.contains("print(1)")),
            "code body must remain:\n{vis_text}"
        );
        assert!(
            !vis_text.contains("```"),
            "must not paint fence chrome:\n{vis_text}"
        );
    }

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.begin_run("hi");
    model.streaming_assistant = format!("{body}``");
    root.apply_ui_model(&model);
    let _ = root.render(80);
    let partial_n = root.streaming_assistant_last_lines_for_test();
    model.streaming_assistant = format!("{body}```");
    root.apply_ui_model(&model);
    let _ = root.render(80);
    let complete_n = root.streaming_assistant_last_lines_for_test();
    assert_eq!(
        partial_n, complete_n,
        "UiRoot streaming block height {partial_n} != {complete_n}"
    );
    let full = root.streaming_assistant_full_parses_for_test();
    assert!(
        full >= 1,
        "fence-only buffer has no stable prefix; full parses still run, got {full}"
    );
}

#[test]
fn streaming_ellipsis_is_markdown_themed() {
    use super::layout::LayoutTheme;
    use super::widgets::{
        FoldHitTable, GlyphSet, ScrollbackFold, ScrollbackPaintCache, render_scrollback,
    };

    let mut model = UiModel::new();
    model.begin_run("hi");
    model.streaming_assistant = "hello".into();
    let lines = render_scrollback(
        &model,
        GlyphSet::from_env(),
        LayoutTheme::product_dark(),
        &ScrollbackFold::default(),
        &mut crate::activity_fold::ActivityFoldState::default(),
        80,
        &mut ScrollbackPaintCache::default(),
        &mut FoldHitTable::default(),
    );
    let vis_line = lines
        .iter()
        .map(|l| strip_ansi(l))
        .find(|l| l.contains('…'))
        .expect("stream marker line");
    assert!(
        vis_line.contains("hello") && vis_line.contains('…'),
        "Markdown-parsed … MUST join the suffix line, got {vis_line:?}"
    );
}

#[test]
fn streaming_paint_does_not_break_bash_ctrl_o_viewport() {
    use super::bridge::BashBlockStatus;
    use super::layout::UiRoot;
    let mut root = UiRoot::new();
    root.set_layout_meta(".", "m");
    let mut model = UiModel::new();
    model.begin_run("hi");
    model.streaming_assistant = "streaming…\n\nmore ".into();
    let long_out: String = (0..20).map(|i| format!("line-{i}\n")).collect();
    model.entries.push(super::bridge::UiEntry::Bash {
        id: "bash-t".into(),
        command: "seq".into(),
        status: BashBlockStatus::Success,
        output: long_out,
        exclude_from_context: false,
    });
    root.apply_ui_model(&model);
    let _ = root.render(100);
    assert!(
        !root.fold().defaults.tools_output_expanded,
        "default viewport collapsed"
    );
    root.toggle_tools_output_default();
    assert!(
        root.fold().defaults.tools_output_expanded,
        "output viewport default action must expand while assistant streams"
    );
    let expanded = root.render(100);
    assert!(
        !strip_ansi(&expanded.join("\n")).contains("click to expand"),
        "expanded viewport must drop collapse hint"
    );
}

#[test]
fn models_picker_left_right_step_thinking_levels() {
    use super::layout::{ModelPickerRow, UiRoot};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use xylitol_tui::{Component, InputEvent};

    let levels = vec![
        "off".into(),
        "minimal".into(),
        "low".into(),
        "medium".into(),
        "high".into(),
    ];
    let row = ModelPickerRow {
        id: "qwen".into(),
        label: "qwen".into(),
        levels: levels.clone(),
        provisional: "medium".into(),
    };
    let mut root = UiRoot::new();
    let _ = root.render(120);
    root.mount_models_picker(vec![row]);

    root.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Left,
        KeyModifiers::NONE,
    )));
    root.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::NONE,
    )));
    let Some(crate::layout::UiIntent::ModelSelect(left)) = root.pop_intent() else {
        panic!("left confirm");
    };
    assert_eq!(left.model_id, "qwen");
    assert_eq!(left.thinking, "low");

    let row = ModelPickerRow {
        id: "qwen".into(),
        label: "qwen".into(),
        levels,
        provisional: "medium".into(),
    };
    root.mount_models_picker(vec![row]);
    root.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Right,
        KeyModifiers::NONE,
    )));
    root.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::NONE,
    )));
    let Some(crate::layout::UiIntent::ModelSelect(right)) = root.pop_intent() else {
        panic!("right confirm");
    };
    assert_eq!(right.thinking, "high");
}

#[test]
fn application_owned_copy_notice_fixed_zone_ath31() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut session = HostSession::new_product_ui_with_meta_mode(
        TestTerminal::new(80, 24),
        "/tmp".into(),
        "model".into(),
        xylitol_tui::InteractionMode::ApplicationOwned,
    );
    session.push_scroll_notice("hello world for application-owned copy");
    session.render_now().unwrap();

    let selection_row = painted_row(&session, "hello world");

    let root = session.ui_root().expect("product ui root").clone();
    let (origin_row, origin_col) = root.borrow().editor_screen_origin_for_test();
    assert_eq!(origin_col, 0);
    let term_rows = session.tui.terminal.rows() as usize;
    let dock = session.tui.dock_rows();
    assert!(
        origin_row as usize >= term_rows.saturating_sub(dock),
        "editor origin must sit in ApplicationOwned dock band: origin={origin_row} dock_top={}",
        term_rows.saturating_sub(dock)
    );

    let mouse = |kind, col, row| {
        InputEvent::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    session
        .step(HostEvent::Input(mouse(
            MouseEventKind::Down(MouseButton::Left),
            0,
            selection_row,
        )))
        .unwrap();
    session
        .step(HostEvent::Input(mouse(
            MouseEventKind::Drag(MouseButton::Left),
            5,
            selection_row,
        )))
        .unwrap();
    session
        .step(HostEvent::Input(mouse(
            MouseEventKind::Up(MouseButton::Left),
            5,
            selection_row,
        )))
        .unwrap();
    session.render_now().unwrap();

    assert_eq!(root.borrow().copy_notice_body_for_test(), Some("Copied"));
    assert!(
        root.borrow().toast_notice_body().is_none(),
        "ath31 MUST NOT use Error: toast-notice for copy success"
    );
    let joined = session.tui.terminal.frames().concat();
    assert!(
        joined.contains("Copied"),
        "frame MUST show Copied cue, got: {joined:?}"
    );
    assert!(
        !joined.contains("Error: Copied") && !joined.contains("Error:Copied"),
        "Copied MUST NOT be Error: toast morph, got: {joined:?}"
    );
}

#[test]
fn application_owned_copy_notice_arms_copied_cue_not_error_toast() {
    let mut session = HostSession::new_product_ui_with_meta_mode(
        TestTerminal::new(80, 24),
        "/tmp".into(),
        "model".into(),
        xylitol_tui::InteractionMode::ApplicationOwned,
    );
    session.render_now().unwrap();
    let root = session.ui_root().expect("ui root");
    root.borrow_mut().arm_copy_notice();
    assert_eq!(root.borrow().copy_notice_body_for_test(), Some("Copied"));
    assert!(root.borrow().toast_notice_body().is_none());
    session.tui.request_render(false);
    session.render_now().unwrap();
    let frame = xylitol_tui::utils::strip_ansi_codes(&session.tui.last_painted_lines().join("\n"));
    assert!(
        frame.contains("Copied"),
        "ApplicationOwned copy cue must paint in viewport overlay: {frame}"
    );
    assert!(
        !frame.contains("Error: Copied"),
        "must not use Error: toast shape: {frame}"
    );
}

#[test]
fn client_notice_stack_pins_scrolled_ao_viewport() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    for i in 0..80 {
        session.push_scroll_notice(format!("row-{i:02}"));
    }
    session.render_now().unwrap();
    let notch = session.tui.application_owned_wheel_notch();
    assert!(
        session.tui.application_owned_scroll_by(-(notch * 8)),
        "must leave the content top"
    );
    session.render_now().unwrap();
    assert!(
        session.tui.application_owned_scroll_top() > 0,
        "scroll_top must be off content 0"
    );

    let root = session.ui_root().expect("ui").clone();
    root.borrow_mut().arm_copy_notice();
    session.tui.request_render(false);
    session.render_now().unwrap();

    let painted = session.tui.last_painted_lines();
    assert!(!painted.is_empty());
    let first = xylitol_tui::utils::strip_ansi_codes(&painted[0]);
    assert!(
        first.contains("✓ Copied"),
        "visible top must pin Copied: {first:?}"
    );
    assert!(
        !first.contains("Error"),
        "must not use Error: prefix: {first:?}"
    );
    let content0 = session
        .tui
        .application_owned_content_lines()
        .and_then(|c| c.first())
        .map(|l| xylitol_tui::utils::strip_ansi_codes(l))
        .unwrap_or_default();
    assert!(
        !content0.contains("Copied"),
        "unclipped content[0] must not hold the stack: {content0:?}"
    );
    let dock = session.tui.dock_rows().min(painted.len());
    let transcript = painted.len().saturating_sub(dock);
    for line in &painted[transcript..] {
        let plain = xylitol_tui::utils::strip_ansi_codes(line);
        assert!(
            !plain.contains("✓ Copied"),
            "stack must not cover dock: {plain:?}"
        );
    }
}

#[test]
fn streaming_append_keeps_scrolled_ao_viewport_anchored() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    for i in 0..120 {
        session.push_scroll_notice(format!("row-{i:03}"));
    }
    session.render_now().unwrap();
    let notch = session.tui.application_owned_wheel_notch();
    assert!(session.tui.application_owned_scroll_by(-(notch * 10)));
    session.render_now().unwrap();
    let anchored = session.tui.application_owned_scroll_top();
    assert!(anchored > 0, "must be off the content top");

    let top_before = anchored;
    for i in 0..30 {
        session.push_scroll_notice(format!("stream-{i:02}"));
        session.render_now().unwrap();
        assert_eq!(
            session.tui.application_owned_scroll_top(),
            top_before,
            "appending content while scrolled up must not move scroll_top (row {i})"
        );
    }
}

#[test]
fn dock_growth_keeps_scrolled_ao_viewport_anchored() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    for i in 0..120 {
        session.push_scroll_notice(format!("row-{i:03}"));
    }
    session.render_now().unwrap();
    session.render_now().unwrap();
    let notch = session.tui.application_owned_wheel_notch();
    assert!(session.tui.application_owned_scroll_by(-(notch * 6)));
    session.render_now().unwrap();
    let anchored = session.tui.application_owned_scroll_top();
    assert!(anchored > 0, "must be off the content top");
    let top_row = |s: &HostSession<TestTerminal>| {
        s.tui
            .application_owned_content_lines()
            .and_then(|c| c.get(s.tui.application_owned_scroll_top()))
            .map(|l| xylitol_tui::utils::strip_ansi_codes(l))
            .unwrap_or_default()
    };
    let before_row = top_row(&session);

    for dock in [9usize, 10, 10, 9] {
        session.tui.set_dock_rows(dock);
        session.render_now().unwrap();
        assert_eq!(
            top_row(&session),
            before_row,
            "dock change to {dock} rows must not slide the anchored top row"
        );
    }
}

#[test]
fn dock_viewport_oscillation_keeps_the_anchored_top_row() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    for i in 0..120 {
        session.push_scroll_notice(format!("row-{i:03}"));
    }
    session.render_now().unwrap();
    session.render_now().unwrap();
    session.render_now().unwrap();
    let notch = session.tui.application_owned_wheel_notch();
    assert!(session.tui.application_owned_scroll_by(-(notch * 30)));
    session.render_now().unwrap();

    let top_row = |s: &HostSession<TestTerminal>| {
        let lines = s.tui.application_owned_content_lines().unwrap_or_default();
        let top = s.tui.application_owned_scroll_top();
        lines
            .get(top)
            .map(|l| xylitol_tui::utils::strip_ansi_codes(l))
            .unwrap_or_default()
    };
    let lines = session
        .tui
        .application_owned_content_lines()
        .unwrap_or_default();
    if let Some(known) = lines
        .iter()
        .position(|line| strip_ansi(line).contains("row-080"))
    {
        session.tui.application_owned_set_scroll_top(known);
        session.render_now().unwrap();
    }
    let base = top_row(&session);
    assert!(
        base.contains("row-"),
        "anchor must be a content row: {base:?}"
    );

    for dock in [9usize, 12, 9, 14, 9] {
        session.tui.set_dock_rows(dock);
        session.render_now().unwrap();
        assert_eq!(
            top_row(&session),
            base,
            "dock={dock} rows must not slide the anchored top content row"
        );
    }
}

#[test]
fn streaming_deltas_do_not_drift_a_scrolled_viewport() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    for i in 0..120 {
        session.push_scroll_notice(format!("row-{i:03}"));
    }
    session.render_now().unwrap();
    session.render_now().unwrap();
    let notch = session.tui.application_owned_wheel_notch();
    assert!(session.tui.application_owned_scroll_by(-(notch * 6)));
    session.render_now().unwrap();
    let lines = session
        .tui
        .application_owned_content_lines()
        .unwrap_or_default();
    if let Some(known) = lines
        .iter()
        .position(|line| strip_ansi(line).contains("row-080"))
    {
        session.tui.application_owned_set_scroll_top(known);
        session.render_now().unwrap();
    }
    let top_before = session.tui.application_owned_scroll_top();
    let row_before = session
        .tui
        .application_owned_content_lines()
        .and_then(|c| c.get(top_before))
        .map(|l| xylitol_tui::utils::strip_ansi_codes(l))
        .unwrap_or_default();
    assert!(
        row_before.contains("row-"),
        "anchor must be content: {row_before:?}"
    );

    session.on_turn_started("stream");
    session.sync_dock_rows();
    session.render_now().unwrap();

    for i in 0..40 {
        apply_xy_event(
            session.ui_model_mut(),
            &XyEvent::TextDelta(format!("chunk-{i} of a long streaming answer. ")),
        );
        session.sync_ui_root_from_model();
        session.sync_dock_rows();
        session.render_now().unwrap();
        let top = session.tui.application_owned_scroll_top();
        let row = session
            .tui
            .application_owned_content_lines()
            .and_then(|c| c.get(top))
            .map(|l| xylitol_tui::utils::strip_ansi_codes(l))
            .unwrap_or_default();
        assert_eq!(
            row, row_before,
            "stream chunk {i} must not drift the anchored row (top={top}, was {top_before})"
        );
    }
}

#[test]
fn client_notice_stack_pins_after_reproject_without_rerender() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    for i in 0..80 {
        session.push_scroll_notice(format!("row-{i:02}"));
    }
    session.render_now().unwrap();
    let notch = session.tui.application_owned_wheel_notch();
    assert!(session.tui.application_owned_scroll_by(-(notch * 8)));
    session.render_now().unwrap();

    let root = session.ui_root().expect("ui").clone();
    root.borrow_mut().arm_copy_notice();
    session.tui.clear_ao_reproject_frames_for_test();
    session.tui.request_render(false);
    session.render_now().unwrap();
    assert!(
        session.tui.last_render_perf().ao_reprojected,
        "arming Copied must not force a component rebuild"
    );
    let first = xylitol_tui::utils::strip_ansi_codes(&session.tui.last_painted_lines()[0]);
    assert!(
        first.contains("✓ Copied"),
        "reproject must still pin Copied: {first:?}"
    );
}

// ==== Activity fold ==== ~keep
#[test]
fn activity_fold_att23_l2_shows_summary_keeps_user_asst_scrollnotice() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    for i in 0..3 {
        model.entries.extend(activity_turn(
            &format!("u{i}"),
            &format!("t{i}"),
            &format!("f{i}.rs"),
            &format!("a{i}"),
        ));
    }
    model.entries.push(super::bridge::UiEntry::ScrollNotice {
        text: "nav-note".into(),
    });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(plain.contains("u0"), "user must stay: {plain}");
    assert!(plain.contains("a0"), "final assistant must stay: {plain}");
    assert!(
        plain.contains("Explored") || plain.contains("file"),
        "L2 summary expected: {plain}"
    );
    assert!(
        !plain.contains("body-hidden-marker") && !plain.contains("f0.rs\nok"),
        "collapsed middle detail should not fully paint; got {plain}"
    );
    assert!(
        plain.contains("nav-note"),
        "ScrollNotice must stay: {plain}"
    );
}

#[test]
fn live_agent_end_sets_worked_for_clock() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(100, 30));
    session
        .ui_model_mut()
        .entries
        .push(crate::bridge::UiEntry::User { text: "u".into() });
    session
        .ui_model_mut()
        .entries
        .push(crate::bridge::UiEntry::Thinking {
            id: "th".into(),
            text: "consider".into(),
            elapsed_secs: Some(0),
        });
    session.apply_xy_unfenced(Box::new(crate::driver::XyEvent::AgentStart {
        session_id: "s".into(),
        model: "m".into(),
    }));
    session.apply_xy_unfenced(Box::new(crate::driver::XyEvent::AgentEnd {
        reason: None,
        messages: Vec::new(),
    }));
    let root = session.ui_root().expect("ui").clone();
    root.borrow_mut()
        .activity_mut()
        .force_level("seg-0", super::activity_fold::SegmentLevel::L3);
    root.borrow_mut().touch_activity();
    let plain = xylitol_tui::utils::strip_ansi_codes(&root.borrow_mut().render(100).join("\n"));
    assert!(
        plain.contains("Worked for <1s"),
        "live AgentEnd must stamp the segment clock: {plain}"
    );
}

#[test]
fn activity_fold_worked_for_sub_second_is_approx() {
    use super::activity_fold::{SegmentClock, SegmentLevel};
    use super::layout::UiRoot;
    use time::macros::datetime;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: "th".into(),
        text: "consider".into(),
        elapsed_secs: Some(0),
    });
    model
        .entries
        .push(super::bridge::UiEntry::Assistant { text: "a".into() });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L3);
    root.activity_mut().set_clock(
        "seg-0",
        SegmentClock {
            start: Some(datetime!(2026-01-01 0:00 UTC)),
            end: Some(datetime!(2026-01-01 0:00 UTC)),
        },
    );
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Worked for <1s"),
        "sub-second segment must show <1s: {plain}"
    );
}

#[test]
fn activity_fold_resume_keeps_milli_stamps_for_sub_second_wording() {
    use xylitol_plugin_sdk::session::{
        EntryBase, MessageEntry, SessionEntry, fixture_message_json,
    };

    let quick_assistant = serde_json::json!({
        "role": "assistant",
        "content": [
            { "type": "thinking", "thinking": "hmm" },
            { "type": "text", "text": "quick answer" },
        ],
    });
    let slow_assistant = serde_json::json!({
        "role": "assistant",
        "content": [
            { "type": "thinking", "thinking": "hmm slow" },
            { "type": "text", "text": "slow answer" },
        ],
    });
    let t0: u64 = 1_795_508_584_700;
    let mk = |id: &str, parent: Option<&str>, ts: u64, message: serde_json::Value| {
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: id.into(),
                parent_id: parent.map(str::to_string),
                timestamp: ts,
            },
            message,
        })
    };
    let entries = vec![
        mk("u1", None, t0, fixture_message_json("user", "quick ask")),
        mk("a1", Some("u1"), t0 + 400, quick_assistant),
        mk(
            "u2",
            Some("a1"),
            t0 + 5_000,
            fixture_message_json("user", "slow ask"),
        ),
        mk("a2", Some("u2"), t0 + 9_000, slow_assistant),
    ];

    assert_eq!(
        super::activity_fold::parse_timestamp("1795508584900").map(|dt| dt.unix_timestamp_nanos()),
        Some(1_795_508_584_900_000_000),
        "millisecond stamps must keep sub-second precision"
    );

    let mut session = HostSession::new_product_ui(TestTerminal::new(100, 30));
    session.apply_resume_session("sid-milli", entries, false);
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut()
        .activity_mut()
        .force_level("seg-0", super::activity_fold::SegmentLevel::L3);
    root.borrow_mut().touch_activity();
    let plain = xylitol_tui::utils::strip_ansi_codes(&root.borrow_mut().render(100).join("\n"));
    assert!(
        plain.contains("Worked for <1s"),
        "a 400ms turn must keep the <1s wording: {plain}"
    );
    assert!(
        !plain.contains("Worked for 1s"),
        "second-truncated stamps must not inflate a sub-second turn: {plain}"
    );
    assert!(
        plain.contains("Worked for 4s"),
        "whole-second turns keep their duration: {plain}"
    );
}

#[test]
fn activity_fold_abort_turn_envelope_restores_duration_from_end_mark() {
    use xylitol_plugin_sdk::session::{EntryBase, MessageEntry, SessionEntry};

    let t0: u64 = 1_795_508_584_700;
    let mk = |id: &str, parent: Option<&str>, ts: u64, message: serde_json::Value| {
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: id.into(),
                parent_id: parent.map(str::to_string),
                timestamp: ts,
            },
            message,
        })
    };
    let entries = vec![
        mk(
            "u1",
            None,
            t0,
            serde_json::json!({
                "role": "user",
                "content": [{ "type": "text", "text": "abort me" }],
                "timestamp": 0u64,
            }),
        ),
        mk(
            "a1",
            Some("u1"),
            t0 + 400,
            serde_json::json!({
                "role": "assistant",
                "content": [],
                "stopReason": "aborted",
                "timestamp": 0u64,
            }),
        ),
    ];

    let mut session = HostSession::new_product_ui(TestTerminal::new(100, 30));
    session.apply_resume_session("sid-abort-mark", entries, false);
    let root = session.ui_root().expect("product ui").clone();
    root.borrow_mut()
        .activity_mut()
        .force_level("seg-0", super::activity_fold::SegmentLevel::L3);
    root.borrow_mut().touch_activity();
    let plain = xylitol_tui::utils::strip_ansi_codes(&root.borrow_mut().render(100).join("\n"));
    assert!(
        plain.contains("abort me"),
        "the abort turn keeps its user row: {plain}"
    );
    assert!(
        plain.contains("Worked for <1s"),
        "the persisted end mark restores the sub-second turn end: {plain}"
    );
    assert!(
        !plain.contains("Activity"),
        "a mark-only cluster must not paint a cluster summary head: {plain}"
    );
    assert!(
        !plain.contains("Operation aborted"),
        "the persisted mark projects no aborted notice: {plain}"
    );
    let entries = &session.ui_model_mut().entries;
    assert!(
        entries.starts_with(&[
            crate::bridge::UiEntry::User {
                text: "abort me".into(),
            },
            crate::bridge::UiEntry::TurnAbortMark,
        ]),
        "the rebuilt transcript is the user row plus the invisible mark: {entries:?}"
    );
    assert_eq!(entries.len(), 3, "no assistant bubble row for the mark");
    assert!(matches!(
        entries.last(),
        Some(crate::bridge::UiEntry::ScrollNotice { .. })
    ));
}

#[test]
fn activity_fold_att24_worked_for_and_no_fake_duration_or_pm() {
    use super::activity_fold::{SegmentClock, SegmentLevel};
    use super::layout::UiRoot;
    use time::macros::datetime;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .extend(activity_turn("u", "t1", "a.rs", "done"));
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u2".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "edit1".into(),
        name: "edit".into(),
        args_preview: "b.rs".into(),
        args_full: String::new(),
        tool_path: Some("b.rs".into()),
        write_content: None,
        display_diff: Some("+new\n-old\n".into()),
        output: String::new(),
        is_error: false,
        done: true,
    });
    model
        .entries
        .push(super::bridge::UiEntry::Assistant { text: "a2".into() });
    root.apply_ui_model(&model);

    root.activity_mut().force_level("seg-0", SegmentLevel::L3);
    root.touch_activity();
    let plain_no = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain_no.contains("Worked for"),
        "L3 row without stamps still paints Worked for: {plain_no}"
    );
    assert!(
        !plain_no.contains("Worked for 0")
            && !plain_no.contains("Worked for 1")
            && !plain_no.contains("Worked for 2"),
        "must not fake duration: {plain_no}"
    );

    root.activity_mut().set_clock(
        "seg-0",
        SegmentClock {
            start: Some(datetime!(2026-01-01 0:00 UTC)),
            end: Some(datetime!(2026-01-01 0:02:03 UTC)),
        },
    );
    root.touch_activity();
    let plain_yes = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain_yes.contains("Worked for 2m 3s"),
        "reliable stamps → duration: {plain_yes}"
    );

    root.activity_mut().force_level("seg-3", SegmentLevel::L2);
    root.touch_activity();
    let plain_l2 = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain_l2.contains("+1 -1") || plain_l2.contains("+1") && plain_l2.contains("-1"),
        "reliable diff pm: {plain_l2}"
    );
}

#[test]
fn activity_fold_att25_l2_ignores_alt_e_then_l0_restores_l1() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use xylitol_tui::InputEvent;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .extend(activity_turn("u", "only", "x.rs", "asst"));
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let before = strip_ansi(&root.render(100).join("\n"));
    root.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Char('e'),
        KeyModifiers::ALT,
    )));
    let after_alt = strip_ansi(&root.render(100).join("\n"));
    assert_eq!(
        before
            .lines()
            .filter(|l| l.contains("Explored") || l.contains("Worked"))
            .collect::<Vec<_>>(),
        after_alt
            .lines()
            .filter(|l| l.contains("Explored") || l.contains("Worked"))
            .collect::<Vec<_>>(),
        "Alt+E must not change L2 appearance"
    );

    root.activity_mut().toggle_cluster("seg-0:c0");
    root.touch_activity();
    if !root.fold().tools_effective("only") {
        root.handle_input(InputEvent::Key(KeyEvent::new(
            KeyCode::Char('e'),
            KeyModifiers::ALT,
        )));
    }
    let opened = strip_ansi(&root.render(100).join("\n"));
    assert!(
        opened.contains("x.rs") || opened.contains("read"),
        "opening the cluster must show the tool block: {opened}"
    );
    use super::widgets::FoldTarget;
    root.toggle_fold_target(FoldTarget::Tool("only".into()));
    assert!(
        !root.fold().tools_effective("only"),
        "after cluster expand, per-block L1 override must work again"
    );
}

#[test]
fn activity_fold_att26_auto_degrade_keeps_recent_and_streaming() {
    use super::activity_fold::{AutoTrigger, SegmentLevel};
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    for i in 0..4 {
        model.entries.extend(activity_turn(
            &format!("u{i}"),
            &format!("t{i}"),
            &format!("f{i}.rs"),
            &format!("a{i}"),
        ));
    }
    root.apply_ui_model(&model);
    let entries = root.activity().settings.enabled;
    assert!(entries);
    assert!(
        root.activity_mut()
            .auto_degrade(&model.entries, AutoTrigger::Rebuild, false)
    );
    assert_eq!(root.activity().level_of("seg-0"), SegmentLevel::L3);
    assert_eq!(root.activity().level_of("seg-3"), SegmentLevel::L3);
    assert_eq!(root.activity().level_of("seg-6"), SegmentLevel::L3);
    assert_eq!(root.activity().level_of("seg-9"), SegmentLevel::L3);

    let mut root2 = UiRoot::new();
    root2.apply_ui_model(&model);
    root2
        .activity_mut()
        .auto_degrade(&model.entries, AutoTrigger::TurnCompleted, true);
    assert_eq!(
        root2.activity().level_of("seg-9"),
        SegmentLevel::L0,
        "streaming current turn must not auto-crush"
    );
}

#[test]
fn activity_fold_att27_markers_and_full_chord_hints() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;
    use super::widgets::GlyphSet;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.entries.extend(activity_turn("u", "t", "a.rs", "a"));
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    let fold_mark = GlyphSet::from_env().fold();
    let unfold_mark = GlyphSet::from_env().unfold();
    assert!(
        plain.contains("Worked for"),
        "L2 envelope header must stay: {plain}"
    );
    assert!(
        plain.contains(unfold_mark),
        "expanded envelope must use unfold marker: {plain}"
    );
    assert!(
        plain.contains(fold_mark),
        "L2 cluster heads must use fold marker: {plain}"
    );
    assert!(
        !plain.contains("(Alt+Shift+E)") && !plain.contains("(Alt+E)"),
        "activity heads must not echo chords: {plain}"
    );

    root.activity_mut().force_level("seg-0", SegmentLevel::L3);
    root.touch_activity();
    let plain3 = strip_ansi(&root.render(100).join("\n"));
    assert!(
        !plain3.contains("(Alt+Shift+E)"),
        "no chord on L3: {plain3}"
    );
    assert!(!plain3.contains("(Alt+E)"), "no Alt+E on L3: {plain3}");
}

#[test]
fn activity_fold_att28_expand_collapse_nearest_and_silent() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use xylitol_tui::InputEvent;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    for i in 0..3 {
        model.entries.extend(activity_turn(
            &format!("u{i}"),
            &format!("t{i}"),
            &format!("f{i}.rs"),
            &format!("a{i}"),
        ));
    }
    root.apply_ui_model(&model);
    root.activity_mut().auto_degrade(
        &model.entries,
        super::activity_fold::AutoTrigger::Rebuild,
        false,
    );
    assert_eq!(root.activity().level_of("seg-0"), SegmentLevel::L3);
    assert_eq!(root.activity().level_of("seg-6"), SegmentLevel::L3);

    assert!(root.expand_nearest_activity());
    assert_eq!(root.activity().level_of("seg-6"), SegmentLevel::L2);
    assert_eq!(root.activity().level_of("seg-0"), SegmentLevel::L3);

    assert!(root.collapse_nearest_activity());
    assert_eq!(root.activity().level_of("seg-6"), SegmentLevel::L3);

    let mut quiet_model = UiModel::new();
    for i in 0..2 {
        quiet_model.entries.extend(activity_turn(
            &format!("q{i}"),
            &format!("qt{i}"),
            &format!("q{i}.rs"),
            &format!("qa{i}"),
        ));
    }
    let mut quiet = UiRoot::new();
    quiet.apply_ui_model(&quiet_model);
    assert!(
        quiet.expand_nearest_activity(),
        "keep-window heads-only → expandNearest opens a cluster"
    );
    assert_eq!(quiet.activity().level_of("seg-0"), SegmentLevel::L0);
    assert_eq!(quiet.activity().level_of("seg-3"), SegmentLevel::L0);
    assert!(
        quiet.activity().cluster_is_expanded("seg-3", "seg-3:c0"),
        "expandNearest on keep-window opens a cluster without inventing an envelope"
    );

    let mut untouched = UiRoot::new();
    untouched.apply_ui_model(&quiet_model);
    untouched.handle_input(InputEvent::Key(KeyEvent::new(
        KeyCode::Char('e'),
        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT,
    )));
    assert_eq!(
        untouched.activity().level_of("seg-0"),
        SegmentLevel::L0,
        "virgin recent window → collapseNearest silent"
    );
    assert_eq!(untouched.activity().level_of("seg-3"), SegmentLevel::L0);
}

#[test]
fn activity_fold_att25_level_switch_local_paint_misses() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    for i in 0..6 {
        model.entries.push(super::bridge::UiEntry::Assistant {
            text: format!("history-{i}\n\nparagraph"),
        });
    }
    model
        .entries
        .extend(activity_turn("u", "only", "x.rs", "tail"));
    root.apply_ui_model(&model);
    let _ = root.render(80);
    root.clear_scrollback_entry_misses_for_test();

    root.activity_mut().force_level("seg-6", SegmentLevel::L2);
    root.touch_activity();
    let _ = root.render(80);
    let misses = root.scrollback_entry_misses_for_test();
    assert!(
        misses <= 3,
        "segment level switch must not re-Markdown all assistants; misses={misses}"
    );
}

#[test]
fn activity_fold_att31_expand_header_then_collapse() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .extend(activity_turn("u", "only", "x.rs", "asst"));
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let _ = root.render(100);
    root.toggle_fold_target(FoldTarget::Cluster("seg-0:c0".into()));
    let expanded = strip_ansi(&root.render(100).join("\n"));
    assert!(
        expanded.contains("x.rs") || expanded.contains("read"),
        "cluster expand must reveal L1: {expanded}"
    );
    root.toggle_fold_target(FoldTarget::Cluster("seg-0:c0".into()));
    let collapsed = strip_ansi(&root.render(100).join("\n"));
    assert!(
        collapsed.contains("Explored") || collapsed.contains("file"),
        "header remains after collapse: {collapsed}"
    );
    assert!(
        !collapsed.contains("x.rs\nok"),
        "collapsed cluster must hide tool body: {collapsed}"
    );
}

#[test]
fn activity_fold_envelope_header_stays_when_expanded() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;
    use super::widgets::{FoldTarget, GlyphSet};

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .extend(activity_turn("u", "only", "x.rs", "asst"));
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L3);
    root.touch_activity();
    let folded = strip_ansi(&root.render(100).join("\n"));
    let fold_mark = GlyphSet::from_env().fold();
    let unfold_mark = GlyphSet::from_env().unfold();
    assert!(folded.contains("Worked for"), "L3 envelope: {folded}");
    assert!(folded.contains(fold_mark), "L3 fold marker: {folded}");
    assert!(
        !folded.contains("Explored") && !folded.contains("x.rs"),
        "L3 must hide cluster heads: {folded}"
    );

    root.toggle_fold_target(FoldTarget::Segment("seg-0".into()));
    assert_eq!(root.activity().level_of("seg-0"), SegmentLevel::L2);
    let opened = strip_ansi(&root.render(100).join("\n"));
    assert!(
        opened.contains("Worked for"),
        "expanded envelope MUST keep Worked for header: {opened}"
    );
    assert!(
        opened.contains(unfold_mark),
        "expanded envelope MUST use ▾: {opened}"
    );
    assert!(
        opened.contains("Explored") || opened.contains("file"),
        "L2 must show cluster heads: {opened}"
    );
    assert!(
        root.fold_hits()
            .regions
            .iter()
            .any(|r| matches!(&r.target, FoldTarget::Segment(id) if id == "seg-0")),
        "expanded envelope MUST keep Segment hit"
    );

    root.toggle_fold_target(FoldTarget::Segment("seg-0".into()));
    assert_eq!(root.activity().level_of("seg-0"), SegmentLevel::L3);
    let refolded = strip_ansi(&root.render(100).join("\n"));
    assert!(refolded.contains("Worked for"), "re-fold: {refolded}");
    assert!(
        !refolded.contains("Explored"),
        "re-folded envelope hides cluster heads: {refolded}"
    );
}

#[test]
fn activity_fold_nested_mouse_envelope_vs_cluster() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "c0".into(),
        name: "read".into(),
        args_preview: "a.rs".into(),
        args_full: String::new(),
        tool_path: Some("a.rs".into()),
        write_content: None,
        display_diff: None,
        output: "ok0".into(),
        is_error: false,
        done: true,
    });
    model
        .entries
        .push(super::bridge::UiEntry::Assistant { text: "mid".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "c1".into(),
        name: "read".into(),
        args_preview: "b.rs".into(),
        args_full: String::new(),
        tool_path: Some("b.rs".into()),
        write_content: None,
        display_diff: None,
        output: "ok1".into(),
        is_error: false,
        done: true,
    });
    model.entries.push(super::bridge::UiEntry::Assistant {
        text: "last".into(),
    });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let _ = root.render(100);
    assert!(
        root.fold_hits()
            .regions
            .iter()
            .any(|reg| matches!(&reg.target, FoldTarget::Cluster(id) if id == "seg-0:c0"))
    );
    assert!(
        root.fold_hits()
            .regions
            .iter()
            .any(|reg| matches!(&reg.target, FoldTarget::Cluster(id) if id == "seg-0:c1"))
    );
    root.toggle_fold_target(FoldTarget::Cluster("seg-0:c0".into()));
    let _ = root.render(100);
    assert_eq!(root.activity().level_of("seg-0"), SegmentLevel::L2);
    assert!(
        root.fold_hits()
            .regions
            .iter()
            .any(|r| matches!(&r.target, FoldTarget::Tool(id) if id == "c0")),
        "opening cluster 0 must reveal its L1"
    );
    assert!(
        !root
            .fold_hits()
            .regions
            .iter()
            .any(|r| matches!(&r.target, FoldTarget::Tool(id) if id == "c1")),
        "cluster 1 must stay collapsed"
    );
}

#[test]
fn activity_fold_att26_rebuild_paints_worked_for() {
    use super::activity_fold::{AutoTrigger, SegmentLevel};
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    for i in 0..4 {
        model.entries.extend(activity_turn(
            &format!("u{i}"),
            &format!("t{i}"),
            &format!("f{i}.rs"),
            &format!("a{i}"),
        ));
    }
    root.apply_ui_model(&model);
    root.activity_mut()
        .auto_degrade(&model.entries, AutoTrigger::Rebuild, false);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Worked for"),
        "ended turns must paint envelope: {plain}"
    );
    assert_eq!(root.activity().level_of("seg-0"), SegmentLevel::L3);
    assert_eq!(root.activity().level_of("seg-9"), SegmentLevel::L3);
}

#[test]
fn activity_fold_att33_live_planning_and_open_cluster_updates() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    root.apply_ui_model(&model);
    let empty = strip_ansi(&root.render(100).join("\n"));
    assert!(
        !empty.contains("Planning next moves"),
        "busy fixed zone is status, not Planning: {empty}"
    );
    assert!(
        !empty.contains("Worked for"),
        "live window must not wrap current turn: {empty}"
    );

    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "sealed".into(),
        name: "read".into(),
        args_preview: "old.rs".into(),
        args_full: String::new(),
        tool_path: Some("old.rs".into()),
        write_content: None,
        display_diff: None,
        output: "ok".into(),
        is_error: false,
        done: true,
    });
    model
        .entries
        .push(super::bridge::UiEntry::Assistant { text: "mid".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "open1".into(),
        name: "edit".into(),
        args_preview: "a.rs".into(),
        args_full: String::new(),
        tool_path: Some("a.rs".into()),
        write_content: None,
        display_diff: Some("+a\n-b\n".into()),
        output: String::new(),
        is_error: false,
        done: true,
    });
    root.apply_ui_model(&model);
    let before = strip_ansi(&root.render(100).join("\n"));
    assert!(
        !before.contains("Planning next moves"),
        "open cluster still unsealed → no Planning placeholder: {before}"
    );
    assert!(
        before.contains("Explored") || before.contains("Editing"),
        "cluster headers present: {before}"
    );
    let frozen = before
        .lines()
        .find(|l| l.contains("Explored"))
        .unwrap_or("")
        .to_string();

    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "open2".into(),
        name: "edit".into(),
        args_preview: "b.rs".into(),
        args_full: String::new(),
        tool_path: Some("b.rs".into()),
        write_content: None,
        display_diff: Some("+x\n".into()),
        output: String::new(),
        is_error: false,
        done: true,
    });
    root.apply_ui_model(&model);
    let after = strip_ansi(&root.render(100).join("\n"));
    let frozen_after = after
        .lines()
        .find(|l| l.contains("Explored"))
        .unwrap_or("")
        .to_string();
    assert_eq!(
        frozen, frozen_after,
        "sealed -3 header must not change when open cluster updates"
    );
    assert!(
        after.contains("Editing 2 files") || after.contains("+2") || after.contains("+1"),
        "open cluster -2 must update counts: {after}"
    );
}

#[test]
fn activity_fold_att33_ask_waiting_stays_clickable() {
    use super::bridge::AskPhase;
    use super::widgets::FoldTarget;

    let mut session = HostSession::new_product_ui(TestTerminal::new(100, 32));
    let root = session.ui_root().expect("product ui").clone();
    {
        let mut model = session.ui_model().clone();
        model.phase = UiPhase::Busy;
        model
            .entries
            .push(super::bridge::UiEntry::User { text: "u".into() });
        model.entries.push(super::bridge::UiEntry::Ask {
            id: "ask-live".into(),
            summary: "Ask · choose".into(),
            detail_lines: vec!["ask-live-detail".into()],
            phase: AskPhase::Waiting,
            expanded: true,
        });
        *session.ui_model_mut() = model;
        session.sync_ui_root_from_model();
    }
    session.step(HostEvent::Tick).unwrap();
    session.tui.request_render(true);
    session.step_paint_only().unwrap();

    let plain = strip_ansi(&root.borrow_mut().render(100).join("\n"));
    assert!(
        plain.contains("Asking questions"),
        "Ask waiting must label the live tail: {plain}"
    );
    click_fold_header(
        &mut session,
        &root,
        &FoldTarget::Ask("ask-live".into()),
        "Ask · choose",
    );
    assert!(
        !root.borrow().fold().tools_effective("ask-live"),
        "Ask Waiting triangle must remain interactive"
    );
}

#[test]
fn activity_fold_att33_cluster_click_expands_open_cluster() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "sealed-tool".into(),
        name: "read".into(),
        args_preview: "z.rs".into(),
        args_full: String::new(),
        tool_path: Some("z.rs".into()),
        write_content: None,
        display_diff: None,
        output: "ok".into(),
        is_error: false,
        done: true,
    });
    root.apply_ui_model(&model);
    let _ = root.render(100);
    assert!(
        !root
            .fold_hits()
            .regions
            .iter()
            .any(|r| matches!(&r.target, FoldTarget::Tool(id) if id == "sealed-tool")),
        "live cluster kids hidden until cluster triangle click"
    );
    assert!(
        root.fold_hits()
            .regions
            .iter()
            .any(|reg| matches!(reg.target, FoldTarget::Cluster(_))),
        "Exploring cluster header must register a fold triangle"
    );
    root.toggle_fold_target(FoldTarget::Cluster("seg-0:c0".into()));
    let _ = root.render(100);
    assert!(
        root.fold_hits()
            .regions
            .iter()
            .any(|r| matches!(&r.target, FoldTarget::Tool(id) if id == "sealed-tool")),
        "cluster triangle must reveal sealed kids"
    );
}

#[test]
fn activity_fold_att33_live_window_tape_reproduces_stream() {
    use super::activity_fold::{replay_live_window, strip_ansi_live_window};
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    let report = replay_live_window(&mut model, |m| {
        root.apply_ui_model(m);
        strip_ansi_live_window(&root.render(100).join("\n"))
    });
    assert!(
        report.ok,
        "live-window tape failed:\n{}",
        report.lines.join("\n")
    );
}

#[test]
fn activity_fold_default_hides_cluster_kids_and_uses_edited() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "e1".into(),
        name: "edit".into(),
        args_preview: "a.rs".into(),
        args_full: String::new(),
        tool_path: Some("a.rs".into()),
        write_content: None,
        display_diff: None,
        output: "ok-a".into(),
        is_error: false,
        done: true,
    });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "e2".into(),
        name: "edit".into(),
        args_preview: "b.rs".into(),
        args_full: String::new(),
        tool_path: Some("b.rs".into()),
        write_content: None,
        display_diff: None,
        output: "ok-b".into(),
        is_error: false,
        done: true,
    });
    model.entries.push(super::bridge::UiEntry::Assistant {
        text: "done".into(),
    });
    root.apply_ui_model(&model);
    let collapsed = strip_ansi(&root.render(100).join("\n"));
    assert!(
        collapsed.contains("Edited 2 files"),
        "sealed edit cluster must say Edited: {collapsed}"
    );
    assert!(
        !collapsed.contains("Worked for"),
        "default L0 keep-window must not paint envelope: {collapsed}"
    );
    assert!(
        !collapsed.contains("Explored 2 files"),
        "must not label an edit cluster Explored: {collapsed}"
    );
    assert!(
        !collapsed.contains("ok-a") && !collapsed.contains("a.rs"),
        "default cluster kids stay hidden: {collapsed}"
    );

    root.toggle_fold_target(FoldTarget::Cluster("seg-0:c0".into()));
    let expanded = strip_ansi(&root.render(100).join("\n"));
    assert!(
        expanded.contains("a.rs") && expanded.contains("b.rs"),
        "opening the cluster reveals same-column tool rows: {expanded}"
    );
    assert!(
        !expanded.contains("Worked for"),
        "opening a keep-window cluster must not invent Worked for: {expanded}"
    );
    assert_eq!(
        root.activity().level_of("seg-0"),
        super::activity_fold::SegmentLevel::L0
    );
}

#[test]
fn activity_fold_thinking_only_is_thought_not_explored() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "hi".into() });
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: "th".into(),
        text: "consider".into(),
        elapsed_secs: None,
    });
    model.entries.push(super::bridge::UiEntry::Assistant {
        text: "hello".into(),
    });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(plain.contains("Thought"), "thinking-only header: {plain}");
    assert!(
        !plain.contains("Explored"),
        "must not invent Explored: {plain}"
    );
    assert!(
        plain
            .lines()
            .any(|l| l.contains("Thought") && l.contains("consider")),
        "folded Thought header must preview the latest line: {plain}"
    );
    assert!(
        !plain.lines().any(|l| l.trim() == "consider"),
        "Thought cluster kids stay folded by default: {plain}"
    );
    assert!(
        !plain
            .lines()
            .any(|l| l.contains("thinking") && l.contains("Ctrl+T")),
        "must not paint a second thinking L1 header: {plain}"
    );

    root.toggle_fold_target(super::widgets::FoldTarget::Cluster("seg-0:c0".into()));
    let opened = strip_ansi(&root.render(100).join("\n"));
    assert!(
        opened.contains("consider"),
        "opening Thought reveals the body: {opened}"
    );
    assert!(
        !opened
            .lines()
            .any(|l| l.contains("thinking") && l.contains("Ctrl+T")),
        "expanded Thought still has no thinking L1 header: {opened}"
    );
}

#[test]
fn activity_fold_thought_sub_second_is_approx() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "hi".into() });
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: "th".into(),
        text: "consider".into(),
        elapsed_secs: Some(0),
    });
    model.entries.push(super::bridge::UiEntry::Assistant {
        text: "hello".into(),
    });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Thought <1s"),
        "sub-second thought must show <1s: {plain}"
    );
}

#[test]
fn activity_fold_thought_only_cluster_shows_frozen_duration() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "hi".into() });
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: "th".into(),
        text: "consider".into(),
        elapsed_secs: Some(17),
    });
    model.entries.push(super::bridge::UiEntry::Assistant {
        text: "hello".into(),
    });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Thought 17s"),
        "thought-only cluster MUST show frozen duration: {plain}"
    );
    assert!(
        !plain
            .lines()
            .any(|l| l.contains("Thought 17s") && l.contains("Ctrl+T")),
        "thought-only cluster MUST NOT paint L1 Ctrl+T: {plain}"
    );
}

#[test]
fn activity_fold_sealed_thought_stays_when_later_thinking_streams() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "hi".into() });
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: "th-old".into(),
        text: "first burst".into(),
        elapsed_secs: Some(17),
    });
    model
        .entries
        .push(super::bridge::UiEntry::Assistant { text: "mid".into() });
    apply_xy_event(&mut model, &XyEvent::ThinkingDelta("second burst".into()));
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Thought 17s"),
        "sealed Thought MUST NOT flip back to Thinking: {plain}"
    );
    assert!(
        plain.contains("Thinking"),
        "live burst MUST still be Thinking: {plain}"
    );
}

#[test]
fn activity_fold_thinking_text_without_id_does_not_flip_headers() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "hi".into() });
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: "th-old".into(),
        text: "first burst".into(),
        elapsed_secs: Some(17),
    });
    model
        .entries
        .push(super::bridge::UiEntry::Assistant { text: "mid".into() });
    model.streaming_thinking = "orphan buffer".into();
    assert!(model.streaming_think_id.is_none());
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Thought 17s"),
        "buffer without live id MUST NOT flip sealed Thought: {plain}"
    );
    let thinking_headers = plain
        .lines()
        .filter(|l| l.contains("Thinking") && !l.contains("Thought"))
        .count();
    assert_eq!(
        thinking_headers, 0,
        "orphan streaming_thinking MUST NOT paint a Thinking header: {plain}"
    );
}

#[test]
fn activity_fold_todo_tools_are_used_not_thought_cluster() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "t-list".into(),
        name: "todo_rewrite".into(),
        args_preview: String::new(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: r#"{"items":[]}"#.into(),
        is_error: false,
        done: true,
    });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "t-up".into(),
        name: "todo_update".into(),
        args_preview: String::new(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: r#"{"items":[]}"#.into(),
        is_error: false,
        done: true,
    });
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: "th".into(),
        text: "Good progress. Now I need to use ask".into(),
        elapsed_secs: Some(4),
    });
    model.entries.push(super::bridge::UiEntry::Assistant {
        text: "继续，用 `ask` 问用户一个选择".into(),
    });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Used 2 tools"),
        "two distinct todo_* calls MUST count as Used 2 tools: {plain}"
    );
    assert!(
        !plain
            .lines()
            .any(|l| l.contains("Thought") && l.contains("Alt+Shift+E")),
        "MUST NOT use Thought as the aggregate cluster header: {plain}"
    );
    root.toggle_fold_target(super::widgets::FoldTarget::Cluster("seg-0:c0".into()));
    let opened = strip_ansi(&root.render(100).join("\n"));
    assert!(
        opened.contains("Thought 4s") && !opened.contains("(Ctrl+T)"),
        "L1 thinking kid MUST keep frozen duration: {opened}"
    );
}

#[test]
fn activity_fold_repeated_unknown_tools_count_calls() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    for i in 0..4 {
        model.entries.push(super::bridge::UiEntry::Tool {
            timeout_secs: None,
            id: format!("t-{i}"),
            name: "todo_update".into(),
            args_preview: String::new(),
            args_full: String::new(),
            tool_path: None,
            write_content: None,
            display_diff: None,
            output: "{}".into(),
            is_error: false,
            done: true,
        });
    }
    model.entries.push(super::bridge::UiEntry::Thinking {
        id: "th".into(),
        text: "done".into(),
        elapsed_secs: Some(10),
    });
    model
        .entries
        .push(super::bridge::UiEntry::Assistant { text: "ok".into() });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Used 4 tools"),
        "four todo_update calls MUST be Used 4 tools, not unique-name 1 or checklist+name 2: {plain}"
    );
    assert!(
        !plain.contains("Used 2 tools"),
        "checklist row MUST NOT inflate Used N: {plain}"
    );
}

#[test]
fn activity_fold_compaction_only_has_no_explored_header() {
    use super::activity_fold::SegmentLevel;
    use super::bridge::CompactionBlockStatus;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.entries.push(super::bridge::UiEntry::User {
        text: "cool 总结下".into(),
    });
    model.entries.push(super::bridge::UiEntry::Compaction {
        id: "compaction-test".into(),
        status: CompactionBlockStatus::Complete,
        summary: "sum".into(),
        tokens_before: 101_494,
        detail: None,

        tokens_after: None,
    });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        !plain.contains("Explored"),
        "compaction-only must not invent Explored: {plain}"
    );
    assert!(
        plain.contains("101") || plain.contains("compaction") || plain.contains("Compacted"),
        "compaction block must still paint: {plain}"
    );
}

#[test]
fn activity_fold_live_write_placeholder_is_editing_not_dots() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "w1".into(),
        name: "write".into(),
        args_preview: "...".into(),
        args_full: String::new(),
        tool_path: None,
        write_content: Some("fn demo() {}".into()),
        display_diff: None,
        output: String::new(),
        is_error: false,
        done: false,
    });
    root.apply_ui_model(&model);
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Editing"),
        "inflight write must still say Editing: {plain}"
    );
    assert!(
        !plain.contains("Editing ...") && !plain.contains("Editing…"),
        "must not treat path placeholder as a filename: {plain}"
    );
    assert!(
        !plain.contains("fn demo"),
        "streaming write body stays folded by default: {plain}"
    );
    assert!(
        !plain.contains("Planning next moves"),
        "MUST NOT paint Planning placeholder: {plain}"
    );
    assert!(
        root.fold_hits()
            .regions
            .iter()
            .any(|r| matches!(r.target, FoldTarget::Cluster(_))),
        "Editing cluster header must register a fold triangle: {:?}",
        root.fold_hits().regions
    );

    root.toggle_fold_target(FoldTarget::Cluster("seg-0:c0".into()));
    let opened = strip_ansi(&root.render(100).join("\n"));
    assert!(
        opened.contains("fn demo") && opened.contains("Write"),
        "opening the cluster reveals the streaming write: {opened}"
    );

    if let super::bridge::UiEntry::Tool { done, .. } = &mut model.entries[1] {
        *done = true;
    }
    root.apply_ui_model(&model);
    let after_end = strip_ansi(&root.render(100).join("\n"));
    assert!(
        after_end.contains("fn demo") && after_end.contains("Write"),
        "ToolEnd on an opened cluster must not auto-collapse kids: {after_end}"
    );
}

#[test]
fn activity_fold_live_thinking_stream_merges_into_thought() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    apply_xy_event(
        &mut model,
        &XyEvent::ThinkingDelta("consider next edit".into()),
    );
    model
        .thought_clock
        .pin_start_at(std::time::Instant::now() - std::time::Duration::from_secs(17));
    root.apply_ui_model(&model);
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Thinking"),
        "stream must be a Thinking bar: {plain}"
    );
    assert!(
        !plain.contains("Thought"),
        "MUST NOT freeze Thought duration while still streaming: {plain}"
    );
    assert!(
        plain.contains("consider next edit"),
        "live thinking body must be visible while streaming: {plain}"
    );
    assert!(
        !plain
            .lines()
            .any(|l| l.contains("thinking") && l.contains("Ctrl+T")),
        "must not show a second thinking L1 header: {plain}"
    );
    assert!(
        !plain.contains("Planning next moves"),
        "MUST NOT paint Planning placeholder: {plain}"
    );

    assert!(
        root.fold_hits().regions.iter().any(|r| matches!(
            &r.target,
            FoldTarget::Thinking(id) if id.as_str() == super::bridge::STREAMING_THINK_ID
        )),
        "live thought-only header must register Thinking fold: {:?}",
        root.fold_hits().regions
    );

    root.toggle_fold_target(FoldTarget::Thinking(
        super::bridge::STREAMING_THINK_ID.into(),
    ));
    let folded = strip_ansi(&root.render(100).join("\n"));
    assert!(
        folded.contains("Thinking") && !folded.contains("Thought"),
        "collapsed stream is still Thinking: {folded}"
    );
    assert!(
        folded.contains("consider next edit"),
        "collapsed stream keeps the latest line: {folded}"
    );

    apply_xy_event(&mut model, &XyEvent::ThinkingDelta(" plus more".into()));
    root.apply_ui_model(&model);
    let still = strip_ansi(&root.render(100).join("\n"));
    assert!(
        still.contains("plus more"),
        "collapsed stream shows the updated latest line: {still}"
    );

    root.toggle_fold_target(FoldTarget::Thinking(
        super::bridge::STREAMING_THINK_ID.into(),
    ));
    let opened = strip_ansi(&root.render(100).join("\n"));
    assert!(
        opened.contains("consider next edit") && opened.contains("plus more"),
        "re-expand shows the full buffer: {opened}"
    );

    let expect_dur = model
        .thought_clock
        .started_at()
        .expect("stream must stamp start")
        .elapsed()
        .as_secs();
    apply_xy_event(
        &mut model,
        &XyEvent::AgentEnd {
            reason: None,
            messages: vec![],
        },
    );
    root.apply_ui_model(&model);
    let flushed = strip_ansi(&root.render(100).join("\n"));
    let expect = format!("Thought {expect_dur}s");
    assert!(
        flushed.contains(&expect),
        "after stream end the bar MUST become {expect}: {flushed}"
    );
    assert!(
        !flushed.contains("Thinking"),
        "flushed thought-only cluster MUST NOT keep Thinking: {flushed}"
    );
    assert!(
        flushed.contains("consider next edit") && flushed.contains("plus more"),
        "explicit expand survives flush: {flushed}"
    );
}

#[test]
fn activity_fold_live_thinking_stream_keeps_own_bar_in_tool_cluster() {
    use super::layout::UiRoot;
    use super::widgets::FoldTarget;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "b1".into(),
        name: "bash".into(),
        args_preview: "ls".into(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: "file.rs\n".into(),
        is_error: false,
        done: true,
    });
    apply_xy_event(
        &mut model,
        &XyEvent::ThinkingDelta("command done, now weigh results".into()),
    );
    root.apply_ui_model(&model);

    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Running 1 command"),
        "open tool cluster keeps the progressive header: {plain}"
    );
    assert!(
        plain.contains("weigh results"),
        "live thinking body must stay visible even in a collapsed tool cluster: {plain}"
    );

    root.toggle_fold_target(FoldTarget::Cluster("seg-0:c0".into()));
    let opened = strip_ansi(&root.render(100).join("\n"));
    assert!(
        opened
            .lines()
            .any(|l| l.contains("Thinking") && !l.contains('(')),
        "mixed-cluster stream paints its own L1 Thinking bar below the tool block: {opened}"
    );
    assert!(
        opened.contains("weigh results"),
        "live thinking body stays visible after opening the cluster: {opened}"
    );
    assert!(
        root.fold_hits().regions.iter().any(|r| matches!(
            &r.target,
            FoldTarget::Thinking(id) if id.as_str() == super::bridge::STREAMING_THINK_ID
        )),
        "Thinking bar registers its own fold triangle: {:?}",
        root.fold_hits().regions
    );

    root.toggle_fold_target(FoldTarget::Thinking(
        super::bridge::STREAMING_THINK_ID.into(),
    ));
    let folded = strip_ansi(&root.render(100).join("\n"));
    assert!(
        folded
            .lines()
            .any(|l| l.contains("Thinking") && l.contains("weigh results")),
        "folded Thinking bar keeps the latest-line preview: {folded}"
    );
    assert!(
        !folded
            .lines()
            .any(|l| l.trim() == "command done, now weigh results"),
        "clicking the Thinking bar hides the stream body: {folded}"
    );
    assert!(
        folded.contains("Running 1 command"),
        "cluster header keeps the real activity wording: {folded}"
    );
    assert!(
        folded
            .lines()
            .any(|l| l.contains("Thinking") && !l.contains('(')),
        "collapsed live thinking keeps its L1 bar: {folded}"
    );

    apply_xy_event(
        &mut model,
        &XyEvent::AgentEnd {
            reason: None,
            messages: vec![],
        },
    );
    root.apply_ui_model(&model);
    let flushed = strip_ansi(&root.render(100).join("\n"));
    assert!(
        flushed.contains("Ran 1 command") && flushed.contains("Thought"),
        "flushed burst seals into Ran header + Thought L1 row: {flushed}"
    );
    assert!(
        !flushed.contains("Thinking"),
        "flushed burst MUST NOT keep the live Thinking label: {flushed}"
    );
}

#[test]
fn activity_fold_text_delta_seals_thought_without_waiting_for_body() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    apply_xy_event(
        &mut model,
        &XyEvent::ThinkingDelta("consider next edit".into()),
    );
    let start = std::time::Instant::now() - std::time::Duration::from_secs(2);
    model.thought_clock.pin_start_at(start);
    model
        .thought_clock
        .stamp_end_at(start + std::time::Duration::from_secs(2));
    apply_xy_event(&mut model, &XyEvent::TextDelta("answer".into()));
    root.apply_ui_model(&model);
    let mid = strip_ansi(&root.render(100).join("\n"));
    assert!(
        mid.contains("Thought 2s"),
        "first TextDelta MUST freeze Thought at thinking-channel end: {mid}"
    );
    assert!(
        !mid.contains("Thinking"),
        "body stream MUST NOT keep the Thinking label: {mid}"
    );

    apply_xy_event(&mut model, &XyEvent::TextDelta(" continues".into()));
    apply_xy_event(
        &mut model,
        &XyEvent::AgentEnd {
            reason: None,
            messages: vec![],
        },
    );
    root.apply_ui_model(&model);
    let done = strip_ansi(&root.render(100).join("\n"));
    assert!(
        done.contains("Thought 2s"),
        "body / AgentEnd MUST NOT inflate thought wall-clock: {done}"
    );
}

#[test]
fn activity_fold_mcp_cluster_is_used() {
    use super::activity_fold::SegmentLevel;
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "mcp1".into(),
        name: "mcp__lspz__get_symbols".into(),
        args_preview: String::new(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: "ok".into(),
        is_error: false,
        done: true,
    });
    model
        .entries
        .push(super::bridge::UiEntry::Assistant { text: "a".into() });
    root.apply_ui_model(&model);
    root.activity_mut().force_level("seg-0", SegmentLevel::L2);
    root.touch_activity();
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(plain.contains("Used get_symbols"), "MCP header: {plain}");
    assert!(
        !plain.contains("Explored"),
        "MCP must not be Explored: {plain}"
    );
}

#[test]
fn activity_fold_live_ask_close_idles_and_drops_asking() {
    use super::activity_fold::{
        LIVE_ASK_CLOSE_TEXT, live_ask_close_events, replay_live_window, strip_ansi_live_window,
    };
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    let report = replay_live_window(&mut model, |m| {
        root.apply_ui_model(m);
        strip_ansi_live_window(&root.render(100).join("\n"))
    });
    assert!(report.ok, "tape must pass before close-out");
    for ev in live_ask_close_events(
        r#"{"status":"answered","answers":[{"id":"next","values":["continue"],"labels":["Continue"],"was_custom":false}]}"#,
    ) {
        apply_xy_event(&mut model, &ev);
    }
    root.apply_ui_model(&model);
    root.apply_activity_after_turn_end();
    let plain = strip_ansi_live_window(&root.render(100).join("\n"));
    assert_eq!(model.phase, UiPhase::Idle);
    assert!(
        !plain.contains("Asking questions"),
        "live tail must leave Ask waiting: {plain}"
    );
    assert!(
        plain.contains(LIVE_ASK_CLOSE_TEXT),
        "closing assistant body missing: {plain}"
    );
    assert!(
        plain.contains("Edited 2 files") || plain.contains("Explored old.rs"),
        "ended turn keeps cluster heads: {plain}"
    );
    assert!(
        !plain.contains("等待回答"),
        "Ask must not stay waiting: {plain}"
    );
    assert!(
        !plain.contains("Worked for"),
        "just-ended live turn must stay live-window (no envelope): {plain}"
    );

    root.toggle_fold_target(super::widgets::FoldTarget::Cluster("seg-0:c1".into()));
    let opened = strip_ansi_live_window(&root.render(100).join("\n"));
    assert!(
        opened.contains("a.rs") || opened.contains("Edit"),
        "cluster must actually open: {opened}"
    );
    assert!(
        !opened.contains("Worked for"),
        "opening a cluster on the live turn must not invent Worked for: {opened}"
    );
}

#[test]
fn activity_fold_live_thinking_visible_in_open_tool_cluster() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    model.entries.push(super::bridge::UiEntry::Tool {
        timeout_secs: None,
        id: "t1".into(),
        name: "bash".into(),
        args_preview: "ls".into(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: "file.rs\n".into(),
        is_error: false,
        done: true,
    });
    apply_xy_event(
        &mut model,
        &XyEvent::ThinkingDelta("live thought body".into()),
    );
    root.apply_ui_model(&model);
    let plain = strip_ansi(&root.render(100).join("\n"));
    assert!(
        plain.contains("Thinking"),
        "live thinking header must appear inside an open tool cluster: {plain}"
    );
    assert!(
        plain.contains("live thought body"),
        "live thinking body must be visible while streaming: {plain}"
    );

    assert!(
        root.expand_nearest_activity(),
        "Alt+Shift+E must still expand the live thinking cluster"
    );
    let opened = strip_ansi(&root.render(100).join("\n"));
    assert!(
        opened.contains("live thought body"),
        "live thinking body stays visible after opening the cluster: {opened}"
    );
}

#[test]
fn activity_fold_live_thinking_folds_after_channel_end() {
    use super::layout::UiRoot;

    let mut root = UiRoot::new();
    let mut model = UiModel::new();
    model.phase = UiPhase::Busy;
    model
        .entries
        .push(super::bridge::UiEntry::User { text: "u".into() });
    apply_xy_event(
        &mut model,
        &XyEvent::ThinkingDelta("live thought body".into()),
    );
    root.apply_ui_model(&model);
    let streaming = strip_ansi(&root.render(100).join("\n"));
    assert!(
        streaming.contains("live thought body"),
        "live body visible before channel end: {streaming}"
    );

    apply_xy_event(&mut model, &XyEvent::TextDelta("answer".into()));
    root.apply_ui_model(&model);
    let settled = strip_ansi(&root.render(100).join("\n"));
    assert!(
        settled.contains("Thought"),
        "settled thinking must switch to Thought: {settled}"
    );
    assert!(
        settled
            .lines()
            .any(|l| l.contains("Thought") && l.contains("live thought body")),
        "folded Thought header must preview the latest line: {settled}"
    );
    assert!(
        !settled.lines().any(|l| l.trim() == "live thought body"),
        "settled thinking body folds by default: {settled}"
    );
}

// ==== Scene & fixed-zone ops ==== ~keep
#[test]
fn scene_dump_thinking_plus_todo_is_used_not_thought() {
    use super::activity_fold::scene::SceneBuilder;
    use super::activity_fold::{count_cluster, partition_segments};

    let mut b = SceneBuilder::begin();
    b.thinking("plan todos");
    b.tool_start("td1", "todo_update", "");
    b.todo_result(
        "td1",
        "todo_update",
        r#"{"items":[{"id":"1","content":"a","status":"completed"}]}"#,
    );
    b.tool_start("td2", "todo_rewrite", "");
    b.todo_result(
        "td2",
        "todo_rewrite",
        r#"{"items":[{"id":"1","content":"a","status":"completed"}]}"#,
    );
    let entries = b.entries().to_vec();

    let (plain, dump) = b.render(100);
    let text = dump.to_text();
    let l2_used: Vec<_> = dump
        .rows_with_chord("L2 cluster")
        .filter(|r| r.cluster_head.contains("Used"))
        .collect();
    assert!(
        l2_used.iter().any(|r| r.cluster_head.contains("2 tools")),
        "L2 cluster head must be Used 2 tools (lesson 1); dump:\n{text}\nframe:\n{plain}"
    );
    assert!(
        !dump
            .rows_with_chord("L2 cluster")
            .any(|r| r.cluster_head.contains("Thought")),
        "thinking + todo_* must not be Thought (lesson 1); dump:\n{text}\nframe:\n{plain}"
    );
    let segs = partition_segments(&entries);
    let counts = count_cluster(&entries, &segs[0].clusters[0]);
    assert_eq!(counts.used_calls, 2, "two todo_* invocations");
    assert!(
        !counts.is_thought_only(),
        "thinking is a kid, not the header"
    );
}

#[test]
fn scene_dump_four_same_unknown_tools_count_invocations() {
    use super::activity_fold::scene::SceneBuilder;
    use super::activity_fold::{count_cluster, partition_segments};

    let mut b = SceneBuilder::begin();
    b.thinking("plan calls");
    for i in 0..4 {
        b.tool_start(&format!("u{i}"), "todo_update", "");
        b.tool_end(&format!("u{i}"), "todo_update");
    }
    let entries = b.entries().to_vec();

    let (plain, dump) = b.render(100);
    let text = dump.to_text();
    let l2_used: Vec<_> = dump
        .rows_with_chord("L2 cluster")
        .filter(|r| r.cluster_head.contains("Used"))
        .collect();
    assert!(
        l2_used.iter().any(|r| r.cluster_head.contains("4 tools")),
        "L2 cluster head must be Used 4 tools (lesson 2); dump:\n{text}\nframe:\n{plain}"
    );
    assert!(
        !l2_used.iter().any(|r| r.cluster_head.contains("1 tool")),
        "must not collapse by unique name; dump:\n{text}"
    );
    let segs = partition_segments(&entries);
    let counts = count_cluster(&entries, &segs[0].clusters[0]);
    assert_eq!(counts.used_calls, 4, "invocations, not unique names");
    assert_eq!(counts.used_names.as_slice(), ["todo_update"]);
}

#[test]
fn scene_thinking_flushed_uses_product_flush() {
    use super::activity_fold::scene::SceneBuilder;
    use super::bridge::UiEntry;

    let mut b = SceneBuilder::begin();
    b.thinking_flushed("first burst", 1);
    assert!(
        b.live_think_idle(),
        "flush must clear live think id and buffer"
    );
    match b.entries().last() {
        Some(UiEntry::Thinking {
            text,
            elapsed_secs: Some(1),
            ..
        }) if text == "first burst" => {}
        other => panic!("expected flushed Thinking 1s, got {other:?}"),
    }
}

#[test]
fn scene_live_xy_steps_host_session() {
    use super::activity_fold::scene::SceneBuilder;
    use super::activity_fold::strip_ansi_live_window;

    let mut b = SceneBuilder::begin();
    b.thinking("plan");
    b.tool_start("r1", "read", "a.rs");
    b.tool_end("r1", "read");

    let mut session = HostSession::new_product_ui(TestTerminal::new(100, 32));
    session.on_turn_started("scene");
    for ev in b.live_events() {
        session.step(HostEvent::Xy(Box::new(ev.clone()))).unwrap();
    }
    session.step(HostEvent::Tick).unwrap();
    session.render_now().unwrap();
    let joined = strip_ansi_live_window(&session.tui.terminal.frames().concat());
    assert!(
        joined.contains("Explor") || joined.contains("a.rs") || joined.contains("read"),
        "LiveXy HostSession::step must paint explore/read; got:\n{joined}"
    );
}

#[test]
fn fixed_zone_op_toast_is_not_scroll_notice() {
    use super::bridge::UiEntry;
    use crate::debug_fixtures::FixedZoneOp;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_fixed_zone_op(FixedZoneOp::Toast);
    let body = session
        .ui_root()
        .expect("product ui root")
        .borrow()
        .toast_notice_body()
        .unwrap_or("")
        .to_string();
    assert!(
        body.contains("toast"),
        "expected toast notice body; got {body:?}"
    );
    assert!(
        !session
            .ui_model()
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::ScrollNotice { .. })),
        "toast notice must not be a ScrollNotice"
    );
}

#[test]
fn fixed_zone_op_slot_models_mounts_picker() {
    use super::layout::EditorSlotKind;
    use crate::debug_fixtures::FixedZoneOp;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_fixed_zone_op(FixedZoneOp::SlotModels);
    assert_eq!(
        session.ui_root().expect("product ui root").borrow().slot(),
        EditorSlotKind::Models
    );
}

#[test]
fn fixed_zone_op_next_turn_cue_is_not_scroll_notice() {
    use super::bridge::UiEntry;
    use crate::debug_fixtures::FixedZoneOp;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_fixed_zone_op(FixedZoneOp::NextTurnCue);
    let cue = session
        .ui_root()
        .expect("product ui root")
        .borrow()
        .status_next_turn_cue_for_test();
    assert_eq!(cue.as_deref(), Some("Next turn: preview"));
    assert!(
        !session
            .ui_model()
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::ScrollNotice { .. })),
        "next-turn cue must not be a ScrollNotice"
    );
}

#[test]
fn fixed_zone_op_slot_choice_and_tree_mount() {
    use super::layout::EditorSlotKind;
    use crate::debug_fixtures::FixedZoneOp;

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.apply_fixed_zone_op(FixedZoneOp::SlotChoice);
    assert_eq!(
        session.ui_root().expect("product ui root").borrow().slot(),
        EditorSlotKind::Choice
    );
    session.apply_fixed_zone_op(FixedZoneOp::SlotTree);
    assert_eq!(
        session.ui_root().expect("product ui root").borrow().slot(),
        EditorSlotKind::Tree
    );
}

#[test]
fn scene_dump_sealed_thought_stays_thought_under_new_stream() {
    use super::activity_fold::scene::SceneBuilder;
    use super::activity_fold::{count_cluster, partition_segments};

    let mut b = SceneBuilder::begin();
    b.thinking_flushed("first burst", 1);
    b.assistant("mid");
    b.message_end();
    let entries = b.entries().to_vec();

    let segs = partition_segments(&entries);
    let sealed = &segs[0].clusters[0];
    assert!(
        sealed.seal_assistant_idx.is_some(),
        "cluster must be sealed by the assistant body"
    );
    let counts = count_cluster(&entries, sealed);
    assert!(counts.is_thought_only(), "sealed cluster is thought-only");

    b.live_thinking("second burst");
    let (plain, dump) = b.render(100);
    let text = dump.to_text();
    assert!(
        dump.rows_with_chord("L2 cluster")
            .any(|r| r.cluster_head.contains("Thought 1s")),
        "sealed cluster head must stay Thought 1s (lesson 3); dump:\n{text}\nframe:\n{plain}"
    );
    assert!(
        dump.rows_with_chord("L2 cluster")
            .any(|r| r.cluster_head == "Thinking"),
        "new stream must paint its own Thinking head; dump:\n{text}\nframe:\n{plain}"
    );
    assert!(
        plain.contains("Thought 1s") && plain.contains("Thinking"),
        "frame band: sealed Thought row and live Thinking row coexist; frame:\n{plain}"
    );
}

#[test]
fn scene_dump_covers_product_render_scrollback() {
    use super::activity_fold::scene::SceneBuilder;
    use super::activity_fold::{ActivityFoldState, SemanticDump, strip_ansi_live_window};
    use super::layout::LayoutTheme;
    use super::widgets::{
        FoldHitTable, GlyphSet, ScrollbackFold, ScrollbackPaintCache, render_scrollback,
    };

    let mut b = SceneBuilder::begin();
    b.thinking("plan");
    b.tool_start("r1", "read", "a.rs");
    b.tool_end("r1", "read");
    b.assistant("done");
    b.message_end();
    let entries = b.entries().to_vec();

    let mut model = UiModel::new();
    model.entries = entries.clone();
    let mut activity = ActivityFoldState::default();
    let frame = render_scrollback(
        &model,
        GlyphSet::from_env(),
        LayoutTheme::product_dark(),
        &ScrollbackFold::default(),
        &mut activity,
        100,
        &mut ScrollbackPaintCache::default(),
        &mut FoldHitTable::default(),
    );
    let plain = strip_ansi_live_window(&frame.join("\n"));
    assert!(plain.contains("Explored 1 file"), "frame:\n{plain}");

    let dump = SemanticDump::from_product_frame(&plain, &entries);
    assert!(
        dump.rows_with_chord("L2 cluster")
            .any(|r| r.cluster_head.contains("Explored 1 file")),
        "dump must anchor the sealed read cluster; dump:\n{}",
        dump.to_text()
    );
}

// ==== Ask gateway, busy phase & host invariants ==== ~keep
#[tokio::test]
async fn harness_ask_gateway_submit_resolves_answered_payload() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let gw = std::sync::Arc::new(crate::AskHostGateway::new());
    session.set_ask_gateway(gw.clone());
    let root = session.ui_root().expect("product ui").clone();

    let tool = {
        use xylitol_plugin_sdk::ask::AskUserGateway;
        let gw = gw.clone();
        tokio::spawn(async move { gw.prompt(ask_args_fixture()).await })
    };
    tokio::task::yield_now().await;
    session.poll_ask_host();
    assert!(
        root.borrow().ask_choice_open(),
        "pending ask must mount the Choice slot"
    );

    session.step(HostEvent::Input(enter_event())).unwrap();
    session.poll_ask_host();
    assert!(
        !root.borrow().ask_choice_open(),
        "submit must close the Choice slot"
    );
    let result = tool
        .await
        .unwrap()
        .expect("answered ask is a success result");
    assert!(result.contains("\"status\":\"answered\""), "{result}");
    assert!(
        result.contains("go"),
        "answers carry the chosen value: {result}"
    );
}

#[tokio::test]
async fn harness_elicitation_form_accepts_typed_content() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let gw = std::sync::Arc::new(crate::AskHostGateway::new());
    session.set_ask_gateway(gw.clone());
    let root = session.ui_root().expect("product ui").clone();

    let schema = serde_json::json!({
        "type": "object",
        "properties": {"name": {"type": "string", "description": "Your name"}},
        "required": ["name"]
    });
    let tool = {
        use xylitol_plugin_sdk::ask::{AskArgs, AskUserGateway};
        let gw = gw.clone();
        tokio::spawn(async move {
            gw.prompt(AskArgs {
                questions: xylitol_plugin_sdk::mcp::elicitation_questions(
                    &schema,
                    "What is your name?",
                ),
            })
            .await
        })
    };
    tokio::task::yield_now().await;
    session.poll_ask_host();
    assert!(
        root.borrow().ask_choice_open(),
        "elicitation must mount the Choice form"
    );

    session.step(HostEvent::Input(enter_event())).unwrap();
    session.step(HostEvent::Input(enter_event())).unwrap();
    for ch in "Ada".chars() {
        session
            .step(HostEvent::Input(InputEvent::Key(
                crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Char(ch),
                    crossterm::event::KeyModifiers::NONE,
                ),
            )))
            .unwrap();
    }
    session.step(HostEvent::Input(enter_event())).unwrap();
    session.step(HostEvent::Input(enter_event())).unwrap();
    session.poll_ask_host();
    assert!(
        !root.borrow().ask_choice_open(),
        "accept must close the elicitation form"
    );
    let result = tool
        .await
        .unwrap()
        .expect("answered elicitation is a success result");
    assert!(result.contains("\"status\":\"answered\""), "{result}");
    assert!(
        result.contains("Ada"),
        "typed content must be returned: {result}"
    );
}

#[tokio::test]
async fn harness_ask_gateway_esc_resolves_skipped_success_payload() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let gw = std::sync::Arc::new(crate::AskHostGateway::new());
    session.set_ask_gateway(gw.clone());
    let root = session.ui_root().expect("product ui").clone();

    let tool = {
        use xylitol_plugin_sdk::ask::AskUserGateway;
        let gw = gw.clone();
        tokio::spawn(async move { gw.prompt(ask_args_fixture()).await })
    };
    tokio::task::yield_now().await;
    session.poll_ask_host();
    assert!(root.borrow().ask_choice_open());

    session.step(HostEvent::Input(esc_event())).unwrap();
    session.poll_ask_host();
    assert!(!root.borrow().ask_choice_open(), "skip must close the slot");
    let result = tool
        .await
        .unwrap()
        .expect("Esc skip MUST NOT surface as tool error");
    assert!(result.contains("\"status\":\"skipped\""), "{result}");
}

#[tokio::test]
async fn harness_ask_option_row_click_answers() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let gw = std::sync::Arc::new(crate::AskHostGateway::new());
    session.set_ask_gateway(gw.clone());
    let root = session.ui_root().expect("product ui").clone();

    let tool = {
        use xylitol_plugin_sdk::ask::AskUserGateway;
        let gw = gw.clone();
        tokio::spawn(async move { gw.prompt(ask_args_fixture()).await })
    };
    tokio::task::yield_now().await;
    session.poll_ask_host();
    session.render_now().expect("render");

    let top = root.borrow().slot_top_row_for_test().expect("slot top");
    let mut clicked = false;
    for row in top..top.saturating_add(24) {
        if root.borrow_mut().handle_slot_row_click_for_test(row as u16) {
            clicked = true;
            break;
        }
    }
    assert!(clicked, "ask option row must be clickable");
    session.poll_ask_host();
    assert!(
        !root.borrow().ask_choice_open(),
        "clicking a single-choice option must finish the ask"
    );
    let result = tool
        .await
        .unwrap()
        .expect("answered ask is a success result");
    assert!(result.contains("\"status\":\"answered\""), "{result}");
}

#[tokio::test]
async fn harness_ask_skip_chip_resolves_skipped_payload() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let gw = std::sync::Arc::new(crate::AskHostGateway::new());
    session.set_ask_gateway(gw.clone());
    let root = session.ui_root().expect("product ui").clone();

    let tool = {
        use xylitol_plugin_sdk::ask::AskUserGateway;
        let gw = gw.clone();
        tokio::spawn(async move { gw.prompt(ask_args_fixture()).await })
    };
    tokio::task::yield_now().await;
    session.poll_ask_host();
    session.render_now().expect("render");

    let lines: Vec<String> = session.tui.last_painted_lines().to_vec();
    let (row, col) = lines
        .iter()
        .enumerate()
        .find_map(|(idx, line)| {
            let plain = strip_ansi(line);
            plain
                .find("[跳过]")
                .map(|pos| (idx, xylitol_tui::visible_width(&plain[..pos])))
        })
        .expect("[跳过] chip painted");
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        session
            .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
                kind,
                column: col as u16,
                row: row as u16,
                modifiers: crossterm::event::KeyModifiers::NONE,
            })))
            .expect("mouse step");
    }
    session.poll_ask_host();
    assert!(
        !root.borrow().ask_choice_open(),
        "[跳过] chip must close the ask"
    );
    let result = tool
        .await
        .unwrap()
        .expect("skipped ask is a success result");
    assert!(result.contains("\"status\":\"skipped\""), "{result}");
}

#[tokio::test]
async fn harness_import_accept_chip_dispatches_import() {
    use super::harness::{ScriptedDriver, pump_host_driver};
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let mut driver = ScriptedDriver::new();
    let mut stream = None;
    session.mount_import_confirm("/tmp/session.jsonl");
    session.render_now().expect("render");

    let lines: Vec<String> = session.tui.last_painted_lines().to_vec();
    let (row, col) = lines
        .iter()
        .enumerate()
        .find_map(|(idx, line)| {
            let plain = strip_ansi(line);
            plain
                .find("[是]")
                .map(|pos| (idx, xylitol_tui::visible_width(&plain[..pos])))
        })
        .expect("[是] chip painted");
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        session
            .step(HostEvent::Input(InputEvent::Mouse(MouseEvent {
                kind,
                column: col as u16,
                row: row as u16,
                modifiers: crossterm::event::KeyModifiers::NONE,
            })))
            .expect("mouse step");
    }
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("import pump");
    assert_eq!(
        driver.import_jsonl_calls(),
        vec!["/tmp/session.jsonl".to_string()],
        "[是] chip must dispatch ImportJsonl"
    );
}

#[tokio::test]
async fn host_busy_reload_survives_bash_end() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.begin_reload();
    session.begin_bash_exec("sleep 1", false);
    session.end_bash_exec();
    assert!(session.reload_active(), "reload MUST stay active");
    assert_eq!(session.ui_model().phase, UiPhase::Busy);
    assert_eq!(session.ui_model().status.as_deref(), Some("Reloading"));
    session.end_reload();
    assert_eq!(session.ui_model().phase, UiPhase::Idle);
}

#[tokio::test]
async fn host_busy_abort_keeps_reload_phase() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.begin_reload();
    session.note_user_abort();
    assert!(session.reload_active(), "abort MUST NOT clear reload");
    assert_eq!(session.ui_model().phase, UiPhase::Busy);
    assert_eq!(session.ui_model().status.as_deref(), Some("Reloading"));
}

#[tokio::test]
async fn host_busy_reload_end_with_agent_run_stays_busy() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.begin_reload();
    session.on_turn_started("hello");
    session.end_reload();
    assert!(session.run_active());
    assert_eq!(session.ui_model().phase, UiPhase::Busy);
}

#[tokio::test]
async fn ask_gateway_queues_remote_in_order() {
    let gw = crate::AskHostGateway::new();
    gw.push_from_server("c1".into(), "ask", serde_json::json!({ "questions": [] }));
    gw.push_from_server("c2".into(), "ask", serde_json::json!({ "questions": [] }));
    gw.push_from_server("c3".into(), "ask", serde_json::json!({ "questions": [] }));
    let notices = gw.take_notices();
    assert_eq!(
        notices.len(),
        2,
        "each request beyond the first MUST notify: {notices:?}"
    );
    let first = gw.take_pending().expect("first pending");
    let second = gw.take_pending().expect("queued remote promoted");
    let third = gw
        .take_pending()
        .expect("third remote queued, not rejected");
    assert!(gw.take_pending().is_none(), "queue MUST drain");
    drop((first, second, third));
}

#[tokio::test]
async fn retry_resubmits_last_user_prompt() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("ui").clone();
    let mut driver = ScriptedDriver::new();
    let mut stream = None;

    root.borrow_mut().set_editor_text("first prompt");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("first pump");
    assert_eq!(driver.runs, vec!["first prompt".to_string()]);

    root.borrow_mut().set_editor_text("/retry");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("retry pump");

    assert_eq!(
        driver.runs,
        vec!["first prompt".to_string(), "first prompt".to_string()],
        "/retry must resubmit the last user prompt in the same drain tick"
    );
    assert!(
        session.ui_model().entries.iter().any(|e| matches!(
            e,
            super::bridge::UiEntry::ScrollNotice { text } if text == "retrying last prompt"
        )),
        "retry must announce the resubmit: {:?}",
        session.ui_model().entries
    );
}

#[tokio::test]
async fn retry_without_history_notifies_and_starts_no_run() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("ui").clone();
    let mut driver = ScriptedDriver::new();
    let mut stream = None;

    root.borrow_mut().set_editor_text("/retry");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("retry pump");

    assert!(driver.runs.is_empty(), "no prompt means no run");
    assert!(
        session.ui_model().entries.iter().any(|e| matches!(
            e,
            super::bridge::UiEntry::ScrollNotice { text }
                if text == "no previous prompt to retry"
        )),
        "retry without history must notify: {:?}",
        session.ui_model().entries
    );
}

#[test]
fn set_submit_refuses_when_a_prompt_is_already_pending() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    assert!(session.set_submit("first".into()));
    assert!(
        !session.set_submit("second".into()),
        "a pending submit must not be silently overwritten"
    );
}

#[test]
fn last_submit_attachments_only_match_the_same_prompt() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.set_last_submit(
        "first".into(),
        crate::mcp_attach::PendingMcpAttachments {
            tray: vec![xylitol_plugin_sdk::mcp::McpResourceRef {
                server: "fs".into(),
                uri: "file:///a".into(),
            }],
            tokens: Vec::new(),
        },
    );
    assert!(session.last_submit_attachments_for("first").is_some());
    assert!(
        session.last_submit_attachments_for("steer").is_none(),
        "steer must not inherit the previous idle submit's attachments"
    );
    session.clear_last_submit();
    assert!(session.last_submit_attachments_for("first").is_none());
}

#[test]
fn session_switch_and_fork_clear_last_submit_attachments() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let snapshot = || crate::mcp_attach::PendingMcpAttachments {
        tray: vec![xylitol_plugin_sdk::mcp::McpResourceRef {
            server: "fs".into(),
            uri: "file:///a".into(),
        }],
        tokens: Vec::new(),
    };

    session.set_last_submit("first".into(), snapshot());
    session.apply_new_session("s2", Vec::new(), false);
    assert!(
        session.last_submit_attachments_for("first").is_none(),
        "new session must clear the previous submit attachments"
    );

    session.set_last_submit("first".into(), snapshot());
    session.apply_session_tree_fork("child", Vec::new(), None);
    assert!(
        session.last_submit_attachments_for("first").is_none(),
        "fork must clear the parent submit attachments"
    );
}

#[tokio::test]
async fn retry_reuses_last_submit_mcp_attachments_and_history_tokens() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_mcp_catalog_for_driver(xylitol_plugin_sdk::mcp::McpCatalog {
        prompts: Vec::new(),
        resources: vec![xylitol_plugin_sdk::mcp::McpCatalogEntry {
            server: "fs".into(),
            kind: "resource".into(),
            name: "a".into(),
            description: String::new(),
            uri: Some("file:///a".into()),
            schema: None,
        }],
    });
    let mut stream = None;

    root.borrow_mut().mcp_tray_add("fs", "file:///a");
    root.borrow_mut().set_editor_text("summarize");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("first pump");
    assert_eq!(driver.run_with_context_calls_snapshot().len(), 1);

    let history = root.borrow().editor_history_texts();
    assert!(
        history.iter().any(|h| h.contains("@mcp:\"fs/file:///a\"")),
        "history must keep the attachment token: {history:?}"
    );

    session.step(HostEvent::Input(arrow_up_event())).unwrap();
    assert!(
        root.borrow()
            .editor_text()
            .contains("@mcp:\"fs/file:///a\""),
        "up recall must restore the attachment token"
    );
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("recall pump");
    let calls = driver.run_with_context_calls_snapshot();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].1.len(), 1);
    assert_eq!(calls[1].1[0].uri, "file:///a");

    root.borrow_mut().set_editor_text("/retry");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("retry pump");
    let calls = driver.run_with_context_calls_snapshot();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[2].0, "summarize");
    assert_eq!(calls[2].1.len(), 1);
    assert_eq!(calls[2].1[0].uri, "file:///a");
}

#[tokio::test]
async fn retry_read_failure_restores_tray_refs_as_tokens() {
    use super::harness::{ScriptedDriver, pump_host_driver};

    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("ui").clone();
    let mut driver = ScriptedDriver::new();
    driver.set_mcp_catalog_for_driver(xylitol_plugin_sdk::mcp::McpCatalog {
        prompts: Vec::new(),
        resources: vec![xylitol_plugin_sdk::mcp::McpCatalogEntry {
            server: "fs".into(),
            kind: "resource".into(),
            name: "a".into(),
            description: String::new(),
            uri: Some("file:///a".into()),
            schema: None,
        }],
    });
    let mut stream = None;

    root.borrow_mut().mcp_tray_add("fs", "file:///a");
    root.borrow_mut().set_editor_text("summarize");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("first pump");
    assert_eq!(driver.run_with_context_calls_snapshot().len(), 1);
    assert!(
        root.borrow().mcp_tray_refs().is_empty(),
        "tray is cleared after the run starts"
    );

    driver.set_mcp_resource_failure_for_driver("fs", "file:///a");
    root.borrow_mut().set_editor_text("/retry");
    session.step(HostEvent::Input(enter_event())).unwrap();
    pump_host_driver(&mut session, &mut driver, &mut stream)
        .await
        .expect("retry pump");

    assert_eq!(
        driver.run_with_context_calls_snapshot().len(),
        1,
        "read failure must block the retried run"
    );
    let text = root.borrow().editor_text();
    assert!(
        text.contains("@mcp:\"fs/file:///a\"") && text.contains("summarize"),
        "retry failure must restore the tray ref as a token: {text:?}"
    );
}

#[test]
fn settlement_reason_enum_gates_applied_flag() {
    use xylitol_plugin_sdk::settlement::ContextTokenSettlementReason;
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.note_context_token_settlement(
        xylitol_plugin_sdk::model::ContextTokenEstimate::default(),
        ContextTokenSettlementReason::TurnSettled,
    );
    assert!(session.run_applied_settlement_for_test());
    session.on_turn_started("next");
    session.note_context_token_settlement(
        xylitol_plugin_sdk::model::ContextTokenEstimate::default(),
        ContextTokenSettlementReason::MidTurnUsage,
    );
    assert!(!session.run_applied_settlement_for_test());
}

#[test]
fn esc_suppression_is_host_owned() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    session.note_user_abort();
    assert!(
        session.esc_suppressed_for_test(),
        "abort MUST arm the Esc suppression"
    );
    session.on_turn_started("next");
    assert!(
        !session.esc_suppressed_for_test(),
        "a new turn MUST clear the Esc suppression"
    );
}

// ==== Editor & help panel ==== ~keep
#[test]
fn empty_editor_shows_shortcut_hint() {
    let mut root = UiRoot::new();
    root.set_term_rows(24);
    let frame = strip_ansi(&root.render(80).join("\n"));
    assert!(frame.contains("? shortcuts"), "frame: {frame}");
}

#[test]
fn non_empty_editor_hides_shortcut_hint() {
    let mut root = UiRoot::new();
    root.set_term_rows(24);
    let with_hint = root.render(80);
    root.set_editor_text("hello");
    let with_placeholder = root.render(80);
    assert_eq!(
        with_hint.len(),
        with_placeholder.len(),
        "hint placeholder row must stay pinned"
    );
    let joined = strip_ansi(&with_placeholder.join("\n"));
    assert!(!joined.contains("? shortcuts"), "frame: {joined}");
    let last = strip_ansi(with_placeholder.last().expect("hint row"));
    assert!(last.trim().is_empty(), "hint row must be blank: {last:?}");
}

#[test]
fn question_mark_opens_and_closes_help() {
    let mut root = UiRoot::new();
    root.set_term_rows(24);
    assert!(root.handle_help_key(&crossterm::event::KeyEvent {
        code: crossterm::event::KeyCode::Char('?'),
        modifiers: crossterm::event::KeyModifiers::SHIFT,
        kind: crossterm::event::KeyEventKind::Press,
        state: crossterm::event::KeyEventState::NONE,
    }));
    assert!(root.help_open());
    let frame = strip_ansi(&root.render(120).join("\n"));
    assert!(frame.contains("快捷键"), "frame: {frame}");
    assert!(frame.contains("? / Esc close"), "frame: {frame}");
    assert!(root.handle_help_key(&crossterm::event::KeyEvent {
        code: crossterm::event::KeyCode::Char('?'),
        modifiers: crossterm::event::KeyModifiers::SHIFT,
        kind: crossterm::event::KeyEventKind::Press,
        state: crossterm::event::KeyEventState::NONE,
    }));
    assert!(!root.help_open());
    let frame = strip_ansi(&root.render(80).join("\n"));
    assert!(frame.contains("? shortcuts"), "frame: {frame}");
}

#[test]
fn non_empty_question_mark_is_literal() {
    let mut root = UiRoot::new();
    root.set_term_rows(24);
    root.set_editor_text("hello");
    assert!(!root.handle_help_key(&crossterm::event::KeyEvent {
        code: crossterm::event::KeyCode::Char('?'),
        modifiers: crossterm::event::KeyModifiers::SHIFT,
        kind: crossterm::event::KeyEventKind::Press,
        state: crossterm::event::KeyEventState::NONE,
    }));
    root.handle_input(question_key_event());
    assert!(
        root.editor_text().ends_with('?'),
        "editor: {}",
        root.editor_text()
    );
}

#[test]
fn help_panel_lists_shortcuts_and_scrolls() {
    let mut root = UiRoot::new();
    root.set_term_rows(24);
    root.open_help();
    let frame = strip_ansi(&root.render(120).join("\n"));
    assert!(frame.contains("快捷键"), "frame: {frame}");
    assert!(frame.contains("Ctrl+G"), "frame: {frame}");
    root.set_term_rows(12);
    let _ = root.render(120);
    root.handle_help_key(&crossterm::event::KeyEvent {
        code: crossterm::event::KeyCode::PageDown,
        modifiers: crossterm::event::KeyModifiers::NONE,
        kind: crossterm::event::KeyEventKind::Press,
        state: crossterm::event::KeyEventState::NONE,
    });
    assert!(
        root.help_scroll() > 0,
        "PageDown must scroll short terminals"
    );
}

#[test]
fn help_panel_wraps_content_above_editor() {
    let mut root = UiRoot::new();
    root.set_term_rows(40);
    root.open_help();
    let _ = root.render(80);
    let frame = strip_ansi(&root.render(80).join("\n"));
    let lines: Vec<&str> = frame.lines().collect();
    let top = lines
        .iter()
        .position(|line| line.contains("快捷键"))
        .expect("panel title");
    let bottom = top
        + lines[top..]
            .iter()
            .position(|line| line.contains("╰"))
            .expect("panel bottom");
    assert_eq!(
        bottom - top + 1,
        28,
        "panel must wrap content rows + 2 borders, not fill 34 rows: {frame}"
    );
    let editor_border = bottom
        + 1
        + lines[bottom + 1..]
            .iter()
            .position(|line| line.contains("╭"))
            .expect("editor border below panel");
    assert!(
        editor_border > bottom,
        "editor must sit below the panel block: {frame}"
    );
    assert!(
        lines.last().is_some_and(|line| line.contains("Esc close")),
        "hint must close the panel: {frame}"
    );
}

#[test]
fn esc_closes_help_without_abort() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("ui").clone();
    root.borrow_mut().set_term_rows(24);
    session
        .step(HostEvent::Input(question_key_event()))
        .unwrap();
    assert!(root.borrow().help_open());
    session.step(HostEvent::Input(esc_event())).unwrap();
    assert!(!root.borrow().help_open());
    assert!(!session.take_abort());
}

#[test]
fn ctrl_c_closes_help_without_quit() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("ui").clone();
    root.borrow_mut().set_term_rows(24);
    session
        .step(HostEvent::Input(question_key_event()))
        .unwrap();
    assert!(root.borrow().help_open());
    session.step(HostEvent::Input(ctrl_c_event())).unwrap();
    assert!(!root.borrow().help_open());
    assert!(!session.should_quit());
}

#[test]
fn busy_question_mark_opens_help_and_esc_closes_before_abort() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 24));
    let root = session.ui_root().expect("ui").clone();
    root.borrow_mut().set_term_rows(24);
    session.on_turn_started("hello");
    session
        .step(HostEvent::Input(question_key_event()))
        .unwrap();
    assert!(root.borrow().help_open());
    session.step(HostEvent::Input(esc_event())).unwrap();
    assert!(!root.borrow().help_open());
    assert!(!session.take_abort());
}

// ==== Inline differential rendering ==== ~keep
#[test]
fn inline_differential_pure_append_paints_only_new_tail() {
    let state = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    set_scripted_lines(&state, &["alpha", "beta"]);
    let mut session = scripted_lines_session(&state);
    session.render_now().unwrap();
    session.tui.terminal.clear_frames();

    set_scripted_lines(&state, &["alpha", "beta", "gamma"]);
    session.render_now().unwrap();
    let first_batch = session.tui.terminal.frames().concat();
    assert!(
        first_batch.contains("\r\n\x1b[2Kgamma"),
        "pure tail append at the parked cursor must newline once, then paint: {first_batch:?}"
    );
    assert!(
        !first_batch.contains("alpha"),
        "differential append must not repaint the unchanged prefix: {first_batch:?}"
    );

    set_scripted_lines(&state, &["alpha", "BETA", "gamma"]);
    session.render_now().unwrap();
    session.tui.terminal.clear_frames();

    set_scripted_lines(&state, &["alpha", "BETA", "gamma", "delta"]);
    session.render_now().unwrap();
    let batch = session.tui.terminal.frames().concat();
    assert!(
        batch.contains("\x1b[1B\r\n\x1b[2Kdelta"),
        "pure tail append below the parked cursor must step down, newline, then paint: {batch:?}"
    );
    assert!(
        !batch.contains("alpha"),
        "differential append must not repaint the unchanged prefix: {batch:?}"
    );
    assert!(
        !batch.contains("\x1b[2J"),
        "same-width growth must not fall back to a full clear: {batch:?}"
    );
}

#[test]
fn inline_differential_shrink_clears_vacated_rows_without_repaint() {
    let state = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    set_scripted_lines(&state, &["r0", "r1", "r2", "r3"]);
    let mut session = scripted_lines_session(&state);
    session.render_now().unwrap();
    session.tui.terminal.clear_frames();

    set_scripted_lines(&state, &["r0", "r1"]);
    session.render_now().unwrap();
    let batch = session.tui.terminal.frames().concat();
    assert_eq!(
        batch.matches("\x1b[2K").count(),
        2,
        "two vacated rows must each be cleared exactly once: {batch:?}"
    );
    assert!(
        !batch.contains("r0"),
        "kept prefix must be reused, not repainted: {batch:?}"
    );
    assert!(
        batch.contains("\x1b[2A"),
        "cursor must park back above the cleared rows: {batch:?}"
    );
}

#[test]
fn inline_differential_shrink_from_cursor_row_steps_down_first() {
    let marker = xylitol_tui::tui::CURSOR_MARKER;
    let state = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    *state.borrow_mut() = vec![format!("{marker}hi"), "a".into(), "b".into(), "c".into()];
    let mut session = scripted_lines_session(&state);
    session.render_now().unwrap();
    session.tui.terminal.clear_frames();

    *state.borrow_mut() = vec![format!("{marker}hi"), "a".into()];
    session.render_now().unwrap();
    let stream = session.tui.terminal.frames().concat();
    assert!(
        stream.contains("\x1b[1B"),
        "shrink to a row below the parked cursor row must step down before clearing: {stream:?}"
    );
    assert_eq!(
        stream.matches("\x1b[2K").count(),
        2,
        "two vacated rows must be cleared: {stream:?}"
    );
    assert!(
        !stream.contains("hi"),
        "cursor row content must be reused, not repainted: {stream:?}"
    );
}

#[test]
fn inline_differential_shrink_to_empty_clears_without_park_back() {
    let state = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    set_scripted_lines(&state, &["only"]);
    let mut session = scripted_lines_session(&state);
    session.render_now().unwrap();
    session.tui.terminal.clear_frames();

    set_scripted_lines(&state, &[]);
    session.render_now().unwrap();
    let batch = session.tui.terminal.frames().concat();
    assert_eq!(
        batch.matches("\x1b[2K").count(),
        1,
        "the single vacated row must be cleared: {batch:?}"
    );
    assert!(
        !batch.contains("only"),
        "shrinking to empty must not repaint removed content: {batch:?}"
    );
    assert!(
        !batch.contains("\x1b[2A") && !batch.contains("\x1b[1B"),
        "no park-back or offset move is needed when the frame is empty: {batch:?}"
    );
}

#[test]
fn inline_differential_shrink_with_edit_repaints_span_and_clears_tail() {
    let state = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    set_scripted_lines(&state, &["a", "b", "c", "d"]);
    let mut session = scripted_lines_session(&state);
    session.render_now().unwrap();
    session.tui.terminal.clear_frames();

    set_scripted_lines(&state, &["X", "b"]);
    session.render_now().unwrap();
    let batch = session.tui.terminal.frames().concat();
    assert!(
        batch.contains("X"),
        "the edited row must be repainted: {batch:?}"
    );
    assert_eq!(
        batch.matches("\x1b[2K").count(),
        4,
        "two painted rows plus two vacated rows must be cleared: {batch:?}"
    );
    assert!(
        batch.contains("\x1b[2A"),
        "cursor must park back above the vacated rows: {batch:?}"
    );
    assert!(
        !batch.contains("c") && !batch.contains("d"),
        "removed rows must be cleared, not repainted: {batch:?}"
    );
}

// ==== Render failure degradation (c3400 T4) ==== ~keep

// ==== SSOT & architecture guards ==== ~keep
#[test]
fn render_modules_do_not_match_xy_event() {
    let root = include_str!("layout/root/mod.rs");
    assert!(
        !root.contains("XyEvent"),
        "layout/root must stay XyEvent-free"
    );
    let slot_input = include_str!("layout/root/slot_input.rs");
    assert!(
        !slot_input.contains("XyEvent"),
        "layout/root/slot_input must stay XyEvent-free"
    );
    let slots = include_str!("layout/slots/mod.rs");
    assert!(
        !slots.contains("XyEvent"),
        "layout/slots must stay XyEvent-free"
    );
    let bridge = include_str!("bridge/mod.rs");
    assert!(
        bridge.contains("apply_xy_event"),
        "bridge must own apply_xy_event"
    );
}

#[test]
fn shared_effect_pump_is_single_entry() {
    let effects = include_str!("effects/mod.rs");
    assert!(
        effects.contains("pub async fn drain_pending"),
        "effects must export drain_pending"
    );
    let lib_src = include_str!("lib.rs");
    assert!(
        lib_src.contains("drain_pending"),
        "production host loop must call drain_pending"
    );
    assert!(
        !lib_src.contains("PendingSlash::Exit"),
        "lib.rs must not duplicate PendingSlash match"
    );
    let harness = include_str!("harness/mod.rs");
    assert!(
        harness.contains("drain_pending"),
        "harness pump must call drain_pending"
    );
    assert!(
        !harness.contains("PendingSlash::Exit"),
        "harness must not duplicate PendingSlash match"
    );
}

#[test]
fn product_slash_catalog_matches_agent_ssot() {
    use crate::layout::product_slash_commands_for_editor;
    use crate::product_commands::product_slash_commands;

    let ssot: Vec<&str> = product_slash_commands().iter().map(|c| c.name).collect();
    let catalog: Vec<String> = product_slash_commands_for_editor()
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(
        catalog,
        ssot.iter().map(|s| (*s).to_string()).collect::<Vec<_>>()
    );
}

#[test]
fn designing_slash_is_pinned_and_absent_from_product_ssot() {
    use crate::layout::slash_commands_for_editor;
    use crate::product_commands::product_slash_commands;

    let ssot: Vec<&str> = product_slash_commands().iter().map(|c| c.name).collect();
    assert!(
        !ssot.contains(&"designing"),
        "/designing must not join the product slash SSOT"
    );
    let product = slash_commands_for_editor(false, &[]);
    assert!(product.iter().all(|c| c.name != "designing"));
    let designing = slash_commands_for_editor(true, &[]);
    assert_eq!(designing[0].name, "designing");
}

#[test]
fn legacy_short_slash_names_are_not_parsed() {
    use super::commands::parse_slash_command;
    for legacy in [
        "/tree", "/fork", "/export", "/import", "/compact", "/resume", "/new", "/clone", "/name",
    ] {
        assert!(
            parse_slash_command(legacy).is_none(),
            "{legacy} must not parse as PendingSlash"
        );
    }
    assert!(parse_slash_command("/session-tree").is_some());
    assert!(parse_slash_command("/exit").is_some());
    assert!(parse_slash_command("/quit").is_some());
}

// ==== Render guardrails (c3400) ==== ~keep
#[test]
fn render_error_degrades_to_toosmall_hint_and_recovers() {
    render_degrade_log::install();
    let rebuild = |mode: LayoutMode| -> Vec<Box<dyn Component>> {
        match mode {
            LayoutMode::TooSmall => vec![Box::new(MinimalFrameStub)],
            LayoutMode::Ready => vec![Box::new(OverwideFrameStub)],
        }
    };
    let mut session = HostSession::new(TestTerminal::new(80, 24), rebuild);
    assert_eq!(session.mode(), LayoutMode::Ready);

    // The Ready frame is 90 columns wide, wider than the 80-column terminal, so the engine ~keep
    // width check must return RenderError. step_paint_only catches it through ~keep
    // recover_from_render_error; if that recovery were removed the error would ~keep
    // propagate and this expect would fail (reverse verification). ~keep
    session
        .step_paint_only()
        .expect("render overflow must degrade instead of propagating");

    assert_eq!(session.mode(), LayoutMode::TooSmall);
    let warns = render_degrade_log::warnings_for("xylitol::tui");
    assert!(
        warns
            .iter()
            .any(|m| m.contains("degraded to TooSmall hint")),
        "expected a degradation warn on target xylitol::tui, got {warns:?}"
    );

    // Restoring the size must return to Ready through the resize path. ~keep
    session
        .step(HostEvent::Resize {
            cols: 100,
            rows: 30,
        })
        .expect("resize after degradation");
    session.render_now().expect("repaint after recovery");
    assert_eq!(session.mode(), LayoutMode::Ready);
}

#[test]
fn render_error_exit_finishes_terminal() {
    render_degrade_log::install();
    let rebuild =
        |_mode: LayoutMode| -> Vec<Box<dyn Component>> { vec![Box::new(OverwideFrameStub)] };
    let mut session = HostSession::new_with_interaction_mode(
        TestTerminal::new(80, 24),
        xylitol_tui::InteractionMode::ApplicationOwned,
        rebuild,
    );
    session.tui.terminal.start();
    session.tui.begin_application_owned_session();
    assert!(session.tui.terminal.mouse_capture_active());
    assert!(session.tui.terminal.alternate_screen_active());
    let err = session
        .step(HostEvent::Tick)
        .expect_err("a hint frame that still overflows must exit");
    assert!(session.should_quit());
    assert!(matches!(err, crate::XyDriverError::Io { .. }));

    session.tui.finish();
    assert!(
        session.tui.terminal.stopped,
        "finish must stop TestTerminal"
    );
    assert!(
        !session.tui.terminal.mouse_capture_active(),
        "finish must not leave mouse capture enabled"
    );
    assert!(
        !session.tui.terminal.alternate_screen_active(),
        "finish must not leave the alternate screen active"
    );
    assert!(
        !session.tui.application_session_active(),
        "finish must end the application session"
    );
}

#[test]
fn host_loop_finishes_the_terminal_on_exit() {
    let src = include_str!("lib.rs");
    let start = src
        .find("async fn run_host_loop(")
        .expect("the host loop must exist");
    let end = src[start..]
        .find("\nasync fn ")
        .map(|offset| start + offset)
        .unwrap_or(src.len());
    let body = &src[start..end];
    let finish = body
        .lines()
        .position(|line| line.trim() == "session.tui.finish();")
        .expect("the host loop must restore the terminal with TUI::finish when it exits");
    let detach = body
        .lines()
        .position(|line| line.trim() == "if let Err(e) = driver.detach_session().await {")
        .expect("the host loop must detach the driver before finishing");
    assert!(finish > detach, "finish must run after the driver detaches");
}

#[test]
fn wheel_deadline_before_first_paint_uses_injected_clock() {
    let mut session = HostSession::new_product_ui(TestTerminal::new(80, 12));
    let mut clock = MockClock::new();
    let t0 = clock.peek();
    session.tui.set_clock(Box::new(clock.clone()));
    for i in 0..40 {
        session.push_scroll_notice(format!("wheel-history-{i:02}"));
    }
    session.render_now().expect("seed long AO viewport");

    clock.advance(std::time::Duration::from_secs(10));
    session.tui.set_clock(Box::new(clock.clone()));
    let notch = session.tui.application_owned_wheel_notch();
    assert!(session.tui.application_owned_scroll_by(-notch));
    assert_eq!(
        session.tui.application_owned_wheel_render_deadline(),
        Some(t0 + std::time::Duration::from_secs(10)),
        "before the first wheel paint the deadline must come from the injected clock"
    );
}

// ==== Width boundary invariant (c3400 T5) ==== ~keep

#[test]
fn fixed_zone_renders_ok_or_toosmall_across_width_ladder() {
    // The product fixed zone must render successfully or sit in the TooSmall ~keep
    // hint at every terminal width; an unhandled RenderError escaping to the ~keep
    // caller is a contract breach (r3372). ~keep
    for cols in [1u16, 5, 9, 10, 12, 20, 39, 40, 80, 200] {
        let mut session = HostSession::new_product_ui(TestTerminal::new(cols, 24));
        let expected = if is_too_small(cols, 24) {
            LayoutMode::TooSmall
        } else {
            LayoutMode::Ready
        };
        assert_eq!(session.mode(), expected, "mount at cols={cols}");
        session
            .step_paint_only()
            .unwrap_or_else(|e| panic!("width {cols}: unhandled render failure: {e}"));
        assert_eq!(session.mode(), expected, "paint at cols={cols}");
    }

    // Height boundary too: 40x6 is the smallest Ready mount, 40x5 degrades. ~keep
    for (cols, rows) in [(40u16, 6u16), (40, 5), (200, 6), (200, 5)] {
        let mut session = HostSession::new_product_ui(TestTerminal::new(cols, rows));
        let expected = if is_too_small(cols, rows) {
            LayoutMode::TooSmall
        } else {
            LayoutMode::Ready
        };
        assert_eq!(session.mode(), expected, "mount at {cols}x{rows}");
        session
            .step_paint_only()
            .unwrap_or_else(|e| panic!("size {cols}x{rows}: unhandled render failure: {e}"));
        assert_eq!(session.mode(), expected, "paint at {cols}x{rows}");
    }
}

// ==== Full-screen fixed-zone snapshot baseline (c3400 T6) ==== ~keep

#[test]
fn full_screen_fixed_zone_80x24_snapshot() {
    insta::assert_snapshot!("full_screen_fixed_zone_80x24", mount_fixed_zone(80, 24));
}

#[test]
fn full_screen_fixed_zone_40x6_snapshot() {
    insta::assert_snapshot!("full_screen_fixed_zone_40x6", mount_fixed_zone(40, 6));
}
