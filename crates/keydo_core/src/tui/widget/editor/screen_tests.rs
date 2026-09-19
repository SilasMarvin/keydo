//! Movements measured against what render draws, with layout providers putting inline text and
//! virtual lines into the text.

use std::path::PathBuf;
use std::sync::Arc;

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
use crate::movement::Direction;
use crate::movement::Movement;
use crate::selection::Selection;
use crate::test::runtime::NoopDispatchSink;
use crate::theme::ThemedStyle;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::ViewContext;
use crate::tui::widget::ViewEnv;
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
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::window::Window;
use crate::workspace::WorkspaceSnapshot;

const VIRTUAL: ThemedStyle = ThemedStyle::new("ui.virtual", Style::new());

/// Rows of `~` or of given text after lines, and text before chars, fixed for the test.
#[derive(Default)]
struct Fixed {
    rows_after: Vec<(usize, usize)>,
    line_after: Vec<(usize, &'static str)>,
    text_before: Vec<(usize, &'static str)>,
}

impl LayoutProvider for Fixed {
    fn layout(&self, _cx: &LayoutContext, sink: &mut LayoutSink) {
        for &(line, rows) in &self.rows_after {
            let lines = (0..rows).map(|_| VirtualLine { spans: vec![("~".into(), VIRTUAL)] });
            sink.virtual_lines(line, lines.collect());
        }
        for &(line, text) in &self.line_after {
            sink.virtual_lines(line, vec![VirtualLine { spans: vec![(text.into(), VIRTUAL)] }]);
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
        sink.virtual_lines(line, vec![VirtualLine { spans: vec![("^".into(), VIRTUAL)] }]);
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
        let view_env = ViewEnv {
            env: &self.env,
            workspace: WorkspaceSnapshot::new(PathBuf::new(), &roots),
            pending_keys: crate::keymap::PendingKeysSnapshot::default(),
        };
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
        Frame { rows, backgrounds, cursor: cursor.map(|info| info.primary.position) }
    }

    fn editor(&mut self) -> &mut Editor {
        let id = self.window.main_widget_info().id.widget_id();
        self.window
            .widget_any_mut(id)
            .and_then(|widget| widget.downcast_mut::<Editor>())
            .expect("the main widget is the editor")
    }

    fn config(&self) -> Arc<GlobalConfig> {
        Arc::clone(&self.env.config)
    }

    fn cursor_char(&mut self) -> usize {
        let editor = self.editor();
        let buffer = editor.document.buffer.read();
        editor.document.selection().primary().cursor(buffer.rope.slice(..))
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
    let soft_wrap = EditorConfig {
        soft_wrap: SoftWrapConfig { enable: true, ..SoftWrapConfig::default() },
        ..EditorConfig::default()
    };
    let text = "0123456789\nabcdefghij\n";
    let mut screen = Screen::new(text, soft_wrap, (40, 10)).laid_out(rows_after(0, 2));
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
