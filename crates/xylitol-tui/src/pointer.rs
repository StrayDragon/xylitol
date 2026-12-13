use std::time::{Duration, Instant};

use crate::utils::ansi_escape_len;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

const CAPTURE_STALE: Duration = Duration::from_millis(750);
use unicode_width::UnicodeWidthChar;

pub type HitId = u64;

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    strum::EnumString,
    strum::Display,
    strum::IntoStaticStr,
)]
#[strum(serialize_all = "PascalCase")]
pub enum HitSpace {
    #[default]
    Content,
    Viewport,
    Chrome,
    Dock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    region: HitRegion,
}

impl Hit {
    #[must_use]
    pub fn on_line(id: HitId, line: usize) -> Self {
        Self {
            region: HitRegion::new(id, line, 0, 1),
        }
    }

    #[must_use]
    pub fn at_cell(id: HitId, col: u16, row: u16) -> Self {
        Self {
            region: HitRegion {
                id,
                space: HitSpace::Viewport,
                content_row: row as usize,
                col_start: col as usize,
                col_end: (col as usize).saturating_add(1),
                height: 1,
                capturing: false,
            },
        }
    }

    #[must_use]
    pub fn at_screen(id: HitId, col: u16, row: u16) -> Self {
        Self {
            region: HitRegion {
                id,
                space: HitSpace::Dock,
                content_row: row as usize,
                col_start: col as usize,
                col_end: (col as usize).saturating_add(1),
                height: 1,
                capturing: false,
            },
        }
    }

    #[must_use]
    pub fn cols(mut self, start: usize, end: usize) -> Self {
        self.region.col_start = start;
        self.region.col_end = end;
        self
    }

    #[must_use]
    pub fn tall(self, height: usize) -> Self {
        Self {
            region: self.region.with_height(height),
        }
    }

    #[must_use]
    pub fn capturing(self) -> Self {
        Self {
            region: self.region.capturing(),
        }
    }

    #[must_use]
    pub fn space(mut self, space: HitSpace) -> Self {
        self.region.space = space;
        self
    }

    #[must_use]
    pub fn into_region(self) -> HitRegion {
        self.region
    }
}

impl From<Hit> for HitRegion {
    fn from(hit: Hit) -> Self {
        hit.region
    }
}

impl HitSpace {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitRegion {
    pub id: HitId,
    pub space: HitSpace,
    pub content_row: usize,
    pub col_start: usize,
    pub col_end: usize,
    pub height: usize,
    pub capturing: bool,
}

impl HitRegion {
    #[must_use]
    pub fn new(id: HitId, content_row: usize, col_start: usize, col_end: usize) -> Self {
        Self {
            id,
            space: HitSpace::Content,
            content_row,
            col_start,
            col_end,
            height: 1,
            capturing: false,
        }
    }

    #[must_use]
    pub fn with_height(mut self, height: usize) -> Self {
        self.height = height.max(1);
        self
    }

    #[must_use]
    pub fn capturing(mut self) -> Self {
        self.capturing = true;
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HitRegionList {
    regions: Vec<HitRegion>,
}

impl HitRegionList {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn clear(&mut self) {
        self.regions.clear();
    }

    pub fn push(&mut self, region: HitRegion) {
        if region.col_end > region.col_start {
            self.regions.push(region);
        }
    }

    pub fn mark(&mut self, hit: Hit) {
        self.push(hit.into_region());
    }

    pub fn iter(&self) -> impl Iterator<Item = HitRegion> + '_ {
        self.regions.iter().copied()
    }

    #[must_use]
    pub fn region_by_id(&self, id: HitId) -> Option<HitRegion> {
        self.regions.iter().copied().find(|r| r.id == id)
    }

    #[must_use]
    pub fn hit_at(
        &self,
        screen_col: u16,
        screen_row: u16,
        scroll_top: usize,
        transcript_rows: u16,
    ) -> Option<HitId> {
        self.hit_at_with_offset(screen_col, screen_row, scroll_top, transcript_rows, 0)
    }

    #[must_use]
    pub fn hit_at_with_offset(
        &self,
        screen_col: u16,
        screen_row: u16,
        scroll_top: usize,
        transcript_rows: u16,
        content_offset: usize,
    ) -> Option<HitId> {
        self.region_at(
            screen_col,
            screen_row,
            scroll_top,
            transcript_rows,
            content_offset,
        )
        .map(|r| r.id)
    }

    #[must_use]
    pub fn capturing_at(
        &self,
        screen_col: u16,
        screen_row: u16,
        scroll_top: usize,
        transcript_rows: u16,
    ) -> Option<HitId> {
        self.capturing_at_with_offset(screen_col, screen_row, scroll_top, transcript_rows, 0)
    }

    #[must_use]
    pub fn capturing_at_with_offset(
        &self,
        screen_col: u16,
        screen_row: u16,
        scroll_top: usize,
        transcript_rows: u16,
        content_offset: usize,
    ) -> Option<HitId> {
        self.region_at(
            screen_col,
            screen_row,
            scroll_top,
            transcript_rows,
            content_offset,
        )
        .filter(|r| r.capturing)
        .map(|r| r.id)
    }

    fn region_at(
        &self,
        screen_col: u16,
        screen_row: u16,
        scroll_top: usize,
        transcript_rows: u16,
        content_offset: usize,
    ) -> Option<&HitRegion> {
        let col = screen_col as usize;
        let screen_row_n = screen_row as usize;
        let in_transcript = transcript_rows != 0 && screen_row < transcript_rows;
        let content_row = screen_row_n
            .checked_sub(content_offset)
            .map(|row| scroll_top.saturating_add(row));
        self.regions.iter().rev().find(|r| {
            let height = r.height.max(1);
            let row_hit = match r.space {
                HitSpace::Content => {
                    in_transcript
                        && content_row.is_some_and(|row| {
                            row >= r.content_row && row < r.content_row.saturating_add(height)
                        })
                }
                HitSpace::Viewport => {
                    in_transcript
                        && screen_row_n >= r.content_row
                        && screen_row_n < r.content_row.saturating_add(height)
                }
                HitSpace::Chrome => {
                    screen_row_n >= r.content_row
                        && screen_row_n < r.content_row.saturating_add(height)
                }
                HitSpace::Dock => {
                    screen_row_n >= r.content_row
                        && screen_row_n < r.content_row.saturating_add(height)
                }
            };
            row_hit && col >= r.col_start && col < r.col_end
        })
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    strum::EnumString,
    strum::Display,
    strum::IntoStaticStr,
)]
#[strum(serialize_all = "PascalCase")]
pub enum PointerClickPhase {
    #[default]
    DownSwallow,
    UpIfEmptySelection,
}

impl PointerClickPhase {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PointerView {
    pub scroll_top: usize,
    pub transcript_rows: u16,
    /// Blank rows the runtime prepends to bottom-align short content. ~keep
    pub content_offset: usize,
    pub overlay_capturing: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PointerOutcome {
    pub skip_selection: bool,
    pub consume: bool,
    pub hover_changed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PointerPipeline {
    regions: HitRegionList,
    hover_paint: HitRegionList,
    phase: PointerClickPhase,
    probe_armed: bool,
    hover_id: Option<HitId>,
    last_cell: Option<(u16, u16)>,
    pending_click: Option<HitId>,
    capture: Option<Instant>,
    down_cell: Option<(u16, u16)>,
    dragged: bool,
}

impl PointerPipeline {
    #[must_use]
    pub fn regions(&self) -> &HitRegionList {
        &self.regions
    }

    pub fn set_regions(&mut self, regions: HitRegionList) {
        self.regions = regions;
    }

    pub fn regions_mut(&mut self) -> &mut HitRegionList {
        &mut self.regions
    }

    #[must_use]
    pub fn hover_paint(&self) -> &HitRegionList {
        if self.hover_paint.is_empty() {
            &self.regions
        } else {
            &self.hover_paint
        }
    }

    pub fn set_hover_paint(&mut self, regions: HitRegionList) {
        self.hover_paint = regions;
    }

    #[must_use]
    pub fn phase(&self) -> PointerClickPhase {
        self.phase
    }

    pub fn set_phase(&mut self, phase: PointerClickPhase) {
        self.phase = phase;
        self.pending_click = None;
    }

    #[must_use]
    pub fn probe_armed(&self) -> bool {
        self.probe_armed
    }

    pub fn arm_probe(&mut self, armed: bool) {
        self.probe_armed = armed;
        if !armed {
            self.hover_id = None;
        }
    }

    pub fn clear_hover(&mut self) {
        self.hover_id = None;
    }

    pub fn forget_hover(&mut self) {
        self.hover_id = None;
        self.last_cell = None;
    }

    #[must_use]
    pub fn hover_id(&self) -> Option<HitId> {
        self.hover_id
    }

    pub fn reprobe_hover(&mut self, view: PointerView) -> bool {
        if !self.probe_armed {
            return false;
        }
        let hit = self
            .last_cell
            .and_then(|(col, row)| self.hover_hit_at(col, row, view));
        let changed = hit != self.hover_id;
        self.hover_id = hit;
        changed
    }

    pub fn hover_hit_at(&self, col: u16, row: u16, view: PointerView) -> Option<HitId> {
        self.hover_paint()
            .hit_at_with_offset(
                col,
                row,
                view.scroll_top,
                view.transcript_rows,
                view.content_offset,
            )
            .or_else(|| {
                self.regions.hit_at_with_offset(
                    col,
                    row,
                    view.scroll_top,
                    view.transcript_rows,
                    view.content_offset,
                )
            })
    }

    pub fn take_click(&mut self) -> Option<HitId> {
        self.pending_click.take()
    }

    #[must_use]
    pub fn peek_click(&self) -> Option<HitId> {
        self.pending_click
    }

    #[must_use]
    pub fn capture_latched(&self) -> bool {
        self.capture.is_some()
    }

    #[must_use]
    pub fn hit_at(&self, col: u16, row: u16, view: PointerView) -> Option<HitId> {
        self.regions.hit_at_with_offset(
            col,
            row,
            view.scroll_top,
            view.transcript_rows,
            view.content_offset,
        )
    }

    fn latch_chrome_click(
        &mut self,
        hit: Option<HitId>,
        down: Option<(u16, u16)>,
        col: u16,
        row: u16,
        overlay_capturing: bool,
        dragged: bool,
    ) {
        if let Some(id) = self.chrome_click_id(hit, down, col, row, overlay_capturing, dragged) {
            self.pending_click = Some(id);
        }
    }

    fn chrome_click_id(
        &self,
        hit: Option<HitId>,
        down: Option<(u16, u16)>,
        col: u16,
        row: u16,
        overlay_capturing: bool,
        dragged: bool,
    ) -> Option<HitId> {
        if overlay_capturing || down != Some((col, row)) || dragged {
            return None;
        }
        let id = hit?;
        self.regions
            .region_by_id(id)
            .filter(|region| region.space == HitSpace::Chrome)
            .map(|region| region.id)
    }

    pub fn on_mouse(&mut self, event: &MouseEvent, view: PointerView) -> PointerOutcome {
        let (col, row) = (event.column, event.row);
        self.last_cell = Some((col, row));
        let hit = self.hit_at(col, row, view);
        let capturing_region = self
            .regions
            .capturing_at_with_offset(
                col,
                row,
                view.scroll_top,
                view.transcript_rows,
                view.content_offset,
            )
            .is_some();

        match event.kind {
            MouseEventKind::Moved => {
                if !self.probe_armed {
                    return PointerOutcome::default();
                }
                let hover = self.hover_hit_at(col, row, view);
                let hover_changed = hover != self.hover_id;
                self.hover_id = hover;
                PointerOutcome {
                    hover_changed,
                    ..PointerOutcome::default()
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.down_cell = Some((col, row));
                self.dragged = false;
                if self
                    .capture
                    .is_some_and(|since| since.elapsed() >= CAPTURE_STALE)
                {
                    self.capture = None;
                }
                if self.capture.is_some() {
                    return PointerOutcome {
                        skip_selection: true,
                        consume: !view.overlay_capturing,
                        ..PointerOutcome::default()
                    };
                }
                if view.overlay_capturing || capturing_region {
                    self.capture = Some(Instant::now());
                    return PointerOutcome {
                        skip_selection: true,
                        consume: capturing_region && !view.overlay_capturing,
                        ..PointerOutcome::default()
                    };
                }
                if self.phase == PointerClickPhase::DownSwallow
                    && let Some(id) = hit
                {
                    self.pending_click = Some(id);
                    return PointerOutcome {
                        skip_selection: true,
                        consume: true,
                        ..PointerOutcome::default()
                    };
                }
                PointerOutcome::default()
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(down) = self.down_cell
                    && down != (col, row)
                {
                    self.dragged = true;
                }
                if self.capture.is_some() {
                    return PointerOutcome {
                        skip_selection: true,
                        consume: !view.overlay_capturing,
                        ..PointerOutcome::default()
                    };
                }
                PointerOutcome::default()
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let was_capture = self.capture.take().is_some();
                let down = self.down_cell.take();
                let dragged_now = self.dragged || down.is_some_and(|cell| cell != (col, row));
                self.dragged = false;
                if was_capture {
                    self.latch_chrome_click(
                        hit,
                        down,
                        col,
                        row,
                        view.overlay_capturing,
                        dragged_now,
                    );
                    return PointerOutcome {
                        skip_selection: true,
                        consume: !view.overlay_capturing,
                        ..PointerOutcome::default()
                    };
                }
                if self.phase == PointerClickPhase::UpIfEmptySelection
                    && !dragged_now
                    && let Some(id) = hit
                {
                    self.pending_click = Some(id);
                    return PointerOutcome {
                        skip_selection: true,
                        consume: true,
                        ..PointerOutcome::default()
                    };
                }
                PointerOutcome::default()
            }
            _ => PointerOutcome::default(),
        }
    }
}

enum HoverRowSource {
    Transcript(usize),
    Dock(usize),
    Offscreen,
}

fn hover_row_source(region: &HitRegion, offset: usize, view: PointerView) -> HoverRowSource {
    let screen_row = region.content_row.saturating_add(offset);
    let transcript_rows = view.transcript_rows as usize;
    match region.space {
        HitSpace::Content => screen_row
            .checked_sub(view.scroll_top)
            .map_or(HoverRowSource::Offscreen, HoverRowSource::Transcript),
        HitSpace::Viewport => {
            if screen_row < transcript_rows {
                HoverRowSource::Transcript(screen_row)
            } else {
                HoverRowSource::Offscreen
            }
        }
        HitSpace::Chrome => {
            if screen_row < transcript_rows {
                HoverRowSource::Transcript(screen_row)
            } else {
                HoverRowSource::Dock(screen_row - transcript_rows)
            }
        }
        HitSpace::Dock => HoverRowSource::Dock(screen_row.saturating_sub(transcript_rows)),
    }
}

pub fn apply_hover_tint(
    transcript: &mut [String],
    dock: &mut [String],
    view: PointerView,
    regions: &HitRegionList,
    hover_id: HitId,
) {
    for region in regions.iter().filter(|r| r.id == hover_id) {
        let height = region.height.max(1);
        for offset in 0..height {
            let line = match hover_row_source(&region, offset, view) {
                HoverRowSource::Transcript(i) => transcript.get_mut(i),
                HoverRowSource::Dock(i) => dock.get_mut(i),
                HoverRowSource::Offscreen => None,
            };
            if let Some(line) = line {
                *line = emphasize_hover_columns(line, region.col_start, region.col_end);
            }
        }
    }
}

fn emphasize_hover_columns(line: &str, from: usize, to: usize) -> String {
    if to <= from || line.is_empty() {
        return line.to_string();
    }
    if line.contains(HOVER_MARKER) {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 16);
    let bytes = line.as_bytes();
    let mut col = 0usize;
    let mut started = false;
    let mut finished = false;
    let mut i = 0usize;
    while i < line.len() {
        if let Some(len) = ansi_escape_len(bytes, i) {
            let seq = &line[i..i + len];
            if started && !finished && is_sgr(seq) {
                out.push_str(&emphasize_sgr_in_hover(seq));
            } else {
                out.push_str(seq);
            }
            i += len;
            continue;
        }
        let c = line[i..].chars().next().expect("char boundary");
        let cw = c.width().unwrap_or(0);
        if started && !finished && col >= to {
            out.push_str("\x1b[22m");
            finished = true;
        }
        if !started && col < to && col + cw.max(1) > from {
            out.push_str("\x1b[22m\x1b[1m");
            started = true;
        }
        out.push(c);
        col += cw;
        i += c.len_utf8();
    }
    if started && !finished {
        out.push_str("\x1b[22m");
    }
    out
}

const HOVER_MARKER: &str = "\x1b[22m\x1b[1m";

fn is_sgr(seq: &str) -> bool {
    seq.as_bytes().first() == Some(&0x1b)
        && seq.as_bytes().get(1) == Some(&b'[')
        && seq.as_bytes().last() == Some(&b'm')
}

fn emphasize_sgr_in_hover(seq: &str) -> String {
    if seq == "\x1b[2m" {
        return "\x1b[1m".to_string();
    }
    if seq.ends_with(";2m") {
        let mut s = seq.to_string();
        s.truncate(s.len() - 3);
        return format!("{s};22;1m");
    }
    let mut s = seq.to_string();
    s.truncate(s.len() - 1);
    s.push_str(";1m");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn mouse(kind: MouseEventKind, col: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn view(scroll_top: usize) -> PointerView {
        PointerView {
            scroll_top,
            transcript_rows: 8,
            content_offset: 0,
            overlay_capturing: false,
        }
    }

    #[test]
    fn empty_list_hits_nothing() {
        let list = HitRegionList::new();
        assert!(list.hit_at(0, 0, 0, 8).is_none());
    }

    #[test]
    fn hit_follows_live_scroll_not_registration_snapshot() {
        let mut list = HitRegionList::new();
        list.push(HitRegion::new(7, 5, 0, 4));
        assert_eq!(
            list.hit_at(1, 5, 0, 8),
            Some(7),
            "scroll 0: screen 5 → content 5"
        );
        assert_eq!(
            list.hit_at(1, 5, 3, 8),
            None,
            "scroll 3: same screen row is content 8, not frozen at 5"
        );
        assert_eq!(
            list.hit_at(1, 2, 3, 8),
            Some(7),
            "scroll 3: screen 2 → content 5"
        );
    }

    #[test]
    fn later_region_wins_z_order() {
        let mut list = HitRegionList::new();
        list.push(HitRegion::new(1, 0, 0, 8));
        list.push(HitRegion::new(2, 0, 0, 4));
        assert_eq!(list.hit_at(1, 0, 0, 8), Some(2));
        assert_eq!(list.hit_at(5, 0, 0, 8), Some(1));
    }

    #[test]
    fn click_phase_strum_roundtrip() {
        assert_eq!(PointerClickPhase::DownSwallow.as_str(), "DownSwallow");
        assert_eq!(
            "UpIfEmptySelection".parse::<PointerClickPhase>().unwrap(),
            PointerClickPhase::UpIfEmptySelection
        );
    }

    #[test]
    fn down_swallow_reports_on_down_not_up() {
        let mut pipe = PointerPipeline::default();
        pipe.regions_mut().push(HitRegion::new(3, 0, 0, 5));
        let down = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        assert!(down.skip_selection && down.consume);
        assert_eq!(pipe.take_click(), Some(3));
        let up = pipe.on_mouse(&mouse(MouseEventKind::Up(MouseButton::Left), 1, 0), view(0));
        assert!(!up.skip_selection || pipe.peek_click().is_none());
        assert!(pipe.take_click().is_none());
    }

    #[test]
    fn up_if_empty_reports_on_up_without_drag() {
        let mut pipe = PointerPipeline::default();
        pipe.set_phase(PointerClickPhase::UpIfEmptySelection);
        pipe.regions_mut().push(HitRegion::new(9, 0, 0, 5));
        let down = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        assert!(!down.skip_selection);
        assert!(pipe.take_click().is_none());
        let up = pipe.on_mouse(&mouse(MouseEventKind::Up(MouseButton::Left), 1, 0), view(0));
        assert!(up.skip_selection);
        assert_eq!(pipe.take_click(), Some(9));
    }

    #[test]
    fn drag_never_reports_click() {
        let mut pipe = PointerPipeline::default();
        pipe.set_phase(PointerClickPhase::UpIfEmptySelection);
        pipe.regions_mut().push(HitRegion::new(1, 0, 0, 8));
        let _ = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 0, 0),
            view(0),
        );
        let _ = pipe.on_mouse(
            &mouse(MouseEventKind::Drag(MouseButton::Left), 4, 0),
            view(0),
        );
        let _ = pipe.on_mouse(&mouse(MouseEventKind::Up(MouseButton::Left), 4, 0), view(0));
        assert!(pipe.take_click().is_none());
    }

    #[test]
    fn capture_latches_until_up() {
        let mut pipe = PointerPipeline::default();
        pipe.regions_mut()
            .push(HitRegion::new(4, 0, 0, 6).capturing());
        let down = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        assert!(down.skip_selection);
        assert!(pipe.capture_latched());
        let drag = pipe.on_mouse(
            &mouse(MouseEventKind::Drag(MouseButton::Left), 5, 1),
            view(0),
        );
        assert!(drag.skip_selection);
        let up = pipe.on_mouse(&mouse(MouseEventKind::Up(MouseButton::Left), 5, 1), view(0));
        assert!(up.skip_selection);
        assert!(!pipe.capture_latched());
    }

    #[test]
    fn chrome_capture_reports_click_on_up() {
        let mut pipe = PointerPipeline::default();
        pipe.regions_mut().push(
            Hit::at_cell(7, 1, 0)
                .cols(0, 6)
                .capturing()
                .space(HitSpace::Chrome)
                .into_region(),
        );
        let down = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        assert!(down.skip_selection);
        assert!(pipe.take_click().is_none(), "chrome click lands on up");
        let up = pipe.on_mouse(&mouse(MouseEventKind::Up(MouseButton::Left), 1, 0), view(0));
        assert!(up.skip_selection);
        assert_eq!(pipe.take_click(), Some(7));
    }

    #[test]
    fn chrome_capture_drag_does_not_report_click() {
        let mut pipe = PointerPipeline::default();
        pipe.regions_mut().push(
            Hit::at_cell(7, 1, 0)
                .cols(0, 6)
                .capturing()
                .space(HitSpace::Chrome)
                .into_region(),
        );
        let _ = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        let _ = pipe.on_mouse(
            &mouse(MouseEventKind::Drag(MouseButton::Left), 3, 0),
            view(0),
        );
        let _ = pipe.on_mouse(&mouse(MouseEventKind::Up(MouseButton::Left), 3, 0), view(0));
        assert!(pipe.take_click().is_none());
    }

    #[test]
    fn component_overlay_capture_does_not_report_click() {
        let mut pipe = PointerPipeline::default();
        pipe.regions_mut()
            .push(HitRegion::new(4, 0, 0, 6).capturing());
        let _ = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        let _ = pipe.on_mouse(&mouse(MouseEventKind::Up(MouseButton::Left), 1, 0), view(0));
        assert!(
            pipe.take_click().is_none(),
            "component overlays keep handling their own clicks"
        );
    }

    #[test]
    fn unarmed_moved_does_not_change_hover() {
        let mut pipe = PointerPipeline::default();
        pipe.regions_mut().push(HitRegion::new(1, 0, 0, 4));
        let out = pipe.on_mouse(&mouse(MouseEventKind::Moved, 1, 0), view(0));
        assert!(!out.hover_changed);
        assert!(pipe.hover_id().is_none());
    }

    #[test]
    fn armed_same_id_moved_is_not_hover_changed() {
        let mut pipe = PointerPipeline::default();
        pipe.arm_probe(true);
        pipe.regions_mut().push(HitRegion::new(1, 0, 0, 4));
        let first = pipe.on_mouse(&mouse(MouseEventKind::Moved, 1, 0), view(0));
        assert!(first.hover_changed);
        let second = pipe.on_mouse(&mouse(MouseEventKind::Moved, 2, 0), view(0));
        assert!(!second.hover_changed);
        assert_eq!(pipe.hover_id(), Some(1));
    }

    #[test]
    fn reprobe_uses_last_cell_against_live_scroll() {
        let mut pipe = PointerPipeline::default();
        pipe.arm_probe(true);
        pipe.regions_mut().push(HitRegion::new(1, 5, 0, 4));
        let _ = pipe.on_mouse(&mouse(MouseEventKind::Moved, 1, 5), view(0));
        assert_eq!(pipe.hover_id(), Some(1));
        assert!(pipe.reprobe_hover(view(3)));
        assert!(
            pipe.hover_id().is_none(),
            "sticky id must not follow scrolled content away from the pointer cell"
        );
    }

    #[test]
    fn clear_hover_drops_id_but_reprobe_can_restore() {
        let mut pipe = PointerPipeline::default();
        pipe.arm_probe(true);
        pipe.regions_mut().push(HitRegion::new(1, 0, 0, 4));
        let _ = pipe.on_mouse(&mouse(MouseEventKind::Moved, 1, 0), view(0));
        pipe.clear_hover();
        assert!(pipe.hover_id().is_none());
        assert!(pipe.reprobe_hover(view(0)));
        assert_eq!(pipe.hover_id(), Some(1));
    }

    fn hover_view(row: usize) -> PointerView {
        PointerView {
            scroll_top: 0,
            transcript_rows: (row + 1) as u16,
            content_offset: 0,
            overlay_capturing: false,
        }
    }

    #[test]
    fn hover_tint_round_trips_back_to_the_untinted_line() {
        let mut list = HitRegionList::new();
        list.push(HitRegion::new(1, 0, 0, 5));
        let original = "plain title".to_string();
        let mut visible = vec![original.clone()];
        let view = hover_view(0);
        apply_hover_tint(&mut visible, &mut [], view, &list, 1);
        assert_ne!(visible[0], original, "hover must change the paint");

        let mut restored = vec![original.clone()];
        apply_hover_tint(&mut restored, &mut [], view, &list, 0);
        assert_eq!(
            restored[0], original,
            "an unmatched hover id must leave the line untouched"
        );
    }

    #[test]
    fn hover_tint_is_idempotent_when_applied_twice() {
        let mut list = HitRegionList::new();
        list.push(HitRegion::new(1, 0, 0, 5));
        let original = "plain title".to_string();
        let view = hover_view(0);
        let mut once = vec![original.clone()];
        apply_hover_tint(&mut once, &mut [], view, &list, 1);
        let mut twice = once.clone();
        apply_hover_tint(&mut twice, &mut [], view, &list, 1);
        assert_eq!(
            twice[0], once[0],
            "re-applying hover to an already tinted line must not stack SGR"
        );
    }

    #[test]
    fn hover_tint_uses_bold_not_invert() {
        let mut list = HitRegionList::new();
        list.push(HitRegion::new(1, 0, 0, 5));
        let mut visible = vec!["hello".into()];
        apply_hover_tint(&mut visible, &mut [], tint_view(0, 8), &list, 1);
        assert!(
            visible[0].contains("\x1b[1m"),
            "hover must emphasize (bold), got {:?}",
            visible[0]
        );
        assert!(
            !visible[0].contains("\x1b[7m"),
            "hover must not reuse selection invert"
        );
    }

    #[test]
    fn hover_tint_replaces_dim_with_bold() {
        let mut list = HitRegionList::new();
        list.push(HitRegion::new(1, 0, 0, 8));
        let mut visible = vec!["\x1b[2mdim title\x1b[22m".into()];
        apply_hover_tint(&mut visible, &mut [], tint_view(0, 8), &list, 1);
        assert!(
            visible[0].contains("\x1b[22m\x1b[1m"),
            "hover over dim text must reset dim then bold, got {:?}",
            visible[0]
        );
    }

    #[test]
    fn dock_hit_ignores_transcript_rows_and_scroll() {
        let mut list = HitRegionList::new();
        list.mark(Hit::at_screen(91, 4, 12).cols(4, 9));
        assert_eq!(
            list.hit_at(5, 12, 0, 8),
            Some(91),
            "dock row 12 must hit even though transcript_rows is 8"
        );
        assert_eq!(
            list.hit_at(5, 12, 30, 8),
            Some(91),
            "scrolling must not move a dock hit"
        );
        assert_eq!(list.hit_at(3, 12, 0, 8), None, "outside the column span");
        assert_eq!(list.hit_at(5, 11, 0, 8), None, "a different row must miss");
    }

    #[test]
    fn dock_hit_with_zero_transcript_rows_still_hits() {
        let mut list = HitRegionList::new();
        list.mark(Hit::at_screen(5, 0, 3));
        assert_eq!(list.hit_at(0, 3, 0, 0), Some(5));
    }

    #[test]
    fn dock_hit_does_not_turn_content_hits_into_screen_hits() {
        let mut list = HitRegionList::new();
        list.mark(Hit::on_line(1, 3).cols(0, 8));
        assert_eq!(list.hit_at(1, 3, 0, 8), Some(1));
        assert_eq!(
            list.hit_at(1, 10, 0, 8),
            None,
            "content rows stay gated by transcript_rows"
        );
    }

    fn tint_view(scroll_top: usize, transcript_rows: u16) -> PointerView {
        PointerView {
            scroll_top,
            transcript_rows,
            content_offset: 0,
            overlay_capturing: false,
        }
    }

    #[test]
    fn dock_region_hover_bolds_the_matching_dock_row() {
        let mut list = HitRegionList::new();
        list.mark(Hit::at_screen(7, 0, 5).cols(0, 5));
        let mut transcript = vec!["top".to_string(), "body".to_string()];
        let mut dock = vec!["dock0".to_string(), "dock1".to_string()];
        apply_hover_tint(&mut transcript, &mut dock, tint_view(0, 4), &list, 7);
        assert!(
            dock[1].contains("\x1b[1m"),
            "screen row 5 with 4 transcript rows is dock row 1; got {:?}",
            dock[1]
        );
        assert_eq!(dock[0], "dock0", "the sibling dock row stays untouched");
        assert_eq!(
            transcript,
            vec!["top".to_string(), "body".to_string()],
            "a dock region must never tint a transcript row"
        );
    }

    #[test]
    fn dock_region_never_tints_transcript_rows() {
        let mut list = HitRegionList::new();
        list.mark(Hit::at_screen(9, 0, 6).cols(0, 20));
        let mut transcript = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let mut dock = vec![String::new(), "dock".to_string()];
        apply_hover_tint(&mut transcript, &mut dock, tint_view(3, 4), &list, 9);
        assert!(
            transcript.iter().all(|l| !l.contains("\x1b[1m")),
            "dock hover must not bleed into transcript rows: {transcript:?}"
        );
    }

    #[test]
    fn transcript_region_never_tints_dock_rows() {
        let mut list = HitRegionList::new();
        list.mark(Hit::on_line(3, 1).cols(0, 20));
        let mut transcript = vec!["a".to_string(), "b".to_string()];
        let mut dock = vec!["dock".to_string()];
        apply_hover_tint(&mut transcript, &mut dock, tint_view(0, 4), &list, 3);
        assert!(
            transcript[1].contains("\x1b[1m"),
            "content row 1 must tint transcript row 1; got {:?}",
            transcript[1]
        );
        assert_eq!(
            dock[0], "dock",
            "a content region must never tint dock rows"
        );
    }

    #[test]
    fn dock_mapping_follows_terminal_height_changes() {
        let mut tall = HitRegionList::new();
        tall.mark(Hit::at_screen(7, 0, 6).cols(0, 4));
        let mut tall_transcript = vec![String::new(); 6];
        let mut tall_dock = vec!["d0".to_string(), "d1".to_string()];
        apply_hover_tint(
            &mut tall_transcript,
            &mut tall_dock,
            tint_view(0, 6),
            &tall,
            7,
        );
        assert!(
            tall_dock[0].contains("\x1b[1m"),
            "height 8 (6 + 2): dock starts at screen row 6; got {:?}",
            tall_dock[0]
        );
        assert_eq!(tall_dock[1], "d1", "the second dock row stays plain");

        let mut short = HitRegionList::new();
        short.mark(Hit::at_screen(7, 0, 4).cols(0, 4));
        let mut short_transcript = vec![String::new(); 4];
        let mut short_dock = vec!["e0".to_string(), "e1".to_string()];
        apply_hover_tint(
            &mut short_transcript,
            &mut short_dock,
            tint_view(0, 4),
            &short,
            7,
        );
        assert!(
            short_dock[0].contains("\x1b[1m"),
            "height 6 (4 + 2): dock starts at screen row 4; got {:?}",
            short_dock[0]
        );
    }

    #[test]
    fn chrome_region_on_a_dock_row_bolds_the_dock_line() {
        let mut list = HitRegionList::new();
        list.mark(Hit::at_cell(21, 0, 5).cols(0, 9).space(HitSpace::Chrome));
        let mut transcript = vec!["t0".to_string(), "t1".to_string(), "t2".to_string()];
        let mut dock = vec!["queue0".to_string(), "queue1".to_string()];
        apply_hover_tint(&mut transcript, &mut dock, tint_view(0, 4), &list, 21);
        assert!(
            dock[1].contains("\x1b[1m"),
            "a chrome hit past transcript_rows lands on dock row 1; got {:?}",
            dock[1]
        );
        assert_eq!(dock[0], "queue0");
        assert!(
            transcript.iter().all(|l| !l.contains("\x1b[1m")),
            "the out-of-band chrome hit must not touch transcript rows: {transcript:?}"
        );
    }

    #[test]
    fn region_at_resolves_dock_region_on_screen_absolute_row() {
        let mut list = HitRegionList::new();
        list.mark(Hit::at_screen(42, 2, 9).cols(0, 6));
        let region = list
            .region_at(3, 9, 0, 4, 0)
            .expect("dock hit must resolve with screen_row beyond transcript_rows");
        assert_eq!((region.id, region.space), (42, HitSpace::Dock));
        assert_eq!(
            list.region_at(3, 9, 0, 0, 0).map(|r| r.id),
            Some(42),
            "transcript_rows = 0 must not gate a dock hit"
        );
    }

    #[test]
    fn content_offset_maps_painted_rows_and_skips_padding() {
        let mut list = HitRegionList::new();
        list.mark(Hit::on_line(1, 0).cols(0, 5));
        list.mark(Hit::at_cell(2, 1, 0).cols(1, 2));
        list.mark(Hit::at_screen(3, 2, 0).cols(2, 3));
        list.mark(Hit::on_line(4, 1).cols(0, 5).capturing());

        assert_eq!(
            list.hit_at_with_offset(1, 6, 0, 8, 6),
            Some(1),
            "painted row 6 maps to content row 0"
        );
        assert_eq!(
            list.hit_at_with_offset(1, 5, 0, 8, 6),
            None,
            "padding row 5 must not hit content"
        );
        assert_eq!(
            list.hit_at_with_offset(1, 7, 0, 8, 6),
            Some(4),
            "painted row 7 maps to content row 1"
        );
        assert_eq!(
            list.hit_at_with_offset(1, 0, 0, 8, 6),
            Some(2),
            "Viewport hits stay screen-space and ignore content_offset"
        );
        assert_eq!(
            list.hit_at_with_offset(2, 0, 0, 8, 6),
            Some(3),
            "Dock hits stay screen-space and ignore content_offset"
        );
        assert_eq!(
            list.capturing_at_with_offset(1, 7, 0, 8, 6),
            Some(4),
            "capturing content row 1 resolves at painted row 7"
        );
        assert_eq!(
            list.capturing_at_with_offset(1, 6, 0, 8, 6),
            None,
            "content row 0 is not capturing"
        );
    }

    #[test]
    fn hover_row_source_covers_every_hit_space() {
        let content = HitRegion::new(1, 6, 0, 4);
        assert!(matches!(
            hover_row_source(&content, 0, tint_view(4, 8)),
            HoverRowSource::Transcript(2)
        ));
        assert!(
            matches!(
                hover_row_source(&content, 1, tint_view(4, 8)),
                HoverRowSource::Transcript(3)
            ),
            "tall content regions advance one row per offset"
        );
        assert!(
            matches!(
                hover_row_source(&content, 0, tint_view(7, 8)),
                HoverRowSource::Offscreen
            ),
            "content scrolled above scroll_top has no visible row"
        );
        let viewport = Hit::at_cell(2, 0, 3).into_region();
        assert!(
            matches!(
                hover_row_source(&viewport, 0, tint_view(40, 8)),
                HoverRowSource::Transcript(3)
            ),
            "viewport rows ignore scroll_top"
        );
        assert!(
            matches!(
                hover_row_source(&viewport, 0, tint_view(0, 3)),
                HoverRowSource::Offscreen
            ),
            "a viewport row past the transcript band is not drawn"
        );
        let chrome_on_screen = Hit::at_cell(3, 0, 5).space(HitSpace::Chrome).into_region();
        assert!(
            matches!(
                hover_row_source(&chrome_on_screen, 0, tint_view(0, 8)),
                HoverRowSource::Transcript(5)
            ),
            "chrome inside the transcript band stays on screen rows"
        );
        assert!(
            matches!(
                hover_row_source(&chrome_on_screen, 0, tint_view(0, 4)),
                HoverRowSource::Dock(1)
            ),
            "chrome past transcript_rows falls through to dock row mapping"
        );
        let dock = Hit::at_screen(4, 0, 2).into_region();
        assert!(
            matches!(
                hover_row_source(&dock, 0, tint_view(0, 0)),
                HoverRowSource::Dock(2)
            ),
            "dock rows map by absolute screen row"
        );
    }

    #[test]
    fn hover_tint_skips_content_rows_scrolled_above_view() {
        let mut list = HitRegionList::new();
        list.push(HitRegion::new(1, 2, 0, 4).with_height(3));
        let mut fully_scrolled = vec!["kept".to_string()];
        apply_hover_tint(&mut fully_scrolled, &mut [], tint_view(5, 8), &list, 1);
        assert_eq!(
            fully_scrolled[0], "kept",
            "a region fully above scroll_top must not tint anything"
        );
        let mut partially_visible = vec!["row0".to_string()];
        apply_hover_tint(&mut partially_visible, &mut [], tint_view(3, 8), &list, 1);
        assert!(
            partially_visible[0].contains("\x1b[1m"),
            "the visible tail of a tall region must still tint, got {:?}",
            partially_visible[0]
        );
    }

    #[test]
    fn hit_space_strum_roundtrip() {
        assert_eq!(HitSpace::Content.as_str(), "Content");
        assert_eq!("Viewport".parse::<HitSpace>().unwrap(), HitSpace::Viewport);
        assert_eq!(HitSpace::Dock.as_str(), "Dock");
        assert_eq!("Dock".parse::<HitSpace>().unwrap(), HitSpace::Dock);
    }

    #[test]
    fn host_on_line_follows_live_scroll() {
        let mut list = HitRegionList::new();
        list.mark(Hit::on_line(7, 5).cols(0, 4));
        assert_eq!(list.hit_at(1, 5, 0, 8), Some(7));
        assert_eq!(list.hit_at(1, 5, 3, 8), None);
        assert_eq!(list.hit_at(1, 2, 3, 8), Some(7));
    }

    #[test]
    fn host_at_cell_stays_on_screen_when_scrolled() {
        let mut list = HitRegionList::new();
        list.mark(Hit::at_cell(11, 1, 0));
        assert_eq!(
            list.hit_at(1, 0, 0, 8),
            Some(11),
            "viewport hit at screen (1,0)"
        );
        assert_eq!(
            list.hit_at(1, 0, 12, 8),
            Some(11),
            "same screen cell must keep the id after scroll"
        );
        assert_eq!(
            list.hit_at(1, 2, 12, 8),
            None,
            "a different screen row must miss"
        );
    }

    #[test]
    fn stale_capture_is_reclaimed_on_new_down() {
        let mut pipe = PointerPipeline::default();
        pipe.regions_mut()
            .push(HitRegion::new(4, 0, 0, 6).capturing());
        let down = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        assert!(down.skip_selection);
        assert!(pipe.capture_latched());
        pipe.capture = Some(Instant::now() - CAPTURE_STALE - Duration::from_millis(1));
        let retry = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 20, 5),
            view(0),
        );
        assert!(
            !retry.skip_selection,
            "a lost Up MUST NOT swallow later clicks forever"
        );
        assert!(!pipe.capture_latched());
    }

    #[test]
    fn set_phase_clears_pending_click() {
        let mut pipe = PointerPipeline::default();
        pipe.set_phase(PointerClickPhase::DownSwallow);
        pipe.regions_mut()
            .push(Hit::at_cell(9, 1, 0).cols(0, 6).into_region());
        let down = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        assert!(down.skip_selection);
        assert_eq!(pipe.peek_click(), Some(9));
        pipe.set_phase(PointerClickPhase::UpIfEmptySelection);
        assert_eq!(
            pipe.take_click(),
            None,
            "phase rewrite MUST drop the stale pending click"
        );
    }

    #[test]
    fn up_clears_down_cell_and_drag_state() {
        let mut pipe = PointerPipeline::default();
        pipe.regions_mut()
            .push(HitRegion::new(4, 0, 0, 6).capturing());
        let _ = pipe.on_mouse(
            &mouse(MouseEventKind::Down(MouseButton::Left), 1, 0),
            view(0),
        );
        let _ = pipe.on_mouse(
            &mouse(MouseEventKind::Drag(MouseButton::Left), 5, 1),
            view(0),
        );
        assert!(pipe.dragged);
        let _ = pipe.on_mouse(&mouse(MouseEventKind::Up(MouseButton::Left), 5, 1), view(0));
        assert!(!pipe.dragged);
        assert!(pipe.down_cell.is_none());
    }
}
