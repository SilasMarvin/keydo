//! Movements and reads measured against what a frame draws, with layout providers putting
//! inline text and virtual lines into the text.

use std::sync::Arc;

use parking_lot::Mutex;
use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::Span;
use ropey::Rope;

use crate::attachment::Lifetime;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::catalog::Catalogs;
use crate::config::EditorConfig;
use crate::config::GlobalConfig;
use crate::config::SoftWrapConfig;
use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::Global;
use crate::context::InWindow;
use crate::context::Of;
use crate::context::RuntimeEnv;
use crate::graphemes::next_grapheme_boundary;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::movement::bracket::matching_bracket;
use crate::plugin::Plugin;
use crate::plugin::registrar::PluginRegistrar;
use crate::provider::Registry;
use crate::provider::RenderTables;
use crate::register_mode;
use crate::selection::Selection;
use crate::test::runtime;
use crate::test::runtime::NoopDispatchSink;
use crate::test::runtime::Stage;
use crate::test::runtime::set_up;
use crate::theme::StyleKey;
use crate::theme::TERMINAL;
use crate::theme::Theme;
use crate::theme::ui;
use crate::tui::widget::Floatable;
use crate::tui::widget::FloatingEntry;
use crate::tui::widget::FloatingFocusEntry;
use crate::tui::widget::FloatingRenderOnlyEntry;
use crate::tui::widget::Focus;
use crate::tui::widget::Focusable;
use crate::tui::widget::RenderOnly;
use crate::tui::widget::Renderable;
use crate::tui::widget::WidgetId;
use crate::tui::widget::document::ViewAlign;
use crate::tui::widget::document::ViewPosition;
use crate::tui::widget::document::decoration::DecorationProvider;
use crate::tui::widget::document::decoration::DecorationSink;
use crate::tui::widget::document::decoration::Visible;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::gutter::GutterItem;
use crate::tui::widget::document::gutter::GutterLine;
use crate::tui::widget::document::gutter::GutterLines;
use crate::tui::widget::document::gutter::GutterRenderer;
use crate::tui::widget::document::layout::LayoutProvider;
use crate::tui::widget::document::layout::LayoutSink;
use crate::tui::widget::document::layout::VirtualLine;
use crate::tui::widget::document::provider::DocumentView;
use crate::tui::widget::document::visible::Shown;
use crate::tui::widget::editor::Editor;
use crate::window::Window;
use crate::window::handle::Handle;

const VIRTUAL: StyleKey = ui::TEXT_MUTED;

/// Rows of `~` or of given text after lines, and text before chars, fixed for the test.
#[derive(Default)]
struct Fixed {
    rows_after: Vec<(usize, usize)>,
    line_after: Vec<(usize, &'static str)>,
    /// Rows that stay at the view's left edge however far the text is scrolled.
    pinned_after: Vec<(usize, &'static str)>,
    text_before: Vec<(usize, &'static str)>,
}

impl LayoutProvider for Fixed {
    fn layout(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        _: &TextFormat,
        sink: &mut LayoutSink,
    ) {
        for &(line, rows) in &self.rows_after {
            let lines = (0..rows).map(|_| VirtualLine::text_aligned(vec![("~".into(), VIRTUAL)]));
            sink.virtual_lines(line, lines.collect(), 0);
        }
        for &(line, text) in &self.line_after {
            sink.virtual_lines(
                line,
                vec![VirtualLine::text_aligned(vec![(text.into(), VIRTUAL)])],
                0,
            );
        }
        for &(line, text) in &self.pinned_after {
            sink.virtual_lines(
                line,
                vec![VirtualLine::view_aligned(vec![(text.into(), VIRTUAL)])],
                0,
            );
        }
        for &(char_idx, text) in &self.text_before {
            sink.inline_text(char_idx, text, VIRTUAL);
        }
    }
}

/// A `^` row under the line the cursor is on.
struct UnderCursor;

impl LayoutProvider for UnderCursor {
    fn layout(
        &self,
        _: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _: &TextFormat,
        sink: &mut LayoutSink,
    ) {
        let line = doc.text.char_to_line(doc.cursor);
        sink.virtual_lines(line, vec![VirtualLine::text_aligned(vec![("^".into(), VIRTUAL)])], 0);
    }
}

/// As wide as the line count has digits, drawing nothing.
struct LineCountWide;

impl GutterRenderer for LineCountWide {
    fn width(&self, _: Ctx<'_, Global>, _: DocumentView<'_>, lines: &GutterLines) -> u16 {
        lines.line_count.to_string().len() as u16
    }

    fn on_line(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        _: &GutterLines,
        _: &GutterLine,
        _: &mut Vec<GutterItem>,
    ) {
    }
}

/// `v` beside virtual rows and `|` beside the rest.
struct MarkVirtualRows;

impl GutterRenderer for MarkVirtualRows {
    fn width(&self, _: Ctx<'_, Global>, _: DocumentView<'_>, _: &GutterLines) -> u16 {
        1
    }

    fn on_line(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        _: &GutterLines,
        line: &GutterLine,
        items: &mut Vec<GutterItem>,
    ) {
        let mark = if line.is_virtual { "v" } else { "|" };
        items.push(GutterItem { order: 0, span: Span::raw(mark) });
    }
}

const PAINTED: Color = Color::Rgb(1, 2, 3);

/// Paints every line it is told is visible.
struct PaintVisible;

impl DecorationProvider for PaintVisible {
    fn decorate(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        visible: &Visible,
        sink: &mut DecorationSink,
    ) {
        for line in visible.lines.clone() {
            sink.line_highlight(line, Style::new().bg(PAINTED), 0);
        }
    }
}

/// Graphemes drawn in place of the text's, each on a `PAINTED` background.
struct Overlaid(Vec<(usize, &'static str)>);

impl DecorationProvider for Overlaid {
    fn decorate(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        _: &Visible,
        sink: &mut DecorationSink,
    ) {
        for &(char_idx, grapheme) in &self.0 {
            sink.overlay(char_idx, grapheme, Style::new().bg(PAINTED), 0);
        }
    }
}

/// A window showing one buffer in an editor, driven and drawn as the runner does it.
struct Screen {
    stage: Stage,
}

struct Frame {
    rows: Vec<String>,
    /// Background of the last cell of each row, which no text or cursor reaches in these tests.
    backgrounds: Vec<Color>,
    cursor: Option<(u16, u16)>,
    buf: TuiBuffer,
}

impl Screen {
    fn new(text: &str, config: EditorConfig, size: (u16, u16)) -> Self {
        Self::on(runtime::env(config), text, size)
    }

    fn on(env: RuntimeEnv, text: &str, (width, height): (u16, u16)) -> Self {
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "screen".into() },
            Rope::from_str(text),
            None,
        );
        let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
        stage.resize(width, height);
        Self { stage }
    }

    fn laid_out(mut self, provider: impl LayoutProvider + 'static) -> Self {
        self.provide(|render| render.layouts.push(Box::new(provider)));
        self
    }

    /// Runs `f` on the editor as an action runs: handed its area, mode and view, and settled
    /// after.
    fn act<R>(
        &mut self,
        f: impl FnOnce(&mut Editor, Rect, Option<ModeId>, Ctx<'_, InWindow>) -> R,
    ) -> R {
        let editor = self.stage.main::<Editor>();
        self.stage.act_on(editor, |editor, ctx| {
            let area = ctx.area().expect("the main widget is shown");
            let mode = Some(ctx.mode());
            f(editor, area, mode, ctx.read_only().in_window())
        })
    }

    fn draw(&mut self) -> Frame {
        let (buf, cursor) = self.stage.draw_cells();
        let area = buf.area;
        let rows = (0..area.height)
            .map(|y| {
                let row: String = (0..area.width).map(|x| buf[(x, y)].symbol()).collect();
                row.trim_end().to_string()
            })
            .collect();
        let backgrounds = match area.width.checked_sub(1) {
            Some(last) => (0..area.height).map(|y| buf[(last, y)].bg).collect(),
            None => Vec::new(),
        };
        Frame { rows, backgrounds, cursor: cursor.map(|info| info.primary.position), buf }
    }

    fn area(&self) -> Rect {
        self.stage.window().full()
    }

    fn resize(&mut self, width: u16, height: u16) {
        self.stage.resize(width, height);
    }

    fn window(&mut self) -> &mut Window {
        self.stage.window_mut()
    }

    /// Adds the providers `add` puts in after the others.
    fn provide(&mut self, add: impl FnOnce(&mut RenderTables)) {
        let mut registry = Registry::default();
        add(&mut registry.render);
        self.stage.env_mut().add_providers(&mut registry);
    }

    fn config(&self) -> Arc<GlobalConfig> {
        Arc::clone(&self.stage.env().live_config().load().config)
    }

    fn cursor_char(&mut self) -> usize {
        self.act(|editor, _, _, _| {
            let buffer = editor.document.buffer.read();
            editor.document.selection().primary().cursor(buffer.rope.slice(..))
        })
    }

    /// Where the view was last settled.
    fn view(&mut self) -> ViewPosition {
        self.act(|editor, _, _, _| editor.document.saved_view())
    }

    fn cursor_line(&mut self) -> usize {
        self.act(|editor, _, _, _| editor.document.cursor_location().coords.row)
    }
}

/// The cursor and the rects beneath that a floating widget was told of.
type Told = Arc<Mutex<Option<(Option<(u16, u16)>, Vec<Rect>)>>>;

/// Takes `rect`, draws nothing, and keeps what it was told.
struct Placed {
    rect: Rect,
    told: Told,
}

impl Renderable for Placed {
    type Mount = Focus;

    fn render(&self, _area: Rect, _buf: &mut TuiBuffer, _ctx: Ctx<'_, Of<Self>>) {}
}

impl Focusable for Placed {}

struct PlacedMode;
impl Mode for PlacedMode {
    const ID: &'static str = "test.placed";
    const TITLE: &'static str = "Placed";
    const DESCRIPTION: &'static str = "Filler.";
    type Widget = Placed;
}

register_mode!(PlacedMode);

impl Floatable for Placed {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let cursor = ctx.cursor().map(|cursor| (cursor.x, cursor.y));
        let beneath =
            ctx.placed().filter(|placed| placed.floating).map(|placed| placed.area).collect();
        *self.told.lock() = Some((cursor, beneath));
        Some(self.rect)
    }
}

fn numbered_lines(count: usize) -> String {
    (0..count).map(|i| format!("line {i}\n")).collect()
}

fn rows_after(line: usize, rows: usize) -> Fixed {
    Fixed { rows_after: vec![(line, rows)], ..Fixed::default() }
}

fn text_before(char_idx: usize, text: &'static str) -> Fixed {
    Fixed { text_before: vec![(char_idx, text)], ..Fixed::default() }
}

fn soft_wrap() -> EditorConfig {
    EditorConfig {
        soft_wrap: SoftWrapConfig { enable: true, ..SoftWrapConfig::default() },
        ..EditorConfig::default()
    }
}

#[test]
fn j_and_k_keep_the_drawn_column_across_inline_text() {
    let text = "let a = run();\nprintln!(\"{a}\");\n";
    let mut screen =
        Screen::new(text, EditorConfig::default(), (40, 10)).laid_out(text_before(5, ": u32"));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(8)));
    let before = screen.draw();
    assert_eq!(before.rows[0], "let a: u32 = run();");
    assert_eq!(before.cursor, Some((13, 0)), "the cursor is drawn on `r`, after the hint");

    screen
        .act(|editor, area, mode, view| editor.move_line_down(1, Movement::Move, area, mode, view));
    let below = screen.draw();
    screen.act(|editor, area, mode, view| editor.move_line_up(1, Movement::Move, area, mode, view));
    screen.draw();

    assert_eq!(below.cursor, Some((13, 1)), "straight down from where the cursor was drawn");
    assert_eq!(screen.cursor_char(), 8, "and back up onto `r`");
}

#[test]
fn visual_moves_step_over_virtual_rows_keeping_the_column() {
    let text = "0123456789\nabcdefghij\n";
    let mut screen = Screen::new(text, soft_wrap(), (40, 10)).laid_out(rows_after(0, 2));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(6)));
    screen.draw();

    screen.act(|editor, area, mode, view| {
        editor.move_visual_line_down(1, Movement::Move, area, mode, view)
    });
    let below = screen.draw();
    screen.act(|editor, area, mode, view| {
        editor.move_visual_line_up(1, Movement::Move, area, mode, view)
    });
    screen.draw();

    assert_eq!(below.rows[..4], ["0123456789", "~", "~", "abcdefghij"]);
    assert_eq!(below.cursor, Some((6, 3)), "onto `g`, past the rows with no text");
    assert_eq!(screen.cursor_char(), 6, "and back onto `6`");
}

#[test]
fn centring_horizontally_counts_inline_text() {
    let line = format!("{}x{}\n", "a".repeat(30), "b".repeat(30));
    let mut screen =
        Screen::new(&line, EditorConfig::default(), (20, 5)).laid_out(text_before(10, "123456"));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(30)));
    screen.draw();

    screen.act(|editor, area, mode, view| editor.align_view_middle(area, mode, view));
    let frame = screen.draw();

    assert_eq!(frame.cursor, Some((10, 0)), "`x` is drawn mid-width");
}

#[test]
fn a_line_drawn_at_the_top_is_followed_by_its_own_next_line() {
    let mut screen = Screen::new(&numbered_lines(10), EditorConfig::default(), (20, 5))
        .laid_out(rows_after(0, 2));
    screen.draw();

    // Past line 0 and the two rows after it.
    screen.act(|editor, area, mode, view| {
        editor.scroll_view(3, Direction::Forward, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    assert_eq!(frame.rows[..3], ["line 1", "line 2", "line 3"]);
}

#[test]
fn goto_window_bottom_stays_in_view_with_virtual_rows_above() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(1, 3));
    screen.draw();

    screen.act(|editor, area, mode, view| {
        editor.goto_window(ViewAlign::Bottom, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    assert_eq!(frame.rows[0], "line 0", "the view did not have to scroll to the cursor");
    // Ten rows, scrolloff 3.
    assert_eq!(frame.cursor, Some((0, 6)));
    assert_eq!(frame.rows[6], "line 3");
}

#[test]
fn scrolling_one_row_moves_the_picture_up_one_row() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(2, 3));
    let mut previous = screen.draw();

    for step in 1..=8 {
        screen.act(|editor, area, mode, view| {
            editor.scroll_view(1, Direction::Forward, Movement::Move, area, mode, view)
        });
        let frame = screen.draw();
        assert_eq!(frame.rows[..9], previous.rows[1..], "step {step}");
        previous = frame;
    }
}

#[test]
fn aligning_near_the_end_counts_the_virtual_rows_below() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(25, 5));
    screen.draw();

    screen.act(|editor, _, _, _| editor.goto_line(26, Movement::Move));
    screen.draw();
    screen.act(|editor, _, _, _| editor.align_view(ViewAlign::Top));
    let frame = screen.draw();

    // The rows after line 25 leave room below it, so nothing holds the view back from putting
    // the cursor a scrolloff of 3 from the top.
    assert_eq!(frame.rows[..4], ["line 22", "line 23", "line 24", "line 25"]);
    assert_eq!(frame.cursor, Some((0, 3)));
}

#[test]
fn a_jump_paints_the_lines_it_lands_on_in_the_same_frame() {
    let mut screen = Screen::new(&numbered_lines(100), EditorConfig::default(), (20, 10));
    screen.provide(|render| render.decorations.push(Box::new(PaintVisible)));
    screen.draw();

    screen.act(|editor, _, _, _| editor.goto_line(81, Movement::Move));
    let frame = screen.draw();

    let (_, row) = frame.cursor.expect("the cursor is on screen");
    assert!(frame.rows[row as usize].starts_with("line 80"));
    assert_eq!(frame.backgrounds[row as usize], PAINTED);
}

#[test]
fn lines_below_a_view_that_starts_inside_virtual_rows_are_painted() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 4));
    screen.provide(|render| render.decorations.push(Box::new(PaintVisible)));
    screen.draw();

    // The last of the four rows after line 0 at the top.
    screen.act(|editor, area, mode, view| {
        editor.scroll_view(4, Direction::Forward, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    assert_eq!(frame.rows[..3], ["~", "line 1", "line 2"]);
    assert_eq!(frame.backgrounds[1], PAINTED);
    assert_eq!(frame.backgrounds[2], PAINTED);
}

#[test]
fn the_cursor_is_drawn_when_the_view_starts_inside_virtual_rows() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 4));
    screen.draw();

    // The last of the four rows after line 0 at the top.
    screen.act(|editor, area, mode, view| {
        editor.scroll_view(4, Direction::Forward, Movement::Move, area, mode, view)
    });
    let line6 = numbered_lines(6).len();
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(line6 + 2)));
    let frame = screen.draw();

    assert_eq!(frame.rows[6], "line 6");
    assert_eq!(frame.cursor, Some((2, 6)));
}

#[test]
fn goto_window_takes_the_nearest_text_row_to_a_row_of_virtual_lines() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(3, 2));
    screen.draw();

    // The middle row is the first of the two after line 3.
    screen.act(|editor, area, mode, view| {
        editor.goto_window(ViewAlign::Center, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    assert_eq!(frame.rows[3..7], ["line 3", "~", "~", "line 4"]);
    assert_eq!(frame.cursor, Some((0, 3)));
}

#[test]
fn goto_window_stays_put_when_no_text_row_is_in_reach() {
    // Line 0 on the top row and line 1 just past the bottom, with nothing but rows of `~`
    // between them.
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 9));
    screen.draw();

    for align in [ViewAlign::Center, ViewAlign::Bottom] {
        screen.act(|editor, area, mode, view| {
            editor.goto_window(align, Movement::Move, area, mode, view)
        });
        let frame = screen.draw();

        assert_eq!(frame.rows[0], "line 0", "{align:?} scrolled the view");
        assert_eq!(frame.cursor, Some((0, 0)), "{align:?}");
    }
}

#[test]
fn scrolling_into_rows_taller_than_the_view_goes_only_as_far_as_the_cursor_needs() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 20));
    screen.draw();

    screen.act(|editor, area, mode, view| {
        editor.scroll_view(1, Direction::Forward, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    // No view short of this one holds a line of text a scrolloff of 3 from both edges.
    assert_eq!(frame.rows[..7], ["~", "~", "~", "~", "~", "~", "line 1"]);
    assert_eq!(frame.cursor, Some((0, 6)));
}

/// 18 columns of inline text, most of a 20-wide row.
const WIDE: &str = "@@@@@@@@@@@@@@@@@@";

#[test]
fn visual_moves_count_a_row_of_inline_text_that_opens_a_line_once() {
    let text = "L0\nabcdefgh ijklmnop qrstuvwx\nL2\n";
    let mut screen = Screen::new(text, soft_wrap(), (20, 8)).laid_out(text_before(3, WIDE));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(3)));
    let frame = screen.draw();
    assert_eq!(frame.rows[..5], ["L0", WIDE, "-> abcdefgh ijklmnop", "->  qrstuvwx", "L2"]);
    assert_eq!(frame.cursor, Some((3, 2)), "on `a`");

    screen.act(|editor, area, mode, view| {
        editor.move_visual_line_down(1, Movement::Move, area, mode, view)
    });
    let down = screen.draw();
    screen.act(|editor, area, mode, view| {
        editor.move_visual_line_up(1, Movement::Move, area, mode, view)
    });
    let up = screen.draw();

    assert_eq!(down.cursor, Some((3, 3)), "one row down, on the space that wrapped");
    assert_eq!(up.cursor, Some((3, 2)), "and one back up, on `a`");
}

#[test]
fn a_visual_move_steps_over_every_row_of_inline_text_alone() {
    let text = "ab cd\nef\n";
    let mut screen = Screen::new(text, soft_wrap(), (12, 8))
        .laid_out(text_before(4, "@@@@@@@@@@@@@@@@@@@@@@@@@@@"));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(3)));
    let frame = screen.draw();
    assert_eq!(frame.rows[..5], ["ab c@@@@@@@@", "-> @@@@@@@@@", "-> @@@@@@@@@", "-> @d", "ef"]);

    screen.act(|editor, area, mode, view| {
        editor.move_visual_line_down(1, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    assert_eq!(frame.cursor, Some((4, 3)), "on `d`, past both rows with no text");
}

#[test]
fn scrolling_back_up_shows_a_row_of_inline_text_that_opens_a_line() {
    let mut screen =
        Screen::new(&numbered_lines(30), soft_wrap(), (20, 8)).laid_out(text_before(14, WIDE));
    let frame = screen.draw();
    assert_eq!(frame.rows[1..4], ["line 1", WIDE, "-> line 2"]);

    let mut tops = Vec::new();
    for direction in [Direction::Forward, Direction::Forward, Direction::Forward]
        .into_iter()
        .chain([Direction::Backward, Direction::Backward, Direction::Backward])
    {
        screen.act(|editor, area, mode, view| {
            editor.scroll_view(1, direction, Movement::Move, area, mode, view)
        });
        tops.push(screen.draw().rows[0].clone());
    }

    assert_eq!(tops, ["line 1", WIDE, "-> line 2", WIDE, "line 1", "line 0"]);
}

#[test]
fn gk_steps_over_a_row_of_inline_text_that_opens_a_line() {
    let mut screen =
        Screen::new(&numbered_lines(30), soft_wrap(), (20, 8)).laid_out(text_before(14, WIDE));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(14)));
    screen.draw();

    screen.act(|editor, area, mode, view| {
        editor.move_visual_line_up(1, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    assert_eq!(frame.cursor, Some((3, 1)), "straight up onto `line 1`, over the inline text");
}

#[test]
fn virtual_rows_past_what_a_u16_counts_are_drawn_where_they_belong() {
    let mut screen =
        Screen::new("a\nb\n", EditorConfig::default(), (20, 5)).laid_out(rows_after(0, 70_000));

    let frame = screen.draw();

    assert_eq!(frame.rows, ["a", "~", "~", "~", "~"]);
}

#[test]
fn a_last_line_filling_the_row_draws_its_virtual_lines_under_the_end() {
    let mut screen = Screen::new("0123456789ab", soft_wrap(), (12, 6)).laid_out(rows_after(0, 2));

    let frame = screen.draw();

    assert_eq!(frame.rows[..4], ["0123456789ab", "->", "~", "~"]);
}

#[test]
fn virtual_lines_scroll_sideways_with_the_text() {
    let line = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ01234567";
    let fixed = Fixed { line_after: vec![(0, line)], ..Fixed::default() };
    let mut screen =
        Screen::new(&format!("{line}\nnext\n"), EditorConfig::default(), (20, 6)).laid_out(fixed);
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(55)));

    let frame = screen.draw();

    assert!(!frame.rows[0].starts_with('a'), "the view has to scroll for this to test anything");
    assert_eq!(frame.rows[1], frame.rows[0], "the virtual copy lines up with the text");
}

/// Draws its letter beside every row.
struct Letter(&'static str);

impl GutterRenderer for Letter {
    fn width(&self, _: Ctx<'_, Global>, _: DocumentView<'_>, _: &GutterLines) -> u16 {
        1
    }

    fn on_line(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        _: &GutterLines,
        _: &GutterLine,
        items: &mut Vec<GutterItem>,
    ) {
        items.push(GutterItem { order: 0, span: Span::raw(self.0) });
    }
}

/// Registers the gutters `b`, `a` and `c`, in that order.
struct Letters;

impl Plugin for Letters {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        for name in ["b", "a", "c"] {
            registrar.register_gutter(name, Letter(name));
        }
        Ok(())
    }
}

#[test]
fn gutters_draw_in_the_order_they_were_registered() {
    let mut screen = Screen::new("x", EditorConfig::default(), (10, 2));
    let mut registry = Registry::default();
    set_up(Letters, &mut registry).unwrap();
    screen.stage.env_mut().add_providers(&mut registry);

    let frame = screen.draw();

    assert!(frame.rows[0].starts_with("bacx"), "{:?}", frame.rows[0]);
}

#[test]
fn the_gutter_marks_virtual_rows_down_to_the_bottom_of_the_view() {
    let mut screen = Screen::new(&numbered_lines(3), EditorConfig::default(), (20, 6))
        .laid_out(rows_after(0, 20));
    screen.provide(|render| render.gutters.push(Box::new(MarkVirtualRows)));

    let frame = screen.draw();

    let gutter: String = frame.rows.iter().map(|row| &row[..1]).collect();
    assert_eq!(gutter, "|vvvvv");
}

#[test]
fn the_gutter_marks_virtual_rows_after_the_last_line() {
    let mut screen = Screen::new("a", EditorConfig::default(), (20, 6)).laid_out(rows_after(0, 3));
    screen.provide(|render| render.gutters.push(Box::new(MarkVirtualRows)));

    let frame = screen.draw();

    let gutter: String = frame.rows.iter().map(|row| row.get(..1).unwrap_or(" ")).collect();
    assert_eq!(gutter, "|vvv  ");
}

#[test]
fn a_layout_can_follow_the_cursor() {
    let mut screen =
        Screen::new(&numbered_lines(5), EditorConfig::default(), (20, 8)).laid_out(UnderCursor);
    let frame = screen.draw();
    assert_eq!(frame.rows[..3], ["line 0", "^", "line 1"]);

    screen
        .act(|editor, area, mode, view| editor.move_line_down(1, Movement::Move, area, mode, view));
    let frame = screen.draw();

    assert_eq!(frame.rows[..4], ["line 0", "line 1", "^", "line 2"]);
    assert_eq!(frame.cursor, Some((0, 1)));
}

#[test]
fn j_and_k_step_over_a_row_of_inline_text_that_opens_a_line() {
    let text = "L0 long line\nabcdefgh\nxyzuvwrst\n";
    let mut screen = Screen::new(text, soft_wrap(), (20, 8)).laid_out(text_before(13, WIDE));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(14)));
    let frame = screen.draw();
    assert_eq!(frame.rows[..4], ["L0 long line", WIDE, "-> abcdefgh", "xyzuvwrst"]);
    assert_eq!(frame.cursor, Some((4, 2)), "on `b`");

    screen
        .act(|editor, area, mode, view| editor.move_line_down(1, Movement::Move, area, mode, view));
    let down = screen.draw();
    screen.act(|editor, area, mode, view| editor.move_line_up(1, Movement::Move, area, mode, view));
    screen.draw();
    screen.act(|editor, area, mode, view| editor.move_line_up(1, Movement::Move, area, mode, view));
    let up = screen.draw();

    assert_eq!(down.cursor, Some((4, 3)), "straight down, not to the end of the line");
    assert_eq!(up.cursor, Some((4, 0)), "and up to the same column two lines above");
}

#[test]
fn j_onto_a_line_that_opens_with_inline_text_keeps_the_row_within_the_line() {
    let text = "aaaa bbbb cccc\nxxxx yyyy zzzz\n";
    let mut screen = Screen::new(text, soft_wrap(), (12, 8)).laid_out(text_before(15, WIDE));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(11)));
    let frame = screen.draw();
    // The 18 columns of inline text fill the 12-wide row and wrap onto the next.
    assert_eq!(
        frame.rows[..6],
        ["aaaa bbbb", "-> cccc", "@@@@@@@@@@@@", "-> @@@@@@", "-> xxxx yyyy", "->  zzzz"]
    );
    assert_eq!(frame.cursor, Some((4, 1)), "on the second row of line 0");

    screen
        .act(|editor, area, mode, view| editor.move_line_down(1, Movement::Move, area, mode, view));
    screen.draw();

    // The second row of line 1's own text, not its second row counting the inline text.
    assert_eq!(screen.cursor_char(), 25);
}

#[test]
fn the_cursor_is_drawn_when_it_sits_before_the_view_anchor() {
    let config = EditorConfig { scrolloff: 0, ..soft_wrap() };
    let text = "aaaa bbbb cccc dddd eeee ffff\nnext\n";
    let mut screen = Screen::new(text, config, (12, 3));
    screen.draw();
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(20)));
    screen.act(|editor, area, mode, view| {
        editor.scroll_view(1, Direction::Forward, Movement::Move, area, mode, view)
    });
    screen.draw();

    // Back onto the first row of the line, which is above the anchor the scroll left mid-line.
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(1)));
    let frame = screen.draw();

    assert_eq!(frame.rows[0], "aaaa bbbb");
    assert_eq!(frame.cursor, Some((1, 0)));
}

#[test]
fn the_cursor_is_drawn_when_the_view_is_anchored_at_the_end_of_the_text() {
    let config = EditorConfig { scrolloff: 0, ..soft_wrap() };
    let mut screen = Screen::new("xxxxxxxxxxx x xx  xxxxxxxxxx\t", config, (37, 3))
        .laid_out(text_before(14, "@@@@@@@@"));
    screen.draw();

    // The scroll leaves the anchor at the end of the text; the move puts the cursor above it.
    screen.act(|editor, area, mode, view| {
        editor.scroll_view(1, Direction::Forward, Movement::Move, area, mode, view)
    });
    screen.draw();
    screen.act(|editor, area, mode, view| {
        editor.move_visual_line_up(1, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    assert_eq!(screen.cursor_char(), 3);
    assert_eq!(frame.cursor, Some((3, 0)), "drawn, not lost above the anchor");
}

#[test]
fn goto_window_does_not_scroll_when_both_margins_do_not_fit() {
    let mut screen = Screen::new(&numbered_lines(5), EditorConfig::default(), (8, 3));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(35)));
    let before = screen.draw();
    assert_eq!(before.rows, ["line 4", "", ""], "the last line, then the end of the document");

    screen.act(|editor, area, mode, view| {
        editor.goto_window(ViewAlign::Top, Movement::Move, area, mode, view)
    });
    let after = screen.draw();

    assert_eq!(after.rows, before.rows, "the view stays where it is");
    assert_eq!(screen.cursor_char(), 35, "and so does the cursor");
}

#[test]
fn scrolling_up_leaves_a_cursor_that_is_already_in_view_alone() {
    let config = EditorConfig { scrolloff: 1, ..EditorConfig::default() };
    let mut screen = Screen::new("abc\ndef\nghi\n", config, (8, 4));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(10)));
    screen.draw();

    // The view is already at the top, so this cannot scroll.
    screen.act(|editor, area, mode, view| {
        editor.scroll_view(1, Direction::Backward, Movement::Move, area, mode, view)
    });
    screen.draw();

    assert_eq!(screen.cursor_char(), 10, "still on `i`");
}

#[test]
fn aligning_counts_rows_of_inline_text_before_the_first_character() {
    let mut screen = Screen::new(&numbered_lines(8), soft_wrap(), (11, 8))
        .laid_out(text_before(0, "@@@@@@@@@@@@"));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(8)));
    screen.draw();

    screen.act(|editor, _, _, _| editor.align_view(ViewAlign::Top));
    let frame = screen.draw();

    assert_eq!(frame.rows[7], "line 7", "the view stops at the last row, with none left blank");
}

#[test]
fn a_view_aligned_row_stays_at_the_left_edge_when_the_text_scrolls() {
    let line = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ01234567";
    let fixed = Fixed { pinned_after: vec![(0, "a message")], ..Fixed::default() };
    let mut screen =
        Screen::new(&format!("{line}\nnext\n"), EditorConfig::default(), (20, 6)).laid_out(fixed);
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(55)));

    let frame = screen.draw();

    assert!(!frame.rows[0].starts_with('a'), "the view has to scroll for this to test anything");
    assert_eq!(frame.rows[1], "a message", "the row is where the reader is looking");
}

/// Floats a `Placed` taking `rect` at `z_index`, and hands back what it is told.
fn float(screen: &mut Screen, rect: Rect, z_index: u8) -> Told {
    float_with_id(screen, rect, z_index).1
}

/// As [`float`], handing back its id too.
fn float_with_id(screen: &mut Screen, rect: Rect, z_index: u8) -> (WidgetId, Told) {
    let told = Arc::new(Mutex::new(None));
    let placed = Placed { rect, told: Arc::clone(&told) };
    let float = FloatingFocusEntry::new::<PlacedMode>(placed);
    let id = WidgetId::fresh();
    screen.window().add_floating_widget_with_id(id, FloatingEntry::Focus(float), z_index);
    (id, told)
}

#[test]
fn a_floating_widget_is_placed_against_the_cursor_drawn_beneath_it() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(8)));
    let told = float(&mut screen, Rect::default(), 1);

    let frame = screen.draw();

    assert_eq!(frame.cursor, Some((8, 0)));
    assert_eq!(told.lock().as_ref().map(|(cursor, _)| *cursor), Some(frame.cursor));
}

#[test]
fn a_floating_widget_is_told_where_those_beneath_it_went() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (40, 10));
    let low = Rect::new(0, 2, 10, 3);
    let _lowest = float(&mut screen, low, 1);
    let told = float(&mut screen, Rect::new(0, 6, 10, 2), 2);

    screen.draw();

    assert_eq!(told.lock().as_ref().map(|(_, beneath)| beneath.clone()), Some(vec![low]));
}

#[test]
fn the_editor_tells_where_a_character_past_inline_text_is_drawn() {
    let text = "let a = run();\n";
    let mut screen =
        Screen::new(text, EditorConfig::default(), (40, 10)).laid_out(text_before(5, ": u32"));

    screen.draw();

    let cell_of = |screen: &mut Screen, at| {
        screen.act(|e, area, mode, view| e.document.laid(area, mode, view).cell_of(at))
    };
    assert_eq!(cell_of(&mut screen, 4), Some((4, 0).into()), "before the hint");
    assert_eq!(cell_of(&mut screen, 8), Some((13, 0).into()), "`r`, after the hint");
}

#[test]
fn the_editor_tells_where_a_character_on_a_wrapped_row_is_drawn() {
    let mut screen = Screen::new("0123456789 abcdefghij\n", soft_wrap(), (16, 6));

    let frame = screen.draw();

    let cell = screen
        .act(|e, area, mode, view| e.document.laid(area, mode, view).cell_of(16))
        .expect("drawn");
    assert_eq!(cell.y, 1, "on the second row");
    assert_eq!(frame.rows[1].chars().nth(usize::from(cell.x)), Some('f'));
}

#[test]
fn the_editor_tells_of_no_cell_for_a_character_scrolled_out_of_view() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 5));

    screen.draw();

    assert!(
        screen.act(|e, area, mode, view| e.document.laid(area, mode, view).cell_of(0)).is_some()
    );
    let last = numbered_lines(29).len();
    assert_eq!(
        screen.act(|e, area, mode, view| e.document.laid(area, mode, view).cell_of(last)),
        None
    );
}

#[test]
fn a_floating_widgets_area_is_blanked_before_it_draws() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    float(&mut screen, Rect::new(0, 0, 3, 1), 1);

    assert_eq!(screen.draw().rows[0], "    a = run();");
}

/// Placed nowhere, yet draws a mark at the top left whenever it is rendered.
struct Nowhere;

impl Renderable for Nowhere {
    type Mount = Focus;

    fn render(&self, _area: Rect, buf: &mut TuiBuffer, _ctx: Ctx<'_, Of<Self>>) {
        buf[(0, 0)].set_symbol("#");
    }
}

impl Focusable for Nowhere {}

struct NowhereMode;
impl Mode for NowhereMode {
    const ID: &'static str = "test.nowhere";
    const TITLE: &'static str = "Nowhere";
    const DESCRIPTION: &'static str = "Filler.";
    type Widget = Nowhere;
}

register_mode!(NowhereMode);

impl Floatable for Nowhere {
    fn place(&self, _ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        None
    }
}

#[test]
fn a_floating_widget_placed_nowhere_is_not_blanked_rendered_hit_or_kept_clear_of() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    let id = WidgetId::fresh();
    let nowhere = FloatingFocusEntry::new::<NowhereMode>(Nowhere);
    screen.window().add_floating_widget_with_id(id, FloatingEntry::Focus(nowhere), 1);
    let above = float(&mut screen, Rect::new(0, 5, 10, 1), 2);

    let frame = screen.draw();

    assert!(frame.rows[0].starts_with("let a"), "neither blanked nor drawn over");
    assert_ne!(screen.window().widget_at(1, 0).map(|widget| widget.id()), Some(id));
    let beneath = above.lock().as_ref().map(|(_, beneath)| beneath.clone());
    assert_eq!(beneath, Some(Vec::new()), "nothing beneath the float above it");
}

/// What the editor says it shows, asked before any frame draws it. Checked against the screen cell
/// by cell and against where the view settles, and drawn again to see that a frame moves nothing.
fn asked_then_drawn(screen: &mut Screen) -> (Vec<Shown>, Frame) {
    let (asked, text, view) = screen.act(|editor, area, mode, view| {
        let laid = editor.document.laid(area, mode, view);
        (laid.shown(), laid.buffer().rope.clone(), laid.view())
    });
    let frame = screen.draw();

    assert_eq!(screen.view(), view, "the view settles where it was said to be");
    assert!(!asked.is_empty());
    let text = text.slice(..);
    let right = screen.area().right();
    for shown in &asked {
        // A wide grapheme that does not fit before the right edge is listed and not painted.
        if shown.cell.x + shown.width > right {
            continue;
        }
        let end = next_grapheme_boundary(text, shown.char_idx);
        let grapheme = text.slice(shown.char_idx..end).to_string();
        let drawn_as = if grapheme.trim().is_empty() { " " } else { grapheme.as_str() };
        assert_eq!(frame.buf[(shown.cell.x, shown.cell.y)].symbol(), drawn_as, "{shown:?}");
    }

    screen.draw();
    assert_eq!(screen.view(), view, "a second frame moves nothing");
    (asked, frame)
}

#[test]
fn the_text_shown_is_told_before_the_first_frame() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (20, 5));

    let asked =
        screen.act(|editor, area, mode, view| editor.document.laid(area, mode, view).shown());

    assert_eq!(asked.len(), 6);
}

#[test]
fn the_text_shown_is_told_before_it_is_drawn() {
    let mut screen = Screen::new("ab cd\nef\n", EditorConfig::default(), (20, 5));
    screen.draw();

    let (asked, _) = asked_then_drawn(&mut screen);

    let cells: Vec<_> =
        asked.iter().map(|shown| (shown.char_idx, shown.cell.x, shown.cell.y)).collect();
    // The line ending of `ab cd` is the sixth, in the column after `d`.
    assert_eq!(cells[..4], [(0, 0, 0), (1, 1, 0), (2, 2, 0), (3, 3, 0)]);
    assert_eq!(cells[4..7], [(4, 4, 0), (5, 5, 0), (6, 0, 1)]);
    assert_eq!(cells.last(), Some(&(9, 0, 2)), "the end of the text");
}

#[test]
fn a_move_that_scrolls_the_view_is_told_before_any_frame_shows_it() {
    let mut screen = Screen::new(&numbered_lines(100), EditorConfig::default(), (20, 10));
    screen.draw();
    let before =
        screen.act(|editor, area, mode, view| editor.document.laid(area, mode, view).shown());

    screen.act(|editor, _, _, _| editor.goto_line(81, Movement::Move));
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_ne!(asked, before, "not what the last frame showed");
    let (_, row) = frame.cursor.expect("the cursor is on screen");
    assert!(frame.rows[row as usize].starts_with("line 80"));

    screen.act(|editor, _, _, _| editor.goto_line(3, Movement::Move));
    let (_, frame) = asked_then_drawn(&mut screen);
    assert!(frame.rows.contains(&"line 2".to_string()), "and back up");
}

#[test]
fn a_view_that_starts_some_rows_into_its_anchor_line_is_told() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 4));
    screen.draw();

    screen.act(|editor, area, mode, view| {
        editor.scroll_view(4, Direction::Forward, Movement::Move, area, mode, view)
    });
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert!(screen.view().vertical_offset > 0);
    assert_eq!(frame.rows[..2], ["~", "line 1"]);
    assert_eq!((asked[0].char_idx, asked[0].cell.y), (7, 1), "line 0 is above the view");
}

#[test]
fn wrapped_rows_are_told() {
    let text = "aaaa bbbb cccc dddd eeee ffff\nnext\n".repeat(8);
    let mut screen = Screen::new(&text, soft_wrap(), (12, 6));
    screen.draw();

    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(text.len() / 2)));
    let (asked, _) = asked_then_drawn(&mut screen);

    let rows: std::collections::BTreeSet<u16> = asked.iter().map(|shown| shown.cell.y).collect();
    assert_eq!(rows.len(), 6, "text on every row");
}

#[test]
fn a_line_scrolled_sideways_is_told() {
    let line = format!("{}x{}\n", "a".repeat(60), "b".repeat(60));
    let mut screen = Screen::new(&line, EditorConfig::default(), (20, 5));
    screen.draw();

    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(60)));
    let (asked, _) = asked_then_drawn(&mut screen);

    assert!(screen.view().horizontal_offset > 0);
    assert!(asked.iter().any(|shown| shown.char_idx == 60), "`x` is in view");
    assert!(asked.iter().all(|shown| shown.char_idx != 0), "the start of the line is not");
}

#[test]
fn inline_text_moves_what_is_told_and_is_not_itself_told() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 5))
        .laid_out(text_before(5, ": u32"));
    screen.draw();

    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(8)));
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_eq!(frame.rows[0], "let a: u32 = run();");
    let cell_of =
        |char_idx| asked.iter().find(|shown| shown.char_idx == char_idx).map(|s| s.cell.x);
    assert_eq!((cell_of(4), cell_of(5)), (Some(4), Some(10)), "the hint's cells belong to no char");
}

#[test]
fn a_layout_that_follows_the_cursor_is_told_as_the_move_leaves_it() {
    let mut screen =
        Screen::new(&numbered_lines(5), EditorConfig::default(), (20, 8)).laid_out(UnderCursor);
    screen.draw();

    screen
        .act(|editor, area, mode, view| editor.move_line_down(1, Movement::Move, area, mode, view));
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_eq!(frame.rows[..4], ["line 0", "line 1", "^", "line 2"]);
    let line_2 = asked.iter().find(|shown| shown.char_idx == 14).expect("line 2 is in view");
    assert_eq!(line_2.cell.y, 3, "under the row the cursor's line now has");
}

#[test]
fn tabs_and_wide_characters_are_told_with_the_columns_they_take() {
    let mut screen = Screen::new("\tone 中文 two\n", EditorConfig::default(), (30, 5));
    let indent = screen.config().editor.indentation.tab_columns() as u16;
    screen.draw();

    let (asked, _) = asked_then_drawn(&mut screen);

    assert_eq!((asked[0].cell.x, asked[0].width), (0, indent), "the tab");
    assert_eq!((asked[5].cell.x, asked[5].width), (indent + 4, 2), "`中`");
    assert_eq!(asked[6].cell.x, indent + 6, "`文`, two columns on");
}

#[test]
fn a_wide_character_with_one_column_left_is_told_and_not_drawn() {
    let mut screen = Screen::new("abc中\n", EditorConfig::default(), (4, 3));
    screen.draw();

    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_eq!((asked[3].char_idx, asked[3].cell.x, asked[3].width), (3, 3, 2));
    assert_eq!(frame.rows[0], "abc");
}

#[test]
fn an_alignment_asked_for_is_told_before_any_frame_shows_it() {
    let mut screen = Screen::new(&numbered_lines(60), EditorConfig::default(), (20, 10));
    screen.draw();
    screen.act(|editor, _, _, _| editor.goto_line(31, Movement::Move));
    screen.draw();

    screen.act(|editor, _, _, _| editor.align_view(ViewAlign::Top));
    let (_, frame) = asked_then_drawn(&mut screen);

    // A scrolloff of 3 above the cursor's line.
    assert_eq!(frame.rows[..4], ["line 27", "line 28", "line 29", "line 30"]);
}

#[test]
fn the_text_beside_a_gutter_is_told_where_the_gutter_leaves_it() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 6));
    screen.provide(|render| render.gutters.push(Box::new(MarkVirtualRows)));
    screen.draw();

    screen.act(|editor, _, _, _| editor.goto_line(21, Movement::Move));
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert!(frame.rows.iter().all(|row| row.starts_with('|')));
    assert!(asked.iter().all(|shown| shown.cell.x >= 1));
}

#[test]
fn a_view_anchored_in_the_middle_of_a_row_is_told_from_the_start_of_that_row() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 6));
    screen.draw();

    // Where an edit in another view of the buffer can leave the anchor.
    let view = ViewPosition { anchor: 3, ..screen.view() };
    screen.act(|editor, _, _, _| editor.document.set_view(view));
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_eq!(frame.rows[0], "line 0");
    assert_eq!((asked[0].char_idx, asked[0].cell.x), (0, 0));
}

#[test]
fn a_view_with_no_rows_stays_where_it_is() {
    let mut screen = Screen::new(&numbered_lines(60), EditorConfig::default(), (20, 10));
    screen.draw();
    screen.act(|editor, _, _, _| editor.goto_line(41, Movement::Move));
    screen.draw();
    let view = screen.view();

    screen.resize(20, 0);
    screen.act(|editor, _, _, _| editor.align_view(ViewAlign::Center));
    for _ in 0..3 {
        screen.draw();
        assert_eq!(screen.view(), view);
    }

    screen.resize(20, 10);
    let frame = screen.draw();
    assert_eq!(frame.rows[5], "line 40", "the alignment waited for an area with room");
}

#[test]
fn an_overlay_is_drawn_in_place_of_a_grapheme_and_moves_nothing() {
    let mut screen = Screen::new("let value = 1;\n", EditorConfig::default(), (20, 3));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(13)));
    let plain = screen.draw();
    screen.provide(|render| render.decorations.push(Box::new(Overlaid(vec![(4, "a"), (5, "b")]))));

    let frame = screen.draw();

    assert_eq!(plain.rows[0], "let value = 1;");
    assert_eq!(frame.rows[0], "let ablue = 1;");
    assert_eq!(frame.buf[(4, 0)].bg, PAINTED);
    assert_ne!(frame.buf[(6, 0)].bg, PAINTED, "the text after it keeps its own style");
    assert_eq!(frame.cursor, plain.cursor, "the text is where it was");
    let text = screen.act(|editor, _, _, _| editor.document.buffer.read().rope.to_string());
    assert_eq!(text, "let value = 1;\n", "and is what it was");
}

#[test]
fn an_overlay_narrower_than_its_grapheme_blanks_the_columns_left_over() {
    let config = EditorConfig::default();
    // The tab takes columns 1 to 3 and `中` columns 6 and 7.
    let mut screen = Screen::new("x\ty 中z\n", config, (20, 3));
    screen.provide(|render| render.decorations.push(Box::new(Overlaid(vec![(1, "a"), (4, "b")]))));

    let frame = screen.draw();

    assert_eq!(frame.rows[0], "xa  y b z");
    let painted: Vec<bool> = (0..9).map(|x| frame.buf[(x, 0)].bg == PAINTED).collect();
    assert_eq!(painted, [false, true, true, true, false, false, true, true, false]);
}

#[test]
fn an_overlay_on_a_row_above_the_view_draws_nothing() {
    let text = format!("\tline 0\n{}", numbered_lines(30));
    let mut screen =
        Screen::new(&text, EditorConfig::default(), (20, 10)).laid_out(rows_after(0, 4));
    screen.provide(|render| render.decorations.push(Box::new(Overlaid(vec![(0, "a")]))));
    screen.draw();

    // The view starts inside the rows after line 0, which the walk still passes through.
    screen.act(|editor, area, mode, view| {
        editor.scroll_view(4, Direction::Forward, Movement::Move, area, mode, view)
    });
    let frame = screen.draw();

    assert!(screen.view().vertical_offset > 0);
    assert_eq!(frame.rows[..3], ["~", "line 0", "line 1"]);
}

#[test]
fn an_overlay_wider_than_its_grapheme_is_not_drawn() {
    let mut screen = Screen::new("abc\n", EditorConfig::default(), (20, 3));
    screen.provide(|render| render.decorations.push(Box::new(Overlaid(vec![(1, "中")]))));

    let frame = screen.draw();

    assert_eq!(frame.rows[0], "abc");
    assert_ne!(frame.buf[(1, 0)].bg, PAINTED);
}

#[test]
fn a_page_is_as_tall_as_the_window_is_now_whatever_the_last_frame_drew() {
    let mut screen = Screen::new(&numbered_lines(100), EditorConfig::default(), (20, 40));
    screen.draw();

    screen.resize(20, 10);
    screen.act(|editor, area, mode, view| {
        editor.move_half_page_down(Movement::Move, area, mode, view)
    });

    assert_eq!(screen.cursor_line(), 5);
}

#[test]
fn text_a_wider_gutter_pushes_over_is_told_before_any_frame_draws_it_there() {
    // Nine lines, and the tenth takes a second column of gutter.
    let mut screen = Screen::new(&numbered_lines(8), EditorConfig::default(), (20, 12));
    screen.provide(|render| render.gutters.push(Box::new(LineCountWide)));
    assert_eq!(screen.draw().cursor, Some((1, 0)));

    screen.stage.type_text("\n");
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_eq!(asked[0].cell.x, 2);
    assert_eq!(frame.cursor, Some((2, 1)));
}

#[test]
fn where_the_view_ends_up_does_not_depend_on_which_frames_were_drawn() {
    let rows = |frame_between: bool| {
        let mut screen = Screen::new(&numbered_lines(100), EditorConfig::default(), (20, 10));
        screen.act(|editor, _, _, _| editor.goto_line(60, Movement::Move));
        if frame_between {
            screen.draw();
        }
        screen.act(|editor, _, _, _| editor.goto_line(56, Movement::Move));
        screen.draw().rows
    };

    assert_eq!(rows(false), rows(true));
}

#[test]
fn a_move_reads_the_view_as_the_move_before_it_left_it() {
    let mut screen = Screen::new(&numbered_lines(100), EditorConfig::default(), (20, 10));

    // No frame is drawn between the jump and the move that reads where the view is.
    screen.act(|editor, _, _, _| editor.goto_line(60, Movement::Move));
    screen.act(|editor, area, mode, view| {
        editor.goto_window(ViewAlign::Top, Movement::Move, area, mode, view)
    });

    let frame = screen.draw();
    let (_, row) = frame.cursor.expect("the cursor is on screen");
    assert_eq!(frame.rows[0], "line 53", "the view is where the jump scrolled it to");
    assert_eq!((row, frame.rows[3].as_str()), (3, "line 56"), "a scrolloff below its top");
}

#[test]
fn the_mouse_points_at_what_was_last_drawn() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (40, 10));
    screen.draw();

    let (id, _) = float_with_id(&mut screen, Rect::new(0, 0, 10, 3), 1);
    let at = |screen: &mut Screen| screen.window().widget_at(1, 0).map(|hit| hit.id());

    assert_ne!(at(&mut screen), Some(id), "it is not on screen yet");
    screen.draw();
    assert_eq!(at(&mut screen), Some(id));
}

/// Where a floating widget was drawn when it settled.
type Settled = Arc<Mutex<Option<Rect>>>;

/// Sits under the cursor, and keeps its area each time it settles.
struct UnderTheCursor {
    settled: Settled,
}

impl Renderable for UnderTheCursor {
    type Mount = RenderOnly;

    fn render(&self, _: Rect, _: &mut TuiBuffer, _: Ctx<'_, Of<Self>>) {}

    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        *self.settled.lock() = ctx.area();
    }
}

impl Floatable for UnderTheCursor {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let cursor = ctx.cursor()?;
        Some(Rect::new(cursor.x, cursor.y + 1, 3, 1))
    }
}

#[test]
fn a_floating_widget_settles_in_the_area_the_frame_puts_it() {
    let mut screen = Screen::new(&numbered_lines(100), EditorConfig::default(), (40, 10));
    let settled = Arc::new(Mutex::new(None));
    let under = UnderTheCursor { settled: Arc::clone(&settled) };
    let under = FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(under));
    screen.window().add_floating_widget_with_id(WidgetId::fresh(), under, 1);

    // The jump scrolls the view, and no frame has shown it when the widget settles.
    screen.act(|editor, _, _, _| editor.goto_line(60, Movement::Move));
    let area = settled.lock().expect("it has somewhere to go");

    let (x, y) = screen.draw().cursor.expect("the cursor is on screen");
    assert_eq!(area, Rect::new(x, y + 1, 3, 1));
}

/// Hidden, and keeps where it is told the widget `of` is drawn.
struct Asks {
    of: WidgetId,
    told: Arc<Mutex<Option<Option<Rect>>>>,
}

impl Renderable for Asks {
    type Mount = RenderOnly;

    fn render(&self, _: Rect, _: &mut TuiBuffer, _: Ctx<'_, Of<Self>>) {}
}

impl Floatable for Asks {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        *self.told.lock() = Some(ctx.area_of(self.of));
        None
    }
}

#[test]
fn a_floating_widget_is_told_where_the_widgets_placed_before_it_went() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (40, 10));
    let below = Rect::new(5, 2, 10, 3);
    let (below_id, _) = float_with_id(&mut screen, below, 1);
    let (above_id, _) = float_with_id(&mut screen, Rect::new(0, 8, 4, 1), 3);
    let main_id = screen.window().main_widget_id();
    let asked: Vec<_> = [below_id, main_id, above_id]
        .into_iter()
        .map(|of| {
            let told = Arc::new(Mutex::new(None));
            let asks = Asks { of, told: Arc::clone(&told) };
            let asks = FloatingEntry::RenderOnly(FloatingRenderOnlyEntry::new(asks));
            screen.window().add_floating_widget_with_id(WidgetId::fresh(), asks, 2);
            told
        })
        .collect();

    screen.draw();

    let told: Vec<_> = asked.iter().map(|told| told.lock().expect("it was placed")).collect();
    let main = screen.stage.read_only(|ctx| ctx.area_of(main_id));
    assert_eq!(told, [Some(below), main, None], "the one beneath, the editor, not the one above");
}

#[test]
fn a_floating_widget_has_its_area_in_its_own_handler() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (40, 10));
    let shown = Rect::new(5, 2, 10, 3);
    let (shown_id, _) = float_with_id(&mut screen, shown, 1);
    let (hidden_id, _) = float_with_id(&mut screen, Rect::default(), 2);
    let mut area = |id| screen.stage.act_on(Handle::<Placed>::new(id), |_, ctx| ctx.area());

    assert_eq!(area(shown_id), Some(shown), "no frame has been drawn");
    assert_eq!(area(hidden_id), None, "one that is hidden has no area");
}

/// Keeps the mode each layout's gutters were laid out for.
struct ModeSeen(Arc<Mutex<Vec<Option<ModeId>>>>);

impl GutterRenderer for ModeSeen {
    fn width(&self, _: Ctx<'_, Global>, _: DocumentView<'_>, lines: &GutterLines) -> u16 {
        self.0.lock().push(lines.mode);
        0
    }

    fn on_line(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        _: &GutterLines,
        _: &GutterLine,
        _: &mut Vec<GutterItem>,
    ) {
    }
}

#[test]
fn the_editor_is_laid_out_for_its_own_mode_while_another_widget_has_focus() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (40, 10));
    let seen = Arc::new(Mutex::new(Vec::new()));
    screen.provide(|render| render.gutters.push(Box::new(ModeSeen(Arc::clone(&seen)))));
    let editor_mode = screen.window().main_widget_info().mode();
    let (float, _) = float_with_id(&mut screen, Rect::new(0, 0, 4, 1), 1);
    let float = Handle::<Placed>::new(float);
    screen.stage.handle(|ctx| ctx.set_focus(float));
    seen.lock().clear();

    screen.draw();

    let seen = seen.lock();
    assert!(!seen.is_empty(), "the editor was laid out");
    assert!(seen.iter().all(|mode| *mode == Some(editor_mode)), "not the float's: {seen:?}");
}

#[test]
fn an_action_is_handed_the_mode_of_the_widget_it_runs_for() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (40, 10));
    let editor_mode = screen.window().main_widget_info().mode();
    let (float, _) = float_with_id(&mut screen, Rect::new(0, 0, 4, 1), 1);
    let float = Handle::<Placed>::new(float);
    screen.stage.handle(|ctx| ctx.set_focus(float));

    let mode = screen.act(|_, _, mode, _| mode);

    assert_eq!(mode, Some(editor_mode));
}

/// Keeps the host it is told it has, and the mode that host is in, each time it is placed.
struct HostTold(Arc<Mutex<Option<(WidgetId, ModeId)>>>);

impl Renderable for HostTold {
    type Mount = RenderOnly;

    fn render(&self, _area: Rect, _buf: &mut TuiBuffer, _ctx: Ctx<'_, Of<Self>>) {}
}

impl Floatable for HostTold {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        *self.0.lock() = ctx.host().map(|host| (host.id(), host.mode()));
        Some(Rect::new(0, 0, 4, 1))
    }
}

struct PushedOverEditor;
impl Mode for PushedOverEditor {
    const ID: &'static str = "test.pushed_over_editor";
    const TITLE: &'static str = "Pushed";
    const DESCRIPTION: &'static str = "Filler.";
    type Widget = Editor;
}

register_mode!(PushedOverEditor);

#[test]
fn an_attached_float_reads_its_host_in_the_mode_it_is_in_now() {
    let text = Buffer::builder().scratch("hosted").build().expect("buffer");
    let mut stage =
        Stage::new(runtime::env(EditorConfig::default()), text, Arc::new(NoopDispatchSink));
    let (attached, loose) = (Arc::default(), Arc::new(Mutex::new(None)));
    let told = Arc::clone(&attached);
    let editor = stage.handle(|ctx| {
        let editor = ctx.focused_widget().typed::<Editor>().expect("the editor has focus");
        ctx.attach_floating_render_only(editor, HostTold(told), 1, Lifetime::UntilDetached);
        ctx.add_floating_render_only(HostTold(Arc::clone(&loose)), 2);
        editor.handle()
    });

    stage.draw();
    let (host, first) = attached.lock().expect("it is attached");
    assert_eq!(host, editor.id());
    assert_eq!(*loose.lock(), None, "a float mounted on its own has no host");

    stage.handle(|ctx| ctx.push_mode::<PushedOverEditor>(editor));
    stage.draw();
    let (_, now) = attached.lock().expect("it is still attached");
    assert_ne!(now, first);
    assert_eq!(now, ModeId::of::<PushedOverEditor>());
}

/// Records the window of every document it is asked to lay out or decorate.
#[derive(Clone, Default)]
struct SeesWindow(Arc<Mutex<Vec<crate::window::WindowId>>>);

impl LayoutProvider for SeesWindow {
    fn layout(
        &self,
        _: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _: &TextFormat,
        _: &mut LayoutSink,
    ) {
        self.0.lock().push(doc.window);
    }
}

impl DecorationProvider for SeesWindow {
    fn decorate(
        &self,
        _: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _: &Visible,
        _: &mut DecorationSink,
    ) {
        self.0.lock().push(doc.window);
    }
}

#[test]
fn providers_are_told_the_window_the_document_is_drawn_in() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (20, 5));
    let seen = SeesWindow::default();
    screen.provide(|render| render.layouts.push(Box::new(seen.clone())));
    screen.provide(|render| render.decorations.push(Box::new(seen.clone())));

    screen.draw();

    let window = screen.stage.window().id();
    let seen = seen.0.lock();
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|it| *it == window), "{seen:?} drawn in {window}");
}

const LINE: Color = Color::Rgb(3, 0, 0);
const BRACKET: Color = Color::Rgb(4, 0, 0);
const FILL: Color = Color::Rgb(5, 0, 0);
const CURRENT: Color = Color::Rgb(6, 0, 0);

/// A runtime whose theme gives each mark of the cursor's place a background of its own.
fn cursor_marking(config: EditorConfig) -> RuntimeEnv {
    let theme = Theme::new(TERMINAL).with([
        (ui::TEXT, Style::new().bg(Color::Rgb(7, 0, 0))),
        (ui::CURSORLINE, Style::new().bg(LINE)),
        (ui::CURSOR_MATCH, Style::new().bg(BRACKET)),
        (ui::GUTTER, Style::new().bg(FILL)),
        (ui::GUTTER_SELECTED, Style::new().bg(CURRENT)),
    ]);
    let mut catalogs = Catalogs::new();
    catalogs.catalog_mut().set(theme);
    runtime::env_with_catalogs(config, catalogs)
}

fn cursor_marked(text: &str, config: EditorConfig, size: (u16, u16)) -> Screen {
    Screen::on(cursor_marking(config), text, size)
}

/// A gutter two columns wide that draws one mark, on no background, beside each line.
struct Marks;

impl GutterRenderer for Marks {
    fn width(&self, _: Ctx<'_, Global>, _: DocumentView<'_>, _: &GutterLines) -> u16 {
        2
    }

    fn on_line(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        _: &GutterLines,
        _: &GutterLine,
        items: &mut Vec<GutterItem>,
    ) {
        items.push(GutterItem { order: 0, span: Span::raw("+") });
    }
}

#[test]
fn every_row_of_the_cursors_line_is_tinted_and_no_other() {
    let soft_wrap = SoftWrapConfig { enable: true, ..SoftWrapConfig::default() };
    let config = EditorConfig { soft_wrap, ..EditorConfig::default() };
    let mut screen = cursor_marked("one\ntwo two two two two\nthree\n", config, (12, 6));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(4)));

    let frame = screen.draw();

    let tinted: Vec<bool> = frame.backgrounds.iter().map(|bg| *bg == LINE).collect();
    let on_line: Vec<bool> = frame.rows.iter().map(|row| row.contains("two")).collect();
    assert!(on_line.iter().filter(|on| **on).count() > 1, "the line wraps: {:?}", frame.rows);
    assert_eq!(tinted, on_line, "{:?}", frame.rows);
    assert_eq!(frame.buf[(1, 1)].bg, LINE, "beneath the text too");
}

#[test]
fn the_cursors_line_is_plain_with_the_setting_off_and_beneath_a_highlight() {
    let config = EditorConfig { cursorline: false, ..EditorConfig::default() };
    let mut off = cursor_marked("one\n", config, (12, 2));
    off.provide(|render| render.gutters.push(Box::new(Marks)));
    let frame = off.draw();
    assert_ne!(frame.backgrounds[0], LINE);
    assert_eq!(frame.buf[(0, 0)].bg, FILL, "nor is the gutter marked");

    let mut highlighted = cursor_marked("one\n", EditorConfig::default(), (12, 2));
    highlighted.provide(|render| render.decorations.push(Box::new(PaintVisible)));
    assert_eq!(highlighted.draw().backgrounds[0], PAINTED);
}

#[test]
fn the_gutter_is_filled_to_the_bottom_and_marked_beside_the_cursors_line() {
    let mut screen = cursor_marked("one\ntwo\n", EditorConfig::default(), (12, 5));
    screen.provide(|render| render.gutters.push(Box::new(Marks)));
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(4)));

    let buf = screen.draw().buf;

    for x in 0..2 {
        let column: Vec<Color> = (0..5).map(|y| buf[(x, y)].bg).collect();
        assert_eq!(column, [FILL, CURRENT, FILL, FILL, FILL], "column {x}");
    }
    assert_eq!(buf[(0, 1)].symbol(), "+");
    assert_ne!(buf[(2, 0)].bg, FILL, "the text is clear of it");
}

#[test]
fn the_bracket_matching_the_one_under_the_cursor_is_marked() {
    let mut screen = cursor_marked("f(a)\n", EditorConfig::default(), (12, 2));
    let marked = |screen: &mut Screen| {
        let buf = screen.draw().buf;
        (0..12).filter(|&x| buf[(x, 0)].bg == BRACKET).collect::<Vec<u16>>()
    };

    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(1)));
    assert_eq!(marked(&mut screen), [3]);
    screen.act(|editor, _, _, _| editor.set_selection(Selection::point(2)));
    assert_eq!(marked(&mut screen), [] as [u16; 0]);
}

#[test]
fn a_document_that_takes_no_keys_shows_no_cursor_line_or_match() {
    let mut screen = cursor_marked("(a)\n", EditorConfig::default(), (12, 2));
    let area = screen.area();

    let buf = screen.act(|editor, _, _, ctx| {
        let mut buf = TuiBuffer::empty(area);
        editor.document.laid(area, None, ctx).paint(&mut buf, None);
        buf
    });

    assert!(buf.content.iter().all(|cell| ![LINE, BRACKET].contains(&cell.bg)));
}

#[test]
fn a_bracket_in_a_string_is_neither_marked_nor_jumped_to() {
    let env = cursor_marking(EditorConfig::default());
    let configured = env.live_config().load();
    let languages = configured.runtime.languages();
    let text = Buffer::builder()
        .from_rope("strings", Rope::from_str("fn f() { g(\")\") }\n"))
        .with_language(languages.language_for_name("rust").expect("a built-in language"))
        .with_languages(languages)
        .build()
        .expect("a memory buffer builds");
    if text.syntax().is_none() {
        crate::test::skip_without_grammar("rust");
        return;
    }
    drop(configured);
    let mut stage = Stage::new(env, text, Arc::new(NoopDispatchSink));
    stage.resize(24, 2);
    stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::point(10)));

    let (cells, _) = stage.draw_cells();
    let marked: Vec<u16> = (0..24).filter(|&x| cells[(x, 0)].bg == BRACKET).collect();
    assert_eq!(marked, [14]);
    let matched = stage.act(|editor: &mut Editor, _| {
        let buffer = editor.document.buffer.read();
        matching_bracket(buffer.rope.slice(..), buffer.syntax(), 10)
    });
    assert_eq!(matched, Some(14), "a motion goes to the bracket that is highlighted");
}
