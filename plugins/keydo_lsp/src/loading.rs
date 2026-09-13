//! A small floating panel that says a language server is still getting ready.
//!
//! It reads the same server states the statusline does, and shows only the servers that are
//! not ready yet — so it is empty, and therefore invisible, the moment they all are. The
//! spinner animates on a tick the widget schedules for itself and stops scheduling once
//! nothing is loading.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::PluginResult;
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
/// Every row is a label and a bar under it.
const ROW_HEIGHT: u16 = 2;

/// Advances the spinner. Carries nothing: what is drawn comes from the shared server states.
pub struct LoadingTick;

impl KeydoEvent for LoadingTick {
    type Payload = ();
}

/// One server's entry in the panel.
struct Row {
    name: String,
    /// What the server says it is doing, when it says.
    title: Option<String>,
    /// How far along, when the server reports it. `$/progress` makes this optional and plenty
    /// of servers never send it, so the bar has to mean something either way.
    percentage: Option<u32>,
}

pub struct LoadingWidget {
    frame: usize,
    /// Whether a ticker thread is already running for this widget. One is enough, and one is
    /// all there should ever be: two would animate at twice the rate and redraw twice as often.
    ticking: Arc<AtomicBool>,
}

impl LoadingWidget {
    pub fn new() -> Self {
        Self { frame: 0, ticking: Arc::new(AtomicBool::new(false)) }
    }

    /// The servers still getting ready, in the order the statusline lists them.
    fn rows() -> Vec<Row> {
        rows_from(status().worst_by_name())
    }

    pub fn on_status_changed(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        self.start_ticking(ctx);
        Ok(())
    }

    pub fn on_tick(&mut self, _payload: &(), _ctx: &mut dyn ExecutionContext) -> PluginResult {
        self.frame = self.frame.wrapping_add(1);
        Ok(())
    }

    /// Runs the spinner while something is loading, and not a frame longer.
    ///
    /// A tick is what makes the main loop redraw, so one that kept arriving after the servers
    /// settled would have the editor redrawing an idle screen ten times a second forever.
    fn start_ticking(&mut self, ctx: &mut dyn ExecutionContext) {
        if Self::rows().is_empty() {
            return;
        }
        if self.ticking.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err()
        {
            return;
        }
        let ticking = Arc::clone(&self.ticking);
        let dispatch = ctx.dispatch().clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(TICK);
                if Self::rows().is_empty() {
                    // Give the flag up before the last look, so a server that starts loading
                    // in the gap either finds it clear and starts its own ticker or is caught
                    // by this one below. Clearing it afterwards could lose both.
                    ticking.store(false, Ordering::Release);
                    if Self::rows().is_empty() {
                        return;
                    }
                    if ticking
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        return;
                    }
                }
                dispatch.dispatch_event::<LoadingTick>(());
            }
        });
    }
}

impl Default for LoadingWidget {
    fn default() -> Self {
        Self::new()
    }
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
            Row { name, title: Some(activity.title.clone()), percentage: activity.percentage }
        }
        _ => Row { name, title: None, percentage: None },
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

/// `name    stage   52%`, with the stage trimmed to whatever is left between the two.
fn label(row: &Row, width: usize) -> Line<'static> {
    let percentage = row.percentage.map(|p| format!("{}%", p.min(100))).unwrap_or_default();
    let mut left = row.name.clone();
    if let Some(title) = &row.title {
        left.push_str("  ");
        left.push_str(title);
    }
    let room = width.saturating_sub(percentage.chars().count() + 1);
    if left.chars().count() > room {
        left = left.chars().take(room.saturating_sub(1)).chain(['…']).collect();
    }
    let gap = width.saturating_sub(left.chars().count() + percentage.chars().count());
    Line::from(vec![Span::raw(left), Span::raw(" ".repeat(gap)), Span::raw(percentage)])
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
        if rows.is_empty() || area.height == 0 {
            return;
        }

        let theme = ctx.runtime().theme();
        let accent = theme.get("ui.notification.info");
        let text_style = theme.get("ui.notification.text");
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(accent);
        let inner = block.inner(area);
        block.render(area, buf);
        let width = inner.width as usize;
        if width == 0 {
            return;
        }

        let mut lines: Vec<Line> = Vec::with_capacity(rows.len() * ROW_HEIGHT as usize);
        for row in rows {
            lines.push(label(&row, width));
            let mut spans = Vec::new();
            let mut at = 0;
            for filled in fill(width, row.percentage, self.frame).spans() {
                spans.push(Span::styled(TRACK.to_string().repeat(filled.start - at), text_style));
                spans.push(Span::styled(FILLED.to_string().repeat(filled.len()), accent));
                at = filled.end;
            }
            spans.push(Span::styled(TRACK.to_string().repeat(width - at), text_style));
            lines.push(Line::from(spans));
        }
        Paragraph::new(lines).style(text_style).render(inner, buf);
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
    let wanted = (rows as u16).saturating_mul(ROW_HEIGHT).saturating_add(2);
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

        assert_eq!(area.height, ROW_HEIGHT + 2, "a label and a bar, plus the border");
        assert_eq!(area.y + area.height, full().height - BOTTOM_MARGIN, "clear of the status line");
        assert_eq!(area.x + area.width, full().width, "flush right");
    }

    #[test]
    fn a_second_server_makes_the_panel_taller_not_wider() {
        let one = area_for(1, full());
        let two = area_for(2, full());

        assert_eq!(two.height, one.height + ROW_HEIGHT);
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
        assert_eq!(rows[1].percentage, Some(42));
        assert_eq!(rows[1].title.as_deref(), Some("Indexing"));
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

    fn rendered(line: &Line<'_>) -> String {
        line.spans.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn the_label_puts_the_percentage_on_the_right() {
        let row = Row {
            name: "rust-analyzer".into(),
            title: Some("Indexing".into()),
            percentage: Some(52),
        };
        let line = rendered(&label(&row, 30));
        assert_eq!(line, "rust-analyzer  Indexing    52%");
        assert_eq!(line.chars().count(), 30);
    }

    #[test]
    fn a_label_too_long_for_the_panel_is_trimmed_not_wrapped() {
        let row = Row {
            name: "rust-analyzer".into(),
            title: Some("Building compile-time-deps".into()),
            percentage: Some(7),
        };
        let line = rendered(&label(&row, 24));
        assert_eq!(line.chars().count(), 24, "one line, exactly the width");
        assert!(line.ends_with("7%"), "the number survives the trim: {line}");
        assert!(line.contains('…'), "and the text says it was trimmed: {line}");
    }

    #[test]
    fn a_stage_with_no_percentage_leaves_the_right_empty() {
        let row = Row { name: "gopls".into(), title: None, percentage: None };
        assert_eq!(rendered(&label(&row, 12)), "gopls       ");
    }
}
