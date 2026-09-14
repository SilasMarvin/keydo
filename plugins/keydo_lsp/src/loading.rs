//! A small floating panel that says a language server is still getting ready.
//!
//! It reads the same server states the statusline does, and shows only the servers that are
//! not ready yet — so it is empty, and therefore invisible, the moment they all are. Each one
//! gets its own bordered block, titled with the server's name and holding what that server is
//! doing right now.
//!
//! The animation is driven by a plain repaint on a timer, not by an event: nothing happens
//! when a frame advances, and the frame number is read off the clock rather than counted, so
//! every window's panel animates in step however their renders interleave.

use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use keydo_core::dispatch::DispatchBus;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::BorderType;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::editor::Editor;

use crate::status::State;
use crate::status::shared as status;

const WIDTH: u16 = 38;
/// The floating area is the whole window, statusline included, so leave the bottom row alone.
const BOTTOM_MARGIN: u16 = 1;
const TICK: Duration = Duration::from_millis(110);
const FILLED: char = '█';
const TRACK: char = '░';
/// How much of an indeterminate bar the moving block covers, as a fraction of its width.
const SWEEP_DIVISOR: usize = 5;
/// Two borders around a phase line and a bar.
const BLOCK_HEIGHT: u16 = 4;

/// When the editor started, so a frame number can be read off the clock.
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Which animation frame it is right now.
///
/// Time, not a counter: a counter has to be advanced by something, and the only thing that
/// would advance it is an event, which is what this whole path exists to avoid being.
fn frame() -> usize {
    (EPOCH.elapsed().as_millis() / TICK.as_millis()) as usize
}

/// One server's entry in the panel.
struct Row {
    /// The server's name, which titles its block.
    name: String,
    /// What it is doing — whatever it reports, or how far it has got if it reports nothing.
    phase: String,
    /// How far along, when the server reports it. `$/progress` makes this optional and plenty
    /// of servers never send it, so the bar has to mean something either way.
    percentage: Option<u32>,
}

#[derive(Default)]
pub struct LoadingWidget;

impl LoadingWidget {
    pub fn new() -> Self {
        Self
    }

    /// The servers still getting ready, in the order the statusline lists them.
    fn rows() -> Vec<Row> {
        rows_from(status().worst_by_name())
    }
}

/// Runs the spinner while something is loading, and not a frame longer.
///
/// One ticker for the editor rather than one per window: a repaint reaches every window, so a
/// second ticker would animate them all at twice the rate. `ticking` is what makes that "one"
/// true, and the plugin owns it.
pub fn start_ticking(dispatch: &DispatchBus, ticking: &Arc<AtomicBool>) {
    if LoadingWidget::rows().is_empty() {
        return;
    }
    if ticking.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return;
    }
    let ticking = Arc::clone(ticking);
    let dispatch = dispatch.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(TICK);
            if LoadingWidget::rows().is_empty() {
                // Give the flag up before the last look, so a server that starts loading in
                // the gap either finds it clear and starts its own ticker or is caught by this
                // one below. Clearing it afterwards could lose both.
                ticking.store(false, Ordering::Release);
                if LoadingWidget::rows().is_empty() {
                    // One last paint, or the panel stays on screen until something else
                    // happens to cause one.
                    dispatch.redraw();
                    return;
                }
                if ticking
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    return;
                }
            }
            dispatch.redraw();
        }
    });
}

/// Keeps the servers that are still getting ready. Everything the panel shows is derived
/// here, so what it draws is a function of the server states and nothing else.
fn rows_from(servers: Vec<(String, State)>) -> Vec<Row> {
    servers
        .into_iter()
        .filter(|(_, state)| state.is_loading())
        .map(|(name, state)| row(name, &state))
        .collect()
}

fn row(name: String, state: &State) -> Row {
    match state {
        State::Loading { activity: Some(activity) } => {
            Row { name, phase: activity.title.clone(), percentage: activity.percentage }
        }
        // Up, but with nothing to say yet. The distinction is worth keeping: "starting" is
        // waiting on a handshake, "loading" is a server that answered and is now working.
        State::Starting => Row { name, phase: "Starting".to_string(), percentage: None },
        _ => Row { name, phase: "Loading".to_string(), percentage: None },
    }
}

/// The filled part of a bar, left to right.
///
/// One span covers every case but a travelling block straddling the ends of the track, which
/// is two — and never more, which is why this is not a list.
#[derive(Debug, Default, PartialEq, Eq)]
struct Fill {
    left: Option<std::ops::Range<usize>>,
    right: Option<std::ops::Range<usize>>,
}

impl Fill {
    fn empty() -> Self {
        Self::default()
    }

    fn one(span: std::ops::Range<usize>) -> Self {
        if span.is_empty() {
            return Self::empty();
        }
        Self { left: Some(span), right: None }
    }

    fn split(left: std::ops::Range<usize>, right: std::ops::Range<usize>) -> Self {
        Self { left: Some(left), right: Some(right) }
    }

    /// The filled spans, in order and disjoint.
    fn spans(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.left.iter().chain(self.right.iter()).cloned()
    }
}

/// What of a bar `width` cells wide is filled on `frame`.
///
/// A stage that reports a percentage fills from the left. One that does not gets a block
/// travelling rightwards forever: it says "still working" without claiming to know how much is
/// left. The block wraps around the ends rather than snapping back, so it keeps its size and
/// its direction and there is no frame where it is missing or doubling back.
fn fill(width: usize, percentage: Option<u32>, frame: usize) -> Fill {
    if width == 0 {
        return Fill::empty();
    }
    if let Some(percentage) = percentage {
        return Fill::one(0..(width * percentage.min(100) as usize).div_ceil(100));
    }
    let span = (width / SWEEP_DIVISOR).clamp(1, width);
    if span == width {
        return Fill::one(0..width);
    }
    let start = frame % width;
    let end = start + span;
    if end <= width {
        return Fill::one(start..end);
    }
    // Off the right edge and back on at the left, in the same step.
    Fill::split(0..(end - width), start..width)
}

/// `Indexing                52%`, with the phase trimmed to whatever is left before the number.
fn label(row: &Row, width: usize) -> Line<'static> {
    let percentage = row.percentage.map(|p| format!("{}%", p.min(100))).unwrap_or_default();
    let mut phase = row.phase.clone();
    let room = width.saturating_sub(percentage.chars().count() + 1);
    if phase.chars().count() > room {
        phase = phase.chars().take(room.saturating_sub(1)).chain(['…']).collect();
    }
    let gap = width.saturating_sub(phase.chars().count() + percentage.chars().count());
    Line::from(vec![Span::raw(phase), Span::raw(" ".repeat(gap)), Span::raw(percentage)])
}

/// Where each server's block goes: stacked from the top of `area`, one [`BLOCK_HEIGHT`] each.
///
/// A panel too short for all of them shows as many as fit whole rather than clipping the last.
fn block_areas(area: Rect, rows: usize) -> Vec<Rect> {
    (0..rows)
        .map(|index| index as u16 * BLOCK_HEIGHT)
        .take_while(|offset| offset + BLOCK_HEIGHT <= area.height)
        .map(|offset| Rect { x: area.x, y: area.y + offset, width: area.width, ..area })
        .map(|rect| Rect { height: BLOCK_HEIGHT, ..rect })
        .collect()
}

/// Whether there is anything to draw.
///
/// Every window gets a panel, because a window is where one has to live, and at the moment a
/// window opens there is no telling what it will end up showing. But a window showing a picker
/// or a splash screen is not showing code being analysed, and telling its user about an
/// analyzer they did not invoke is noise — the file picker opening its own pane and reporting
/// rust-analyzer's progress is the case that made this obvious.
fn shows(main_is_an_editor: bool, loading: usize) -> bool {
    main_is_an_editor && loading > 0
}

impl Renderable for LoadingWidget {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let rows = Self::rows();
        // Decided here rather than in `floating_area`, which is handed a rectangle and
        // nothing else. A floating widget that paints nothing is invisible, so claiming an
        // area and declining to use it costs only the claim.
        if !shows(ctx.window().main_ref::<Editor>().is_some(), rows.len()) {
            return;
        }
        let theme = ctx.runtime().theme();
        let accent = theme.get("ui.notification.info");
        let text_style = theme.get("ui.notification.text");
        let frame = frame();

        for (row, slot) in rows.iter().zip(block_areas(area, rows.len())) {
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(accent)
                // Padded, so the name is not welded to the corner of the box.
                .title(Span::styled(format!(" {} ", row.name), accent));
            let inner = block.inner(slot);
            block.render(slot, buf);
            let width = inner.width as usize;
            if width == 0 {
                continue;
            }

            let mut spans = Vec::new();
            let mut at = 0;
            for filled in fill(width, row.percentage, frame).spans() {
                spans.push(Span::styled(TRACK.to_string().repeat(filled.start - at), text_style));
                spans.push(Span::styled(FILLED.to_string().repeat(filled.len()), accent));
                at = filled.end;
            }
            spans.push(Span::styled(TRACK.to_string().repeat(width - at), text_style));

            Paragraph::new(vec![label(row, width), Line::from(spans)])
                .style(text_style)
                .render(inner, buf);
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Bottom right, sized to however many servers are loading. Zero when none is, which is how
/// the panel goes away.
fn area_for(rows: usize, full: Rect) -> Rect {
    if rows == 0 {
        return Rect { x: full.x, y: full.y, width: 0, height: 0 };
    }
    let width = full.width.min(WIDTH);
    let wanted = (rows as u16).saturating_mul(BLOCK_HEIGHT);
    let height = wanted.min(full.height.saturating_sub(BOTTOM_MARGIN));
    let x = full.x + full.width.saturating_sub(width);
    let y = full.y + full.height.saturating_sub(height + BOTTOM_MARGIN);
    Rect { x, y, width, height }
}

impl Floatable for LoadingWidget {
    fn floating_area(&self, full: Rect) -> Rect {
        area_for(Self::rows().len(), full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::Activity;

    fn full() -> Rect {
        Rect { x: 0, y: 0, width: 120, height: 40 }
    }

    /// A picker or a splash screen is not showing code, and an analyzer its user never
    /// invoked is not their business. The file picker opens a pane of its own, which is how
    /// this turned up.
    #[test]
    fn only_a_window_showing_code_reports_an_analyzer() {
        assert!(shows(true, 1), "an editor with a server loading");
        assert!(!shows(false, 1), "a picker, with the same server loading");
        assert!(!shows(true, 0), "an editor with nothing loading");
    }

    /// The panel is only there while something is loading; a ready server leaves nothing to
    /// draw, and an area of nothing is how it goes away.
    #[test]
    fn nothing_loading_gives_the_panel_no_area() {
        let area = area_for(0, full());

        assert_eq!(area.height, 0);
        assert_eq!(area.width, 0);
    }

    #[test]
    fn the_panel_sits_above_the_status_line_on_the_right() {
        let area = area_for(1, full());

        assert_eq!(area.height, BLOCK_HEIGHT, "one bordered block");
        assert_eq!(area.y + area.height, full().height - BOTTOM_MARGIN, "clear of the status line");
        assert_eq!(area.x + area.width, full().width, "flush right");
    }

    #[test]
    fn a_second_server_makes_the_panel_taller_not_wider() {
        let one = area_for(1, full());
        let two = area_for(2, full());

        assert_eq!(two.height, one.height + BLOCK_HEIGHT);
        assert_eq!(two.width, one.width);
        assert_eq!(two.y + two.height, one.y + one.height, "both still clear the status line");
    }

    /// A window too short for every server still has to leave the status line alone.
    #[test]
    fn the_panel_never_grows_into_the_status_line() {
        let cramped = Rect { x: 0, y: 0, width: 40, height: 6 };

        let area = area_for(8, cramped);

        assert!(area.y + area.height <= cramped.height - BOTTOM_MARGIN);
    }

    /// Each server gets its own block, stacked downwards and the full width of the panel.
    #[test]
    fn every_server_gets_its_own_block() {
        let areas = block_areas(area_for(3, full()), 3);

        assert_eq!(areas.len(), 3);
        for pair in areas.windows(2) {
            assert_eq!(pair[1].y, pair[0].y + BLOCK_HEIGHT, "stacked, not overlapping");
            assert_eq!(pair[1].width, pair[0].width);
        }
        assert!(areas.iter().all(|rect| rect.height == BLOCK_HEIGHT));
    }

    /// A panel clamped by a short window must not draw a block with its bottom border cut off:
    /// a half-drawn box reads as a rendering fault rather than as a small panel.
    #[test]
    fn a_block_that_does_not_fit_whole_is_left_out() {
        let cramped = Rect { x: 0, y: 0, width: 40, height: 8 };

        let panel = area_for(4, cramped);
        let areas = block_areas(panel, 4);

        assert!(areas.len() < 4, "not all four fit in {} rows", panel.height);
        for rect in &areas {
            assert!(rect.y + rect.height <= panel.y + panel.height);
        }
    }

    #[test]
    fn only_the_servers_that_are_still_getting_ready_are_listed() {
        let servers = vec![
            ("done".to_string(), State::Ready),
            ("broken".to_string(), State::Failed("no manifest".into())),
            ("waking".to_string(), State::Starting),
            (
                "working".to_string(),
                State::Loading {
                    activity: Some(Activity { title: "Indexing".into(), percentage: Some(42) }),
                },
            ),
        ];

        let rows = rows_from(servers);

        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["waking", "working"], "ready and failed are not loading");
        assert_eq!(rows[0].percentage, None, "nothing reported yet");
        assert_eq!(rows[0].phase, "Starting");
        assert_eq!(rows[1].percentage, Some(42));
        assert_eq!(rows[1].phase, "Indexing");
    }

    /// Renders a bar the way the widget does, so a test reads what the user sees.
    fn bar(width: usize, percentage: Option<u32>, frame: usize) -> String {
        let mut cells = vec![TRACK; width];
        for span in fill(width, percentage, frame).spans() {
            for cell in &mut cells[span] {
                *cell = FILLED;
            }
        }
        cells.into_iter().collect()
    }

    /// A bar for a stage that says how far along it is.
    #[test]
    fn a_reported_percentage_fills_the_bar_from_the_left() {
        assert_eq!(bar(10, Some(0), 0), "░░░░░░░░░░");
        assert_eq!(bar(10, Some(50), 0), "█████░░░░░");
        assert_eq!(bar(10, Some(100), 0), "██████████");
    }

    /// Anything the server reports as started is worth a cell, so 1% never reads as nothing.
    #[test]
    fn a_barely_started_stage_still_shows() {
        assert_eq!(bar(10, Some(1), 0), "█░░░░░░░░░");
    }

    #[test]
    fn a_percentage_past_the_end_is_clamped_rather_than_overflowing() {
        assert_eq!(bar(10, Some(250), 0), "██████████");
    }

    /// `$/progress` makes the percentage optional and plenty of servers never send one. That
    /// stage still has to look like it is working.
    #[test]
    fn a_stage_with_no_percentage_moves_a_block_rightwards() {
        assert_eq!(bar(10, None, 0), "██░░░░░░░░");
        assert_eq!(bar(10, None, 1), "░██░░░░░░░");
        assert_eq!(bar(10, None, 2), "░░██░░░░░░");
    }

    /// The block leaves at the right and arrives at the left in the same step. It never
    /// doubles back, and there is no frame where the bar is empty or the block is short.
    #[test]
    fn the_block_wraps_around_the_end_rather_than_reversing() {
        assert_eq!(bar(10, None, 8), "░░░░░░░░██");
        assert_eq!(bar(10, None, 9), "█░░░░░░░░█");
        assert_eq!(bar(10, None, 10), "██░░░░░░░░", "back to where it started, still rightwards");
    }

    #[test]
    fn the_travelling_block_keeps_its_size_and_never_runs_past_the_end() {
        let width = 23;
        let cells = |frame| fill(width, None, frame).spans().map(|span| span.len()).sum::<usize>();
        let span = cells(0);
        assert!(span > 0 && span < width, "a block, not the whole bar and not nothing");

        for frame in 0..width * 3 {
            let filled = fill(width, None, frame);
            assert_eq!(cells(frame), span, "frame {frame} changed size");
            let spans: Vec<_> = filled.spans().collect();
            for range in &spans {
                assert!(range.end <= width, "frame {frame} ran past the end");
            }
            for pair in spans.windows(2) {
                assert!(pair[0].end <= pair[1].start, "frame {frame} overlaps: {spans:?}");
            }
        }
    }

    #[test]
    fn a_bar_with_no_room_asks_for_nothing() {
        assert_eq!(fill(0, Some(50), 0), Fill::empty());
        assert_eq!(fill(0, None, 3), Fill::empty());
    }

    /// The animation runs off the clock, so two panels rendered a moment apart are on the
    /// same frame and a panel that is not re-rendered does not fall behind.
    #[test]
    fn the_frame_comes_from_elapsed_time() {
        let first = frame();
        std::thread::sleep(TICK * 2);

        let later = frame();

        assert!(later > first, "{first} then {later} after two ticks");
    }

    fn rendered(line: &Line<'_>) -> String {
        line.spans.iter().map(|span| span.content.as_ref()).collect()
    }

    /// The name is the block's title, so the line inside is the phase and the number.
    #[test]
    fn the_label_puts_the_percentage_on_the_right() {
        let row =
            Row { name: "rust-analyzer".into(), phase: "Indexing".into(), percentage: Some(52) };
        let line = rendered(&label(&row, 30));
        assert_eq!(line, "Indexing                   52%");
        assert_eq!(line.chars().count(), 30);
    }

    #[test]
    fn a_label_too_long_for_the_panel_is_trimmed_not_wrapped() {
        let row = Row {
            name: "rust-analyzer".into(),
            phase: "Building compile-time-deps for the workspace".into(),
            percentage: Some(7),
        };
        let line = rendered(&label(&row, 24));
        assert_eq!(line.chars().count(), 24, "one line, exactly the width");
        assert!(line.ends_with("7%"), "the number survives the trim: {line}");
        assert!(line.contains('…'), "and the text says it was trimmed: {line}");
    }

    #[test]
    fn a_stage_with_no_percentage_leaves_the_right_empty() {
        let row = Row { name: "gopls".into(), phase: "Loading".into(), percentage: None };
        assert_eq!(rendered(&label(&row, 12)), "Loading     ");
    }
}
