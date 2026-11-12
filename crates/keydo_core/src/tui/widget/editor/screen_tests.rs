//! Movements measured against what render draws, with layout providers putting inline text and
//! virtual lines into the text.

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use parking_lot::RwLock;
use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::Span;
use ropey::Rope;

use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::config::EditorConfig;
use crate::config::GlobalConfig;
use crate::config::SoftWrapConfig;
use crate::context::RuntimeEnv;
use crate::graphemes::next_grapheme_boundary;
use crate::mode::ModeId;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::selection::Selection;
use crate::test::runtime::NoopDispatchSink;
use crate::theme::ThemedStyle;
use crate::tui::widget::CurrentWidgetContext;
use crate::tui::widget::FloatPlacement;
use crate::tui::widget::FloatSpace;
use crate::tui::widget::Floatable;
use crate::tui::widget::FloatingEntry;
use crate::tui::widget::FloatingFocusEntry;
use crate::tui::widget::FloatingRenderOnlyEntry;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::ViewContext;
use crate::tui::widget::ViewEnv;
use crate::tui::widget::WidgetId;
use crate::tui::widget::document::ViewAlign;
use crate::tui::widget::document::decoration::DecorationContext;
use crate::tui::widget::document::decoration::DecorationProvider;
use crate::tui::widget::document::decoration::DecorationSink;
use crate::tui::widget::document::gutter::GutterContext;
use crate::tui::widget::document::gutter::GutterItem;
use crate::tui::widget::document::gutter::GutterLineContext;
use crate::tui::widget::document::gutter::GutterRenderer;
use crate::tui::widget::document::layout::LayoutContext;
use crate::tui::widget::document::layout::LayoutProvider;
use crate::tui::widget::document::layout::LayoutSink;
use crate::tui::widget::document::layout::VirtualLine;
use crate::tui::widget::document::visible::Shown;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::window::Window;
use crate::workspace::WorkspaceSnapshot;

const VIRTUAL: ThemedStyle = ThemedStyle::new("ui.virtual");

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
    fn layout(&self, _cx: &LayoutContext, sink: &mut LayoutSink) {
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
    fn layout(&self, cx: &LayoutContext, sink: &mut LayoutSink) {
        let line = cx.text.char_to_line(cx.cursor);
        sink.virtual_lines(line, vec![VirtualLine::text_aligned(vec![("^".into(), VIRTUAL)])], 0);
    }
}

/// `v` beside virtual rows and `|` beside the rest.
struct MarkVirtualRows;

impl GutterRenderer for MarkVirtualRows {
    fn width(&self, _ctx: &GutterContext<'_>) -> u16 {
        1
    }

    fn on_line(
        &mut self,
        _render_ctx: &ViewContext,
        _gutter_ctx: &GutterContext<'_>,
        line_ctx: &GutterLineContext,
        items: &mut Vec<GutterItem>,
    ) {
        let mark = if line_ctx.is_virtual { "v" } else { "|" };
        items.push(GutterItem { order: 0, span: Span::raw(mark) });
    }
}

const PAINTED: Color = Color::Rgb(1, 2, 3);

/// Paints every line it is told is visible.
struct PaintVisible;

impl DecorationProvider for PaintVisible {
    fn decorate(&self, cx: &DecorationContext, sink: &mut DecorationSink) {
        for line in cx.visible_doc_lines.clone() {
            sink.line_highlight(line, Style::new().bg(PAINTED), 0);
        }
    }
}

/// An editor filling a window, drawn the way the runtime draws it.
struct Screen {
    env: RuntimeEnv,
    window: Window,
    area: Rect,
}

struct Frame {
    rows: Vec<String>,
    /// Background of the last cell of each row, which no text or cursor reaches in these tests.
    backgrounds: Vec<Color>,
    cursor: Option<(u16, u16)>,
    buf: TuiBuffer,
}

impl Screen {
    fn new(text: &str, config: EditorConfig, (width, height): (u16, u16)) -> Self {
        let env = crate::test::runtime::env(config);
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "screen".into() },
            Rope::from_str(text),
            None,
        );
        let editor = Editor::new(
            Arc::new(RwLock::new(buffer)),
            NoopEditorMovementFactory.create(),
            Arc::clone(&env.layouts),
            1,
        );
        let window = Window::new(
            width,
            height,
            FocusEntry::new(Box::new(editor), NoopEditorMovementFactory.default_mode()),
            Arc::new(NoopDispatchSink),
            None,
            None,
        );
        Self { env, window, area: Rect::new(0, 0, width, height) }
    }

    fn laid_out(self, provider: impl LayoutProvider + 'static) -> Self {
        self.env.layouts.register(Box::new(provider));
        self
    }

    fn draw(&mut self) -> Frame {
        let roots = ahash::AHashMap::default();
        let view_env = ViewEnv::new(&self.env, WorkspaceSnapshot::new(PathBuf::new(), &roots));
        let mut buf = TuiBuffer::empty(self.area);
        let cursor = self.window.render(&view_env, &mut buf, self.area);
        let rows = (0..self.area.height)
            .map(|y| {
                let row: String = (0..self.area.width).map(|x| buf[(x, y)].symbol()).collect();
                row.trim_end().to_string()
            })
            .collect();
        let last = self.area.width - 1;
        let backgrounds = (0..self.area.height).map(|y| buf[(last, y)].bg).collect();
        Frame { rows, backgrounds, cursor: cursor.map(|info| info.primary.position), buf }
    }

    fn editor(&mut self) -> &mut Editor {
        let id = self.window.main_widget_info().id.widget_id();
        self.window
            .widget_any_mut(id)
            .and_then(|widget| widget.downcast_mut::<Editor>())
            .expect("the main widget is the editor")
    }

    fn config(&self) -> Arc<GlobalConfig> {
        Arc::clone(&self.env.live_config.load().config)
    }

    fn cursor_char(&mut self) -> usize {
        let editor = self.editor();
        let buffer = editor.document.buffer.read();
        editor.document.selection().primary().cursor(buffer.rope.slice(..))
    }
}

/// The cursor and the rects beneath that a floating widget was told of.
type Told = Arc<Mutex<Option<(Option<(u16, u16)>, Vec<Rect>)>>>;

/// Takes `rect`, draws nothing, and keeps what it was told.
struct Placed {
    rect: Rect,
    told: Told,
    /// The parts it draws in, when not its whole rect.
    parts: Option<Vec<Rect>>,
}

impl Renderable for Placed {
    fn render(
        &mut self,
        _area: Rect,
        _buf: &mut TuiBuffer,
        _ctx: &ViewContext,
        _current: CurrentWidgetContext,
    ) {
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for Placed {}

impl Floatable for Placed {
    fn place(&mut self, space: FloatSpace<'_>, _ctx: &ViewContext) -> FloatPlacement {
        let cursor = space.cursor.map(|cursor| (cursor.x, cursor.y));
        *self.told.lock() = Some((cursor, space.beneath.to_vec()));
        match &self.parts {
            Some(parts) => FloatPlacement::of_parts(parts.clone()),
            None => FloatPlacement::whole(self.rect),
        }
    }
}

/// Takes the top row, and marks the cell two right of the cursor it was placed against.
#[derive(Default)]
struct Marker {
    /// Where its placement put the mark.
    mark: Option<(u16, u16)>,
}

impl Renderable for Marker {
    fn render(
        &mut self,
        _area: Rect,
        buf: &mut TuiBuffer,
        _ctx: &ViewContext,
        _current: CurrentWidgetContext,
    ) {
        if let Some(mark) = self.mark.take() {
            buf[mark].set_symbol("*");
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Floatable for Marker {
    fn place(&mut self, space: FloatSpace<'_>, _ctx: &ViewContext) -> FloatPlacement {
        self.mark = space.cursor.map(|cursor| (cursor.x + 2, 0));
        FloatPlacement::whole(Rect::new(0, 0, space.full.width, 1))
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
    let config = screen.config();
    screen.editor().set_selection(Selection::point(8));
    let before = screen.draw();
    assert_eq!(before.rows[0], "let a: u32 = run();");
    assert_eq!(before.cursor, Some((13, 0)), "the cursor is drawn on `r`, after the hint");

    screen.editor().move_line_down(1, Movement::Move, &config.editor);
    let below = screen.draw();
    screen.editor().move_line_up(1, Movement::Move, &config.editor);
    screen.draw();

    assert_eq!(below.cursor, Some((13, 1)), "straight down from where the cursor was drawn");
    assert_eq!(screen.cursor_char(), 8, "and back up onto `r`");
}

#[test]
fn visual_moves_step_over_virtual_rows_keeping_the_column() {
    let text = "0123456789\nabcdefghij\n";
    let mut screen = Screen::new(text, soft_wrap(), (40, 10)).laid_out(rows_after(0, 2));
    let config = screen.config();
    screen.editor().set_selection(Selection::point(6));
    screen.draw();

    screen.editor().move_visual_line_down(1, Movement::Move, &config.editor);
    let below = screen.draw();
    screen.editor().move_visual_line_up(1, Movement::Move, &config.editor);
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
    let config = screen.config();
    screen.editor().set_selection(Selection::point(30));
    screen.draw();

    screen.editor().align_view_middle(&config.editor);
    let frame = screen.draw();

    assert_eq!(frame.cursor, Some((10, 0)), "`x` is drawn mid-width");
}

#[test]
fn a_line_drawn_at_the_top_is_followed_by_its_own_next_line() {
    let mut screen = Screen::new(&numbered_lines(10), EditorConfig::default(), (20, 5))
        .laid_out(rows_after(0, 2));
    let config = screen.config();
    screen.draw();

    // Past line 0 and the two rows after it.
    screen.editor().scroll_view(3, Direction::Forward, Movement::Move, &config.editor);
    let frame = screen.draw();

    assert_eq!(frame.rows[..3], ["line 1", "line 2", "line 3"]);
}

#[test]
fn goto_window_bottom_stays_in_view_with_virtual_rows_above() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(1, 3));
    let config = screen.config();
    screen.draw();

    screen.editor().goto_window(ViewAlign::Bottom, Movement::Move, &config.editor);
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
    let config = screen.config();
    let mut previous = screen.draw();

    for step in 1..=8 {
        screen.editor().scroll_view(1, Direction::Forward, Movement::Move, &config.editor);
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

    screen.editor().goto_line(26, Movement::Move);
    screen.draw();
    screen.editor().align_view(ViewAlign::Top);
    let frame = screen.draw();

    // The rows after line 25 leave room below it, so nothing holds the view back from putting
    // the cursor a scrolloff of 3 from the top.
    assert_eq!(frame.rows[..4], ["line 22", "line 23", "line 24", "line 25"]);
    assert_eq!(frame.cursor, Some((0, 3)));
}

#[test]
fn a_jump_paints_the_lines_it_lands_on_in_the_same_frame() {
    let mut screen = Screen::new(&numbered_lines(100), EditorConfig::default(), (20, 10));
    screen.env.decorations.register(Box::new(PaintVisible));
    screen.draw();

    screen.editor().goto_line(81, Movement::Move);
    let frame = screen.draw();

    let (_, row) = frame.cursor.expect("the cursor is on screen");
    assert!(frame.rows[row as usize].starts_with("line 80"));
    assert_eq!(frame.backgrounds[row as usize], PAINTED);
}

#[test]
fn lines_below_a_view_that_starts_inside_virtual_rows_are_painted() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 4));
    screen.env.decorations.register(Box::new(PaintVisible));
    let config = screen.config();
    screen.draw();

    // The last of the four rows after line 0 at the top.
    screen.editor().scroll_view(4, Direction::Forward, Movement::Move, &config.editor);
    let frame = screen.draw();

    assert_eq!(frame.rows[..3], ["~", "line 1", "line 2"]);
    assert_eq!(frame.backgrounds[1], PAINTED);
    assert_eq!(frame.backgrounds[2], PAINTED);
}

#[test]
fn the_cursor_is_drawn_when_the_view_starts_inside_virtual_rows() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 4));
    let config = screen.config();
    screen.draw();

    // The last of the four rows after line 0 at the top.
    screen.editor().scroll_view(4, Direction::Forward, Movement::Move, &config.editor);
    let line6 = numbered_lines(6).len();
    screen.editor().set_selection(Selection::point(line6 + 2));
    let frame = screen.draw();

    assert_eq!(frame.rows[6], "line 6");
    assert_eq!(frame.cursor, Some((2, 6)));
}

#[test]
fn goto_window_takes_the_nearest_text_row_to_a_row_of_virtual_lines() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(3, 2));
    let config = screen.config();
    screen.draw();

    // The middle row is the first of the two after line 3.
    screen.editor().goto_window(ViewAlign::Center, Movement::Move, &config.editor);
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
    let config = screen.config();
    screen.draw();

    for align in [ViewAlign::Center, ViewAlign::Bottom] {
        screen.editor().goto_window(align, Movement::Move, &config.editor);
        let frame = screen.draw();

        assert_eq!(frame.rows[0], "line 0", "{align:?} scrolled the view");
        assert_eq!(frame.cursor, Some((0, 0)), "{align:?}");
    }
}

#[test]
fn scrolling_into_rows_taller_than_the_view_goes_only_as_far_as_the_cursor_needs() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 20));
    let config = screen.config();
    screen.draw();

    screen.editor().scroll_view(1, Direction::Forward, Movement::Move, &config.editor);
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
    let config = screen.config();
    screen.editor().set_selection(Selection::point(3));
    let frame = screen.draw();
    assert_eq!(frame.rows[..5], ["L0", WIDE, "-> abcdefgh ijklmnop", "->  qrstuvwx", "L2"]);
    assert_eq!(frame.cursor, Some((3, 2)), "on `a`");

    screen.editor().move_visual_line_down(1, Movement::Move, &config.editor);
    let down = screen.draw();
    screen.editor().move_visual_line_up(1, Movement::Move, &config.editor);
    let up = screen.draw();

    assert_eq!(down.cursor, Some((3, 3)), "one row down, on the space that wrapped");
    assert_eq!(up.cursor, Some((3, 2)), "and one back up, on `a`");
}

#[test]
fn a_visual_move_steps_over_every_row_of_inline_text_alone() {
    let text = "ab cd\nef\n";
    let mut screen = Screen::new(text, soft_wrap(), (12, 8))
        .laid_out(text_before(4, "@@@@@@@@@@@@@@@@@@@@@@@@@@@"));
    let config = screen.config();
    screen.editor().set_selection(Selection::point(3));
    let frame = screen.draw();
    assert_eq!(frame.rows[..5], ["ab c@@@@@@@@", "-> @@@@@@@@@", "-> @@@@@@@@@", "-> @d", "ef"]);

    screen.editor().move_visual_line_down(1, Movement::Move, &config.editor);
    let frame = screen.draw();

    assert_eq!(frame.cursor, Some((4, 3)), "on `d`, past both rows with no text");
}

#[test]
fn scrolling_back_up_shows_a_row_of_inline_text_that_opens_a_line() {
    let mut screen =
        Screen::new(&numbered_lines(30), soft_wrap(), (20, 8)).laid_out(text_before(14, WIDE));
    let config = screen.config();
    let frame = screen.draw();
    assert_eq!(frame.rows[1..4], ["line 1", WIDE, "-> line 2"]);

    let mut tops = Vec::new();
    for direction in [Direction::Forward, Direction::Forward, Direction::Forward]
        .into_iter()
        .chain([Direction::Backward, Direction::Backward, Direction::Backward])
    {
        screen.editor().scroll_view(1, direction, Movement::Move, &config.editor);
        tops.push(screen.draw().rows[0].clone());
    }

    assert_eq!(tops, ["line 1", WIDE, "-> line 2", WIDE, "line 1", "line 0"]);
}

#[test]
fn gk_steps_over_a_row_of_inline_text_that_opens_a_line() {
    let mut screen =
        Screen::new(&numbered_lines(30), soft_wrap(), (20, 8)).laid_out(text_before(14, WIDE));
    let config = screen.config();
    screen.editor().set_selection(Selection::point(14));
    screen.draw();

    screen.editor().move_visual_line_up(1, Movement::Move, &config.editor);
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
    screen.editor().set_selection(Selection::point(55));

    let frame = screen.draw();

    assert!(!frame.rows[0].starts_with('a'), "the view has to scroll for this to test anything");
    assert_eq!(frame.rows[1], frame.rows[0], "the virtual copy lines up with the text");
}

#[test]
fn the_gutter_marks_virtual_rows_down_to_the_bottom_of_the_view() {
    let mut screen = Screen::new(&numbered_lines(3), EditorConfig::default(), (20, 6))
        .laid_out(rows_after(0, 20));
    screen.env.gutters.register(Box::new(MarkVirtualRows));

    let frame = screen.draw();

    let gutter: String = frame.rows.iter().map(|row| &row[..1]).collect();
    assert_eq!(gutter, "|vvvvv");
}

#[test]
fn the_gutter_marks_virtual_rows_after_the_last_line() {
    let mut screen = Screen::new("a", EditorConfig::default(), (20, 6)).laid_out(rows_after(0, 3));
    screen.env.gutters.register(Box::new(MarkVirtualRows));

    let frame = screen.draw();

    let gutter: String = frame.rows.iter().map(|row| row.get(..1).unwrap_or(" ")).collect();
    assert_eq!(gutter, "|vvv  ");
}

#[test]
fn a_layout_can_follow_the_cursor() {
    let mut screen =
        Screen::new(&numbered_lines(5), EditorConfig::default(), (20, 8)).laid_out(UnderCursor);
    let config = screen.config();
    let frame = screen.draw();
    assert_eq!(frame.rows[..3], ["line 0", "^", "line 1"]);

    screen.editor().move_line_down(1, Movement::Move, &config.editor);
    let frame = screen.draw();

    assert_eq!(frame.rows[..4], ["line 0", "line 1", "^", "line 2"]);
    assert_eq!(frame.cursor, Some((0, 1)));
}

#[test]
fn j_and_k_step_over_a_row_of_inline_text_that_opens_a_line() {
    let text = "L0 long line\nabcdefgh\nxyzuvwrst\n";
    let mut screen = Screen::new(text, soft_wrap(), (20, 8)).laid_out(text_before(13, WIDE));
    let config = screen.config();
    screen.editor().set_selection(Selection::point(14));
    let frame = screen.draw();
    assert_eq!(frame.rows[..4], ["L0 long line", WIDE, "-> abcdefgh", "xyzuvwrst"]);
    assert_eq!(frame.cursor, Some((4, 2)), "on `b`");

    screen.editor().move_line_down(1, Movement::Move, &config.editor);
    let down = screen.draw();
    screen.editor().move_line_up(1, Movement::Move, &config.editor);
    screen.draw();
    screen.editor().move_line_up(1, Movement::Move, &config.editor);
    let up = screen.draw();

    assert_eq!(down.cursor, Some((4, 3)), "straight down, not to the end of the line");
    assert_eq!(up.cursor, Some((4, 0)), "and up to the same column two lines above");
}

#[test]
fn j_onto_a_line_that_opens_with_inline_text_keeps_the_row_within_the_line() {
    let text = "aaaa bbbb cccc\nxxxx yyyy zzzz\n";
    let mut screen = Screen::new(text, soft_wrap(), (12, 8)).laid_out(text_before(15, WIDE));
    let config = screen.config();
    screen.editor().set_selection(Selection::point(11));
    let frame = screen.draw();
    // The 18 columns of inline text fill the 12-wide row and wrap onto the next.
    assert_eq!(
        frame.rows[..6],
        ["aaaa bbbb", "-> cccc", "@@@@@@@@@@@@", "-> @@@@@@", "-> xxxx yyyy", "->  zzzz"]
    );
    assert_eq!(frame.cursor, Some((4, 1)), "on the second row of line 0");

    screen.editor().move_line_down(1, Movement::Move, &config.editor);
    screen.draw();

    // The second row of line 1's own text, not its second row counting the inline text.
    assert_eq!(screen.cursor_char(), 25);
}

#[test]
fn the_cursor_is_drawn_when_it_sits_before_the_view_anchor() {
    let config = EditorConfig { scrolloff: 0, ..soft_wrap() };
    let text = "aaaa bbbb cccc dddd eeee ffff\nnext\n";
    let mut screen = Screen::new(text, config, (12, 3));
    let config = screen.config();
    screen.draw();
    screen.editor().set_selection(Selection::point(20));
    screen.editor().scroll_view(1, Direction::Forward, Movement::Move, &config.editor);
    screen.draw();

    // Back onto the first row of the line, which is above the anchor the scroll left mid-line.
    screen.editor().set_selection(Selection::point(1));
    let frame = screen.draw();

    assert_eq!(frame.rows[0], "aaaa bbbb");
    assert_eq!(frame.cursor, Some((1, 0)));
}

#[test]
fn the_cursor_is_drawn_when_the_view_is_anchored_at_the_end_of_the_text() {
    let config = EditorConfig { scrolloff: 0, ..soft_wrap() };
    let mut screen = Screen::new("xxxxxxxxxxx x xx  xxxxxxxxxx\t", config, (37, 3))
        .laid_out(text_before(14, "@@@@@@@@"));
    let config = screen.config();
    screen.draw();

    // The scroll leaves the anchor at the end of the text; the move puts the cursor above it.
    screen.editor().scroll_view(1, Direction::Forward, Movement::Move, &config.editor);
    screen.draw();
    screen.editor().move_visual_line_up(1, Movement::Move, &config.editor);
    let frame = screen.draw();

    assert_eq!(screen.cursor_char(), 3);
    assert_eq!(frame.cursor, Some((3, 0)), "drawn, not lost above the anchor");
}

#[test]
fn goto_window_does_not_scroll_when_both_margins_do_not_fit() {
    let mut screen = Screen::new(&numbered_lines(5), EditorConfig::default(), (8, 3));
    let config = screen.config();
    screen.editor().set_selection(Selection::point(35));
    let before = screen.draw();
    assert_eq!(before.rows, ["line 4", "", ""], "the last line, then the end of the document");

    screen.editor().goto_window(ViewAlign::Top, Movement::Move, &config.editor);
    let after = screen.draw();

    assert_eq!(after.rows, before.rows, "the view stays where it is");
    assert_eq!(screen.cursor_char(), 35, "and so does the cursor");
}

#[test]
fn scrolling_up_leaves_a_cursor_that_is_already_in_view_alone() {
    let config = EditorConfig { scrolloff: 1, ..EditorConfig::default() };
    let mut screen = Screen::new("abc\ndef\nghi\n", config, (8, 4));
    let config = screen.config();
    screen.editor().set_selection(Selection::point(10));
    screen.draw();

    // The view is already at the top, so this cannot scroll.
    screen.editor().scroll_view(1, Direction::Backward, Movement::Move, &config.editor);
    screen.draw();

    assert_eq!(screen.cursor_char(), 10, "still on `i`");
}

#[test]
fn aligning_counts_rows_of_inline_text_before_the_first_character() {
    let mut screen = Screen::new(&numbered_lines(8), soft_wrap(), (11, 8))
        .laid_out(text_before(0, "@@@@@@@@@@@@"));
    screen.editor().set_selection(Selection::point(8));
    screen.draw();

    screen.editor().align_view(ViewAlign::Top);
    let frame = screen.draw();

    assert_eq!(frame.rows[7], "line 7", "the view stops at the last row, with none left blank");
}

#[test]
fn a_view_aligned_row_stays_at_the_left_edge_when_the_text_scrolls() {
    let line = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ01234567";
    let fixed = Fixed { pinned_after: vec![(0, "a message")], ..Fixed::default() };
    let mut screen =
        Screen::new(&format!("{line}\nnext\n"), EditorConfig::default(), (20, 6)).laid_out(fixed);
    screen.editor().set_selection(Selection::point(55));

    let frame = screen.draw();

    assert!(!frame.rows[0].starts_with('a'), "the view has to scroll for this to test anything");
    assert_eq!(frame.rows[1], "a message", "the row is where the reader is looking");
}

/// Floats a `Placed` taking `rect` at `z_index`, and hands back what it is told.
fn float(screen: &mut Screen, rect: Rect, z_index: u8) -> Told {
    float_in_parts(screen, rect, None, z_index).1
}

/// As [`float`], drawing in `parts` of `rect` when given; hands back its id too.
fn float_in_parts(
    screen: &mut Screen,
    rect: Rect,
    parts: Option<Vec<Rect>>,
    z_index: u8,
) -> (WidgetId, Told) {
    let told = Arc::new(Mutex::new(None));
    let placed = Placed { rect, told: Arc::clone(&told), parts };
    let float = FloatingFocusEntry::new(Box::new(placed), ModeId::new("test.placed"));
    let id = rand::random();
    screen.window.add_floating_widget_with_id(id, FloatingEntry::Focus(float), z_index);
    (id, told)
}

#[test]
fn a_floating_widget_is_placed_against_the_cursor_drawn_beneath_it() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    screen.editor().set_selection(Selection::point(8));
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
fn the_editor_tells_where_it_drew_a_character_past_inline_text() {
    let text = "let a = run();\n";
    let mut screen =
        Screen::new(text, EditorConfig::default(), (40, 10)).laid_out(text_before(5, ": u32"));

    screen.draw();

    let document = &screen.editor().document;
    assert_eq!(document.cell_of(4), Some((4, 0).into()), "before the hint");
    assert_eq!(document.cell_of(8), Some((13, 0).into()), "`r`, after the hint");
}

#[test]
fn the_editor_tells_where_it_drew_a_character_on_a_wrapped_row() {
    let mut screen = Screen::new("0123456789 abcdefghij\n", soft_wrap(), (16, 6));

    let frame = screen.draw();

    let cell = screen.editor().document.cell_of(16).expect("drawn");
    assert_eq!(cell.y, 1, "on the second row");
    assert_eq!(frame.rows[1].chars().nth(usize::from(cell.x)), Some('f'));
}

#[test]
fn the_editor_tells_of_no_cell_for_a_character_scrolled_out_of_view() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 5));

    screen.draw();

    assert!(screen.editor().document.cell_of(0).is_some());
    assert_eq!(screen.editor().document.cell_of(numbered_lines(29).len()), None);
}

#[test]
fn a_floating_widgets_area_is_blanked_before_it_draws() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    float(&mut screen, Rect::new(0, 0, 3, 1), 1);

    assert_eq!(screen.draw().rows[0], "    a = run();");
}

#[test]
fn only_the_parts_a_floating_widget_draws_in_are_blanked() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    let parts = vec![Rect::new(0, 0, 3, 1), Rect::new(8, 0, 2, 1)];
    float_in_parts(&mut screen, Rect::new(0, 0, 10, 1), Some(parts), 1);

    assert_eq!(screen.draw().rows[0], "    a =   n();");
}

#[test]
fn what_a_floating_widget_works_out_placing_itself_is_there_when_it_draws() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    screen.editor().set_selection(Selection::point(8));
    let float = FloatingRenderOnlyEntry::new(Box::new(Marker::default()));
    screen.window.add_floating_widget_with_id(rand::random(), FloatingEntry::RenderOnly(float), 1);

    let frame = screen.draw();

    assert_eq!(frame.rows[0].chars().nth(10), Some('*'), "two right of the cursor at 8");
}

/// Placed nowhere, yet draws a mark at the top left whenever it is rendered.
struct Nowhere;

impl Renderable for Nowhere {
    fn render(
        &mut self,
        _area: Rect,
        buf: &mut TuiBuffer,
        _ctx: &ViewContext,
        _current: CurrentWidgetContext,
    ) {
        buf[(0, 0)].set_symbol("#");
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for Nowhere {}

impl Floatable for Nowhere {
    fn place(&mut self, _space: FloatSpace<'_>, _ctx: &ViewContext) -> FloatPlacement {
        FloatPlacement::hidden()
    }
}

#[test]
fn a_floating_widget_placed_nowhere_is_not_blanked_rendered_hit_or_kept_clear_of() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    let id = rand::random();
    let nowhere = FloatingFocusEntry::new(Box::new(Nowhere), ModeId::new("test.nowhere"));
    screen.window.add_floating_widget_with_id(id, FloatingEntry::Focus(nowhere), 1);
    let above = float(&mut screen, Rect::new(0, 5, 10, 1), 2);

    let frame = screen.draw();

    assert!(frame.rows[0].starts_with("let a"), "neither blanked nor drawn over");
    assert_ne!(screen.window.widget_at(1, 0).map(|widget| widget.id.widget_id()), Some(id));
    let beneath = above.lock().as_ref().map(|(_, beneath)| beneath.clone());
    assert_eq!(beneath, Some(Vec::new()), "nothing beneath the float above it");
}

#[test]
fn the_mouse_reaches_past_a_floating_widget_where_it_draws_nothing() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 10));
    let parts = vec![Rect::new(0, 0, 3, 1)];
    let (id, _) = float_in_parts(&mut screen, Rect::new(0, 0, 10, 3), Some(parts), 1);
    screen.draw();

    let at = |x, y| screen.window.widget_at(x, y).map(|widget| widget.id.widget_id());

    assert_eq!(at(1, 0), Some(id));
    assert_eq!(at(5, 2), Some(screen.window.main_widget_info().id.widget_id()));
}

#[test]
fn only_the_parts_a_floating_widget_draws_in_are_kept_clear_of() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (40, 10));
    let parts = vec![Rect::new(0, 2, 4, 1), Rect::new(6, 2, 4, 5)];
    float_in_parts(&mut screen, Rect::new(0, 2, 10, 5), Some(parts.clone()), 1);
    let told = float(&mut screen, Rect::new(0, 8, 10, 1), 2);

    screen.draw();

    assert_eq!(told.lock().as_ref().map(|(_, beneath)| beneath.clone()), Some(parts));
}

/// What the editor says the next frame shows, asked before that frame is drawn. Checked against
/// what the frame lists and against the screen, and the frame is drawn again to see that the
/// view has stopped moving.
fn asked_then_drawn(screen: &mut Screen) -> (Vec<Shown>, Frame) {
    let config = screen.config();
    let document = &screen.editor().document;
    let (asked, text) = document
        .with_shown(&config.editor, |buffer, shown| (shown.to_vec(), buffer.rope.clone()))
        .expect("drawn before");
    let frame = screen.draw();

    assert_eq!(asked, screen.editor().document.drawn(), "what was asked is what was drawn");
    assert!(!asked.is_empty());
    let text = text.slice(..);
    let right = screen.area.right();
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

    let view = screen.editor().document.state.view_position;
    screen.draw();
    assert_eq!(screen.editor().document.state.view_position, view, "a second frame moves nothing");
    (asked, frame)
}

#[test]
fn nothing_is_shown_before_the_first_frame() {
    let mut screen = Screen::new("text\n", EditorConfig::default(), (20, 5));
    let config = screen.config();

    let asked = screen.editor().document.with_shown(&config.editor, |_, shown| shown.to_vec());

    assert_eq!(asked, None);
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
    let before = screen.editor().document.drawn().to_vec();

    screen.editor().goto_line(81, Movement::Move);
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_ne!(asked, before, "not what the last frame showed");
    let (_, row) = frame.cursor.expect("the cursor is on screen");
    assert!(frame.rows[row as usize].starts_with("line 80"));

    screen.editor().goto_line(3, Movement::Move);
    let (_, frame) = asked_then_drawn(&mut screen);
    assert!(frame.rows.contains(&"line 2".to_string()), "and back up");
}

#[test]
fn a_view_that_starts_some_rows_into_its_anchor_line_is_told() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 10))
        .laid_out(rows_after(0, 4));
    let config = screen.config();
    screen.draw();

    screen.editor().scroll_view(4, Direction::Forward, Movement::Move, &config.editor);
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert!(screen.editor().document.state.view_position.vertical_offset > 0);
    assert_eq!(frame.rows[..2], ["~", "line 1"]);
    assert_eq!((asked[0].char_idx, asked[0].cell.y), (7, 1), "line 0 is above the view");
}

#[test]
fn wrapped_rows_are_told() {
    let text = "aaaa bbbb cccc dddd eeee ffff\nnext\n".repeat(8);
    let mut screen = Screen::new(&text, soft_wrap(), (12, 6));
    screen.draw();

    screen.editor().set_selection(Selection::point(text.len() / 2));
    let (asked, _) = asked_then_drawn(&mut screen);

    let rows: std::collections::BTreeSet<u16> = asked.iter().map(|shown| shown.cell.y).collect();
    assert_eq!(rows.len(), 6, "text on every row");
}

#[test]
fn a_line_scrolled_sideways_is_told() {
    let line = format!("{}x{}\n", "a".repeat(60), "b".repeat(60));
    let mut screen = Screen::new(&line, EditorConfig::default(), (20, 5));
    screen.draw();

    screen.editor().set_selection(Selection::point(60));
    let (asked, _) = asked_then_drawn(&mut screen);

    assert!(screen.editor().document.state.view_position.horizontal_offset > 0);
    assert!(asked.iter().any(|shown| shown.char_idx == 60), "`x` is in view");
    assert!(asked.iter().all(|shown| shown.char_idx != 0), "the start of the line is not");
}

#[test]
fn inline_text_moves_what_is_told_and_is_not_itself_told() {
    let mut screen = Screen::new("let a = run();\n", EditorConfig::default(), (40, 5))
        .laid_out(text_before(5, ": u32"));
    screen.draw();

    screen.editor().set_selection(Selection::point(8));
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
    let config = screen.config();
    screen.draw();

    screen.editor().move_line_down(1, Movement::Move, &config.editor);
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_eq!(frame.rows[..4], ["line 0", "line 1", "^", "line 2"]);
    let line_2 = asked.iter().find(|shown| shown.char_idx == 14).expect("line 2 is in view");
    assert_eq!(line_2.cell.y, 3, "under the row the cursor's line now has");
}

#[test]
fn tabs_and_wide_characters_are_told_with_the_columns_they_take() {
    let mut screen = Screen::new("\tone 中文 two\n", EditorConfig::default(), (30, 5));
    let indent = screen.config().editor.indent_width;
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
fn asking_leaves_a_pending_alignment_for_the_frame() {
    let mut screen = Screen::new(&numbered_lines(60), EditorConfig::default(), (20, 10));
    screen.draw();
    screen.editor().goto_line(31, Movement::Move);
    screen.draw();

    screen.editor().align_view(ViewAlign::Top);
    let config = screen.config();
    screen.editor().document.with_shown(&config.editor, |_, _| ());
    assert_eq!(screen.editor().document.state.align_on_next_render, Some(ViewAlign::Top));
    let (_, frame) = asked_then_drawn(&mut screen);

    // A scrolloff of 3 above the cursor's line.
    assert_eq!(frame.rows[..4], ["line 27", "line 28", "line 29", "line 30"]);
    assert_eq!(screen.editor().document.state.align_on_next_render, None);
}

#[test]
fn the_text_beside_a_gutter_is_told_where_the_gutter_leaves_it() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 6));
    screen.env.gutters.register(Box::new(MarkVirtualRows));
    screen.draw();

    screen.editor().goto_line(21, Movement::Move);
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert!(frame.rows.iter().all(|row| row.starts_with('|')));
    assert!(asked.iter().all(|shown| shown.cell.x >= 1));
}

#[test]
fn a_view_anchored_in_the_middle_of_a_row_is_told_from_the_start_of_that_row() {
    let mut screen = Screen::new(&numbered_lines(30), EditorConfig::default(), (20, 6));
    screen.draw();

    // Where an edit in another view of the buffer can leave the anchor.
    screen.editor().document.state.view_position.anchor = 3;
    let (asked, frame) = asked_then_drawn(&mut screen);

    assert_eq!(frame.rows[0], "line 0");
    assert_eq!((asked[0].char_idx, asked[0].cell.x), (0, 0));
}

#[test]
fn a_view_with_no_rows_stays_where_it_is() {
    let mut screen = Screen::new(&numbered_lines(60), EditorConfig::default(), (20, 10));
    screen.draw();
    screen.editor().goto_line(41, Movement::Move);
    screen.draw();
    let view = screen.editor().document.state.view_position;
    let area = screen.area;

    screen.area = Rect::new(0, 0, 20, 0);
    screen.editor().align_view(ViewAlign::Center);
    for _ in 0..3 {
        screen.draw();
        assert_eq!(screen.editor().document.state.view_position, view);
    }

    screen.area = area;
    let frame = screen.draw();
    assert_eq!(frame.rows[5], "line 40", "the alignment waited for a frame with room");
}

/// The frame `keys` end in when no frame is drawn between them, which has to be the one they end
/// in when each is followed by a frame.
fn batched(make: impl Fn() -> Screen, keys: &[fn(&mut Editor, &EditorConfig)]) -> Frame {
    let run = |frame_between: bool| {
        let mut screen = make();
        let config = screen.config();
        screen.draw();
        for key in keys {
            key(screen.editor(), &config.editor);
            if frame_between {
                screen.draw();
            }
        }
        let frame = screen.draw();
        (screen.cursor_char(), frame)
    };
    let (at, frame) = run(false);
    let (at_with_frames, with_frames) = run(true);
    assert_eq!(frame.rows, with_frames.rows);
    assert_eq!((at, frame.cursor), (at_with_frames, with_frames.cursor));
    frame
}

fn hundred_lines() -> Screen {
    Screen::new(&numbered_lines(100), EditorConfig::default(), (20, 10))
}

#[test]
fn going_to_a_row_of_the_window_right_after_a_jump_goes_to_a_row_of_where_the_jump_landed() {
    let top = batched(
        hundred_lines,
        &[
            |editor, _| editor.goto_line(81, Movement::Move),
            |editor, config| editor.goto_window(ViewAlign::Top, Movement::Move, config),
        ],
    );
    let centre = batched(
        hundred_lines,
        &[
            |editor, _| editor.goto_line(81, Movement::Move),
            |editor, config| editor.goto_window(ViewAlign::Center, Movement::Move, config),
        ],
    );
    let bottom = batched(
        hundred_lines,
        &[
            |editor, _| editor.goto_line(81, Movement::Move),
            |editor, config| editor.goto_window(ViewAlign::Bottom, Movement::Move, config),
        ],
    );

    // The jump leaves line 80 a scrolloff of 3 above the last of ten rows.
    assert_eq!(top.rows[0], "line 74");
    assert_eq!(
        (top.cursor, centre.cursor, bottom.cursor),
        (Some((0, 3)), Some((0, 4)), Some((0, 6)))
    );
}

#[test]
fn scrolling_right_after_a_jump_scrolls_from_where_the_jump_landed() {
    let back = batched(
        hundred_lines,
        &[
            |editor, _| editor.goto_line(81, Movement::Move),
            |editor, config| editor.scroll_view(1, Direction::Backward, Movement::Move, config),
        ],
    );
    let on = batched(
        hundred_lines,
        &[
            |editor, _| editor.goto_line(81, Movement::Move),
            |editor, config| editor.scroll_view(2, Direction::Forward, Movement::Move, config),
        ],
    );

    assert_eq!(back.rows[0], "line 73");
    assert_eq!(on.rows[0], "line 76");
}

#[test]
fn scrolling_right_after_asking_for_an_alignment_keeps_both() {
    let frame = batched(
        hundred_lines,
        &[
            |editor, _| editor.goto_line(41, Movement::Move),
            |editor, _| editor.align_view(ViewAlign::Center),
            |editor, config| editor.scroll_view(2, Direction::Forward, Movement::Move, config),
        ],
    );

    // Line 40 in the middle of ten rows, then two rows on.
    assert_eq!(frame.rows[0], "line 37");
}

#[test]
fn centring_sideways_right_after_a_jump_back_up_measures_the_cursor_where_it_is() {
    let wide = || {
        let line = format!("{}\n", "abcdefghij".repeat(10));
        let mut screen = Screen::new(&line.repeat(100), EditorConfig::default(), (20, 10));
        screen.editor().goto_line(81, Movement::Move);
        screen.draw();
        screen
    };

    let frame = batched(
        wide,
        &[
            |editor, _| editor.set_selection(Selection::point(101 + 60)),
            |editor, config| editor.align_view_middle(config),
        ],
    );

    assert_eq!(frame.cursor, Some((10, 1)), "the second line's sixty-first character, mid-width");
}
