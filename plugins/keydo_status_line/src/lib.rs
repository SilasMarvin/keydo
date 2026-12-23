//! A composable status line.

use std::sync::Arc;

use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::theme::ui;
use keydo_core::tui::widget::DockPosition;
use keydo_core::tui::widget::RenderOnly;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::document::CursorLocation;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::WindowOpened;

/// The boxed render function backing a [`Segment`].
type SegmentFn = Box<dyn Fn(Ctx<'_, InWindow>) -> Option<Line<'static>> + Send + Sync>;

/// One piece of the status line: a function of the render context producing styled
/// text, or `None` to render nothing this frame. A `&str`/`String`/`Line` coerces
/// into a constant segment, so literals (separators, spacing) sit alongside dynamic
/// segments with no ceremony.
pub struct Segment(SegmentFn);

impl Segment {
    pub fn new(
        f: impl Fn(Ctx<'_, InWindow>) -> Option<Line<'static>> + Send + Sync + 'static,
    ) -> Self {
        Self(Box::new(f))
    }

    fn render(&self, ctx: Ctx<'_, InWindow>) -> Option<Line<'static>> {
        (self.0)(ctx)
    }
}

impl From<&str> for Segment {
    fn from(text: &str) -> Self {
        let text = text.to_owned();
        Segment::new(move |_| Some(Line::from(text.clone())))
    }
}

impl From<String> for Segment {
    fn from(text: String) -> Self {
        Segment::new(move |_| Some(Line::from(text.clone())))
    }
}

impl From<Line<'static>> for Segment {
    fn from(line: Line<'static>) -> Self {
        Segment::new(move |_| Some(line.clone()))
    }
}

// Two tiers: `*_text` returns the raw datum to style yourself; the zero-arg
// segment fns (`mode`, `file_name`, ...) are the unstyled defaults.

/// Where an editor's cursor is, and how far through the document that puts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorReadout {
    /// 1-based cursor row.
    pub row: usize,
    /// 1-based cursor column.
    pub col: usize,
    /// How far the cursor line sits through the document: 0 on the first line,
    /// 100 on the last. A single-line document reads 100.
    pub position_percentage: usize,
}

/// The cursor position of the window's main editor, and how far through the
/// document it sits.
///
/// Deliberately the *main* widget rather than the focused one: the status line
/// describes the window's document, so the readout should hold steady while a
/// picker or palette has focus.
pub fn cursor_readout(ctx: Ctx<'_, InWindow>) -> Option<CursorReadout> {
    let location = ctx.read_main::<Editor>()?.document().cursor_location();
    let CursorLocation { coords, last_content_line, .. } = location;

    Some(CursorReadout {
        row: coords.row + 1,
        col: coords.col + 1,
        position_percentage: position_percentage(coords.row, last_content_line),
    })
}

/// How far `row` sits through a document whose last content line is
/// `last_content_line`: 0 on the first line, 100 on the last. Clamped, since the
/// cursor can sit past the last content line on the blank line a trailing
/// newline leaves. Divides to `None` only for a single-line document, whose one
/// line is also its last.
fn position_percentage(row: usize, last_content_line: usize) -> usize {
    (row * 100).checked_div(last_content_line).map_or(100, |percent| percent.min(100))
}

/// The focused widget's mode title (e.g. `Normal`).
pub fn mode_text(ctx: Ctx<'_, InWindow>) -> &'static str {
    ctx.focused_widget().mode().title()
}

/// The focused buffer's name: the path relative to the active workspace root
/// (e.g. `src/main.rs`), or the buffer name for scratch buffers. `None` when
/// there is no active buffer. The raw datum behind [`file_name`].
pub fn file_name_text(ctx: Ctx<'_, InWindow>) -> Option<String> {
    let buffer_id = ctx.active_buffer_id()?;
    let buffer_arc = ctx.buffers().get(buffer_id)?;
    let buffer = buffer_arc.read();
    Some(buffer.source().display_name(ctx.active_root()).into_owned())
}

/// Whether the focused buffer has unsaved changes. The raw datum behind [`modified`].
pub fn modified_flag(ctx: Ctx<'_, InWindow>) -> bool {
    ctx.active_buffer_id()
        .and_then(|buffer_id| ctx.buffers().get(buffer_id))
        .is_some_and(|buffer| buffer.read().is_modified())
}

/// The keys typed so far in a multi-key sequence, empty when idle
pub fn pending_keys_text(ctx: Ctx<'_, InWindow>) -> String {
    ctx.pending_keys().to_string()
}

/// The theme's style for the bar: [`ui::STATUSLINE`], or [`ui::STATUSLINE_INACTIVE`] while the
/// window's terminal does not have focus.
pub fn bar_style(ctx: Ctx<'_, InWindow>) -> Style {
    let key = if ctx.is_window_active() { ui::STATUSLINE } else { ui::STATUSLINE_INACTIVE };
    ctx.runtime().theme().get(key)
}

/// The theme's style for a block naming the focused widget's mode. No block stands out in an
/// inactive window, where this is [`bar_style`].
pub fn mode_style(ctx: Ctx<'_, InWindow>) -> Style {
    if ctx.is_window_active() { ctx.runtime().theme().mode(mode_text(ctx)) } else { bar_style(ctx) }
}

/// The theme's style for a block that stands out in every mode, [`ui::STATUSLINE_MODE`]; in an
/// inactive window, [`bar_style`].
pub fn accent_style(ctx: Ctx<'_, InWindow>) -> Style {
    if ctx.is_window_active() {
        ctx.runtime().theme().get(ui::STATUSLINE_MODE)
    } else {
        bar_style(ctx)
    }
}

/// The style for text in the accent's color on the bar, which is the background of
/// [`ui::STATUSLINE_MODE`]; in an inactive window, the bar's own text color.
pub fn accent_text_style(ctx: Ctx<'_, InWindow>) -> Style {
    let accent = ctx.is_window_active().then(|| accent_style(ctx).bg).flatten();
    Style { fg: accent, ..Style::default() }
}

/// The builtin mode indicator (e.g. `Normal`), unstyled.
pub fn mode() -> Segment {
    Segment::new(|ctx| Some(Line::from(mode_text(ctx))))
}

/// The builtin file-name indicator for the focused buffer, unstyled.
pub fn file_name() -> Segment {
    Segment::new(|ctx| file_name_text(ctx).map(Line::from))
}

/// The builtin unsaved-changes marker, ` [+]`, unstyled — nothing when saved.
pub fn modified() -> Segment {
    Segment::new(|ctx| modified_flag(ctx).then(|| Line::from(" [+]")))
}

/// The builtin pending-keys indicator, unstyled — nothing when idle.
pub fn pending_keys() -> Segment {
    Segment::new(|ctx| {
        let pending = pending_keys_text(ctx);
        (!pending.is_empty()).then(|| Line::from(pending))
    })
}

#[derive(Clone, Copy)]
enum Region {
    Left,
    Center,
    Right,
}

/// Resolves the bar's background for a frame. A function of the render context
/// like [`Segment`], so the background can follow the theme rather than being
/// frozen at config time.
type BackgroundFn = Box<dyn Fn(Ctx<'_, InWindow>) -> Style + Send + Sync>;

struct StatusLineLayout {
    left: Vec<Segment>,
    center: Vec<Segment>,
    right: Vec<Segment>,
    /// Painted across the whole bar before any segment.
    background: BackgroundFn,
}

impl Default for StatusLineLayout {
    fn default() -> Self {
        Self {
            left: Vec::new(),
            center: Vec::new(),
            right: Vec::new(),
            background: Box::new(bar_style),
        }
    }
}

impl StatusLineLayout {
    fn region_mut(&mut self, region: Region) -> &mut Vec<Segment> {
        match region {
            Region::Left => &mut self.left,
            Region::Center => &mut self.center,
            Region::Right => &mut self.right,
        }
    }
}

/// Concatenate a region's segments into a single line, dropping the ones that
/// render nothing this frame.
fn line_for(segments: &[Segment], ctx: Ctx<'_, InWindow>) -> Line<'static> {
    let mut spans = Vec::new();
    for segment in segments {
        if let Some(line) = segment.render(ctx) {
            spans.extend(line.spans);
        }
    }
    Line::from(spans)
}

struct StatusLineWidget {
    layout: Arc<StatusLineLayout>,
}

impl Renderable for StatusLineWidget {
    type Mount = RenderOnly;

    /// Lay out the three regions with a fixed priority so they never overwrite
    /// one another on a narrow terminal: the right region is anchored to the
    /// right edge and kept whole, the left region takes all the space up to it
    /// (hard-clipped if it would overflow), and the center is drawn only if it
    /// fits in the gap that's actually left between them — otherwise it's
    /// dropped. Smart truncation of an individual segment (e.g. a long path) is
    /// the segment's job, not the layout's; here we only guarantee no overlap.
    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        if area.width == 0 {
            return;
        }

        // Paint the bar background first; every region draws on top of it.
        let ctx = ctx.in_window();
        buf.set_style(area, (self.layout.background)(ctx));

        let left = line_for(&self.layout.left, ctx);
        let center = line_for(&self.layout.center, ctx);
        let right = line_for(&self.layout.right, ctx);

        // Right: anchored to the right edge, kept whole (clamped to the line).
        let right_width = (right.width() as u16).min(area.width);
        let right_x = area.x + area.width - right_width;

        // Left: everything up to where right begins; Paragraph clips to the rect.
        let left_budget = area.width - right_width;
        let left_width = (left.width() as u16).min(left_budget);
        if left_width > 0 {
            Paragraph::new(left).render(Rect { width: left_budget, ..area }, buf);
        }
        if right_width > 0 {
            Paragraph::new(right).render(Rect { x: right_x, width: right_width, ..area }, buf);
        }

        // Center: only when it fits the residual gap between left's end and
        // right's start; centered in the whole line, then nudged to stay inside
        // the gap so it can't collide.
        let center_width = center.width() as u16;
        if center_width > 0 {
            let gap_start = area.x + left_width;
            if right_x > gap_start && center_width <= right_x - gap_start {
                let ideal_x = area.x + (area.width - center_width) / 2;
                let x = ideal_x.clamp(gap_start, right_x - center_width);
                Paragraph::new(center).render(Rect { x, width: center_width, ..area }, buf);
            }
        }
    }
}

pub struct StatusLinePlugin {
    /// The layout under construction. Owned by value while the user composes the
    /// line in their config; frozen into [`Self::shared`] the first time a window
    /// opens.
    layout: StatusLineLayout,
    /// The shared, render-side copy. Built lazily on first window open and reused
    /// for every subsequent window — segments aren't `Clone`, so all windows
    /// share one immutable layout behind an `Arc`.
    shared: Option<Arc<StatusLineLayout>>,
}

impl StatusLinePlugin {
    /// An empty line — you place every segment yourself.
    pub fn new() -> Self {
        Self { layout: StatusLineLayout::default(), shared: None }
    }

    /// Append a segment (or literal string) to the left region.
    pub fn left(self, segment: impl Into<Segment>) -> Self {
        self.push(Region::Left, segment)
    }

    /// Append a segment (or literal string) to the center region.
    pub fn center(self, segment: impl Into<Segment>) -> Self {
        self.push(Region::Center, segment)
    }

    /// Append a segment (or literal string) to the right region.
    pub fn right(self, segment: impl Into<Segment>) -> Self {
        self.push(Region::Right, segment)
    }

    /// Fill the whole bar with the style `f` resolves before drawing any
    /// segment. Resolved per frame, so it can read the theme. [`bar_style`] by
    /// default; an empty style shows the editor's background through the gaps.
    pub fn background(
        mut self,
        f: impl Fn(Ctx<'_, InWindow>) -> Style + Send + Sync + 'static,
    ) -> Self {
        self.layout.background = Box::new(f);
        self
    }

    fn push(mut self, region: Region, segment: impl Into<Segment>) -> Self {
        self.layout.region_mut(region).push(segment.into());
        self
    }

    fn on_window_opened(&mut self, _: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        // Freeze the configured layout into the shared copy on first use, then
        // hand every window a clone of that `Arc`.
        let shared = self.shared.get_or_insert_with(|| Arc::new(std::mem::take(&mut self.layout)));
        let widget = StatusLineWidget { layout: Arc::clone(shared) };
        ctx.add_docked_render_only(widget, DockPosition::Bottom, 1, 100);
        Ok(())
    }
}

impl Default for StatusLinePlugin {
    /// The sane default: mode, file name and unsaved marker left, pending keys right.
    fn default() -> Self {
        Self::new()
            .left(mode())
            .left(Segment::new(|ctx| file_name_text(ctx).map(|name| format!(" | {name}").into())))
            .left(modified())
            .right(pending_keys())
    }
}

impl Plugin for StatusLinePlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keydo_core::buffer::core::Buffer;
    use keydo_core::config::EditorConfig;
    use keydo_core::plugin::deps::ratatui::style::Style;
    use keydo_core::plugin::deps::ratatui::text::Line;
    use keydo_core::plugin::deps::ratatui::text::Span;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::NoopDispatchSink;
    use keydo_core::test::runtime::Stage;
    use keydo_core::theme::ui;

    use super::*;

    #[test]
    fn the_bar_and_its_blocks_take_the_inactive_style_without_focus() {
        let buffer = Buffer::builder().from_rope("bar", "".into()).build().expect("a buffer");
        let env = runtime::env(EditorConfig::default());
        let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
        let mut plugin = StatusLinePlugin::new()
            .left(Segment::new(|ctx| Some(Line::from(Span::styled("m", mode_style(ctx))))))
            .left(Segment::new(|ctx| Some(Line::from(Span::styled("a", accent_style(ctx))))))
            .left(Segment::new(|ctx| Some(Line::from(Span::styled("t", accent_text_style(ctx))))));
        stage.handle(|ctx| plugin.on_window_opened(&(), ctx)).expect("opens");
        let style = |stage: &Stage, key| stage.read_only(|ctx| ctx.runtime().theme().get(key));
        let [bar, inactive, accent] =
            [ui::STATUSLINE, ui::STATUSLINE_INACTIVE, ui::STATUSLINE_MODE]
                .map(|key| style(&stage, key));
        let drawn = |stage: &mut Stage| {
            let (cells, _) = stage.draw_cells();
            [0, 1, 2, 79].map(|x| (cells[(x, 23)].fg, cells[(x, 23)].bg))
        };
        let colors = |style: Style| (style.fg.expect("a text color"), style.bg.expect("a fill"));

        let accent_text = (colors(accent).1, colors(bar).1);
        assert_eq!(drawn(&mut stage), [colors(accent), colors(accent), accent_text, colors(bar)]);

        stage.set_active(false);
        assert_eq!(drawn(&mut stage), [colors(inactive); 4]);
    }

    #[test]
    fn position_percentage_spans_the_document() {
        assert_eq!(position_percentage(0, 4), 0, "first line");
        assert_eq!(position_percentage(2, 4), 50, "midpoint");
        assert_eq!(position_percentage(4, 4), 100, "last line");
        assert_eq!(position_percentage(5, 4), 100, "trailing blank line clamps");
        assert_eq!(position_percentage(0, 0), 100, "single-line document");
    }
}
