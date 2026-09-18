//! Movements measured against what render draws, with layout providers putting inline text and
//! virtual lines into the text.

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::RwLock;
use ratatui::buffer::Buffer as TuiBuffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::style::Style;
use ropey::Rope;

use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::config::EditorConfig;
use crate::config::GlobalConfig;
use crate::config::SoftWrapConfig;
use crate::context::RuntimeEnv;
use crate::dispatch::DispatchMessage;
use crate::dispatch::DispatchSink;
use crate::movement::Direction;
use crate::movement::Movement;
use crate::selection::Selection;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::ViewEnv;
use crate::tui::widget::document::ViewAlign;
use crate::tui::widget::document::decoration::DecorationContext;
use crate::tui::widget::document::decoration::DecorationProvider;
use crate::tui::widget::document::decoration::DecorationSink;
use crate::tui::widget::document::decoration::GlobalDecorationRegistry;
use crate::tui::widget::document::layout::GlobalLayoutRegistry;
use crate::tui::widget::document::layout::LayoutContext;
use crate::tui::widget::document::layout::LayoutProvider;
use crate::tui::widget::document::layout::LayoutSink;
use crate::tui::widget::document::layout::ThemedStyle;
use crate::tui::widget::document::layout::VirtualLine;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::window::Window;
use crate::window::WindowId;
use crate::workspace::WorkspaceSnapshot;

const VIRTUAL: ThemedStyle = ThemedStyle::new("ui.virtual", Style::new());

/// Rows of `~` after lines, and text before chars, fixed for the test.
#[derive(Default)]
struct Fixed {
    rows_after: Vec<(usize, usize)>,
    text_before: Vec<(usize, &'static str)>,
}

impl LayoutProvider for Fixed {
    fn layout(&self, _cx: &LayoutContext, sink: &mut LayoutSink) {
        for &(line, rows) in &self.rows_after {
            let lines = (0..rows).map(|_| VirtualLine { spans: vec![("~".into(), VIRTUAL)] });
            sink.virtual_lines(line, lines.collect(), 0);
        }
        for &(char_idx, text) in &self.text_before {
            sink.inline_text(char_idx, text, VIRTUAL);
        }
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

struct NoopSink;

impl DispatchSink for NoopSink {
    fn dispatch(&self, _window_id: WindowId, _message: DispatchMessage) {}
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
    fn new(text: &str, fixed: Fixed, width: u16, height: u16) -> Self {
        Self::with(
            text,
            fixed,
            EditorConfig::default(),
            GlobalDecorationRegistry::new(),
            (width, height),
        )
    }

    fn with(
        text: &str,
        fixed: Fixed,
        config: EditorConfig,
        decorations: GlobalDecorationRegistry,
        (width, height): (u16, u16),
    ) -> Self {
        let env = crate::test::runtime::env(config, decorations);
        let layouts = GlobalLayoutRegistry::new();
        layouts.register(Box::new(fixed));
        let buffer = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "screen".into() },
            Rope::from_str(text),
            None,
        );
        let editor = Editor::new(
            Arc::new(RwLock::new(buffer)),
            NoopEditorMovementFactory.create(),
            Arc::new(layouts),
        );
        let window = Window::new(
            width,
            height,
            FocusEntry::new(Box::new(editor), NoopEditorMovementFactory.default_mode()),
            Arc::new(NoopSink),
            None,
            None,
        );
        Self { env, window, area: Rect::new(0, 0, width, height) }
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

#[test]
fn j_and_k_keep_the_drawn_column_across_inline_text() {
    let fixed = Fixed { text_before: vec![(5, ": u32")], ..Fixed::default() };
    let mut screen = Screen::new("let a = run();\nprintln!(\"{a}\");\n", fixed, 40, 10);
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
    let fixed = Fixed { rows_after: vec![(0, 2)], ..Fixed::default() };
    let text = "0123456789\nabcdefghij\n";
    let mut screen =
        Screen::with(text, fixed, soft_wrap, GlobalDecorationRegistry::new(), (40, 10));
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
    let fixed = Fixed { text_before: vec![(10, "123456")], ..Fixed::default() };
    let mut screen = Screen::new(&line, fixed, 20, 5);
    let config = screen.config();
    screen.editor().set_selection(Selection::point(30));
    screen.draw();

    screen.editor().align_view_middle(&config.editor);
    let frame = screen.draw();

    assert_eq!(frame.cursor, Some((10, 0)), "`x` is drawn mid-width");
}

#[test]
fn a_line_drawn_at_the_top_is_followed_by_its_own_next_line() {
    let fixed = Fixed { rows_after: vec![(0, 2)], ..Fixed::default() };
    let mut screen = Screen::new(&numbered_lines(10), fixed, 20, 5);
    let config = screen.config();
    screen.draw();

    // Past line 0 and the two rows after it.
    screen.editor().scroll_view(3, Direction::Forward, Movement::Move, &config.editor);
    let frame = screen.draw();

    assert_eq!(frame.rows[..3], ["line 1", "line 2", "line 3"]);
}

#[test]
fn goto_window_bottom_stays_in_view_with_virtual_rows_above() {
    let fixed = Fixed { rows_after: vec![(1, 3)], ..Fixed::default() };
    let mut screen = Screen::new(&numbered_lines(30), fixed, 20, 10);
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
    let fixed = Fixed { rows_after: vec![(2, 3)], ..Fixed::default() };
    let mut screen = Screen::new(&numbered_lines(30), fixed, 20, 10);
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
    let fixed = Fixed { rows_after: vec![(25, 5)], ..Fixed::default() };
    let mut screen = Screen::new(&numbered_lines(30), fixed, 20, 10);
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
    let decorations = GlobalDecorationRegistry::new();
    decorations.register(Box::new(PaintVisible));
    let mut screen = Screen::with(
        &numbered_lines(100),
        Fixed::default(),
        EditorConfig::default(),
        decorations,
        (20, 10),
    );
    screen.draw();

    screen.editor().goto_line(81, Movement::Move);
    let frame = screen.draw();

    let (_, row) = frame.cursor.expect("the cursor is on screen");
    assert!(frame.rows[row as usize].starts_with("line 80"));
    assert_eq!(frame.backgrounds[row as usize], PAINTED);
}

#[test]
fn lines_below_a_view_that_starts_inside_virtual_rows_are_painted() {
    let decorations = GlobalDecorationRegistry::new();
    decorations.register(Box::new(PaintVisible));
    let fixed = Fixed { rows_after: vec![(0, 4)], ..Fixed::default() };
    let mut screen =
        Screen::with(&numbered_lines(30), fixed, EditorConfig::default(), decorations, (20, 10));
    let config = screen.config();
    screen.draw();

    // The last of the four rows after line 0 at the top.
    screen.editor().scroll_view(4, Direction::Forward, Movement::Move, &config.editor);
    let frame = screen.draw();

    assert_eq!(frame.rows[..3], ["~", "line 1", "line 2"]);
    assert_eq!(frame.backgrounds[1], PAINTED);
    assert_eq!(frame.backgrounds[2], PAINTED);
}
