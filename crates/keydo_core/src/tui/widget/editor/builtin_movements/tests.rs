use keydo_types::WindowId;
use ratatui::layout::Rect;
use ropey::Rope;
use smallvec::smallvec;

use super::*;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::buffer::shared::SharedBuffer;
use crate::catalog::Catalogs;
use crate::config::EditorConfig;
use crate::config::ThemeConfig;
use crate::indent::IndentStyle;
use crate::indent::IndentWidth;
use crate::indent::Indentation;
use crate::indent::TabWidth;
use crate::line_ending::LineEnding;
use crate::position::Position;
use crate::test::engine;
use crate::test::plain;
use crate::test::print;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;

/// Editor over an in-memory buffer.
fn editor(text: &str) -> Editor {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "test".into() },
        Rope::from_str(text),
        None,
    );
    Editor::new(SharedBuffer::new(buffer), NoopEditorMovementFactory.create(), WindowId::new(1))
}

/// Runs `run` with a 20 by 10 area and the view of a window configured with `config`.
fn laid_out<R>(config: &EditorConfig, run: impl FnOnce(Rect, Ctx<'_, InWindow>) -> R) -> R {
    laid_out_in(config, 20, 10, run)
}

fn laid_out_in<R>(
    config: &EditorConfig,
    width: u16,
    height: u16,
    run: impl FnOnce(Rect, Ctx<'_, InWindow>) -> R,
) -> R {
    engine::viewing(config.clone(), |view| run(Rect::new(0, 0, width, height), view))
}

fn test_config() -> EditorConfig {
    EditorConfig { scrolloff: 2, ..EditorConfig::default() }
}

/// A 30-line document ("line 0\n" .. "line 29\n").
fn editor_30_lines() -> Editor {
    let text: String = (0..30).map(|i| format!("line {i}\n")).collect();
    editor(&text)
}

fn line(editor: &Editor, line: usize) -> usize {
    editor.document.buffer.read().rope.line_to_char(line)
}

fn cursor_line(editor: &Editor) -> usize {
    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    slice.char_to_line(editor.document.selection().primary().cursor(slice))
}

fn cursor_col(editor: &Editor) -> usize {
    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    let pos = editor.document.selection().primary().cursor(slice);
    pos - slice.line_to_char(slice.char_to_line(pos))
}

fn j(editor: &mut Editor, config: &EditorConfig) {
    laid_out(config, |area, view| {
        editor.move_visual_line_down(1, Movement::Move, area, None, view)
    });
}
fn gj(editor: &mut Editor, config: &EditorConfig) {
    laid_out(config, |area, view| editor.move_line_down(1, Movement::Move, area, None, view));
}
fn gk(editor: &mut Editor, config: &EditorConfig) {
    laid_out(config, |area, view| editor.move_line_up(1, Movement::Move, area, None, view));
}

#[test]
fn test_scroll_view_pulls_cursor_only_at_scrolloff() {
    let mut editor = editor_30_lines();
    let config = test_config();
    editor.set_selection(Selection::point(line(&editor, 5)));

    // A cursor still inside the scrolloff bounds stays put.
    laid_out(&config, |area, view| {
        editor.scroll_view(1, Direction::Forward, Movement::Move, area, None, view)
    });
    assert_eq!(editor.document.saved_view().anchor, line(&editor, 1));
    assert_eq!(cursor_line(&editor), 5);

    // Scrolling the top edge (anchor + scrolloff) past the cursor pulls
    // the cursor along to the edge.
    laid_out(&config, |area, view| {
        editor.scroll_view(4, Direction::Forward, Movement::Move, area, None, view)
    });
    assert_eq!(editor.document.saved_view().anchor, line(&editor, 5));
    assert_eq!(cursor_line(&editor), 7);

    // Same on the way back up: the bottom edge is
    // anchor + height - 1 - scrolloff.
    editor.set_selection(Selection::point(line(&editor, 12)));
    laid_out(&config, |area, view| {
        editor.scroll_view(1, Direction::Backward, Movement::Move, area, None, view)
    });
    assert_eq!(editor.document.saved_view().anchor, line(&editor, 4));
    assert_eq!(cursor_line(&editor), 11);
}

#[test]
fn test_scroll_view_extend_keeps_anchor() {
    let mut editor = editor_30_lines();
    let config = test_config();
    editor.set_selection(Selection::point(0));

    laid_out(&config, |area, view| {
        editor.scroll_view(5, Direction::Forward, Movement::Extend, area, None, view)
    });
    let range = editor.document.selection().primary();
    assert_eq!(range.anchor, 0);
    assert_eq!(cursor_line(&editor), 7);

    // The Move flavour collapses the pulled selection to a point.
    editor.set_selection(Selection::point(0));
    editor.document.set_view(ViewPosition::default());
    laid_out(&config, |area, view| {
        editor.scroll_view(5, Direction::Forward, Movement::Move, area, None, view)
    });
    let range = editor.document.selection().primary();
    assert_eq!(range.anchor, range.head);
    assert_eq!(cursor_line(&editor), 7);
}

#[test]
fn test_goto_window() {
    let mut editor = editor_30_lines();
    let config = test_config();
    let anchor = line(&editor, 5);
    editor.set_selection(Selection::point(line(&editor, 8)));
    editor.document.set_view(ViewPosition { anchor, ..ViewPosition::default() });

    // Top/Bottom respect scrolloff; Center splits the full viewport.
    laid_out(&config, |area, view| {
        editor.goto_window(ViewAlign::Top, Movement::Move, area, None, view)
    });
    assert_eq!(cursor_line(&editor), 7);
    laid_out(&config, |area, view| {
        editor.goto_window(ViewAlign::Center, Movement::Move, area, None, view)
    });
    assert_eq!(cursor_line(&editor), 9);
    laid_out(&config, |area, view| {
        editor.goto_window(ViewAlign::Bottom, Movement::Move, area, None, view)
    });
    assert_eq!(cursor_line(&editor), 12);

    // Extend keeps the selection anchored at the original position;
    // extending backward keeps the grapheme under the original cursor
    // selected, so the anchor sits one past it.
    editor.set_selection(Selection::point(line(&editor, 9)));
    laid_out(&config, |area, view| {
        editor.goto_window(ViewAlign::Top, Movement::Extend, area, None, view)
    });
    let range = editor.document.selection().primary();
    assert_eq!(range.anchor, line(&editor, 9) + 1);
    assert_eq!(cursor_line(&editor), 7);
}

#[test]
fn test_goto_window_short_doc() {
    // 4 lines in a 10-row viewport: alignment targets the last row with
    // content (row 4, the line past the trailing newline), not row 9.
    let mut editor = editor("a\nb\nc\nd\n");
    let config = EditorConfig { scrolloff: 0, ..test_config() };

    laid_out(&config, |area, view| {
        editor.goto_window(ViewAlign::Top, Movement::Move, area, None, view)
    });
    assert_eq!(cursor_line(&editor), 0);
    laid_out(&config, |area, view| {
        editor.goto_window(ViewAlign::Center, Movement::Move, area, None, view)
    });
    assert_eq!(cursor_line(&editor), 2);
    laid_out(&config, |area, view| {
        editor.goto_window(ViewAlign::Bottom, Movement::Move, area, None, view)
    });
    assert_eq!(cursor_line(&editor), 4);
}

#[test]
fn test_align_view_middle() {
    let text = "x".repeat(100);
    let mut editor = editor(&text);
    let config = test_config();

    // Cursor at column 50 in a width-20 viewport: scroll to 50 - 20/2.
    editor.set_selection(Selection::point(50));
    laid_out(&config, |area, view| editor.align_view_middle(area, None, view));
    assert_eq!(editor.document.saved_view().horizontal_offset, 40);

    // Near the line start there is nothing to scroll.
    editor.set_selection(Selection::point(5));
    laid_out(&config, |area, view| editor.align_view_middle(area, None, view));
    assert_eq!(editor.document.saved_view().horizontal_offset, 0);

    // With soft wrap there is no horizontal scrolling to align: no-op.
    let mut soft_wrap_config = test_config();
    soft_wrap_config.soft_wrap.enable = true;
    editor.set_selection(Selection::point(50));
    laid_out(&soft_wrap_config, |area, view| editor.align_view_middle(area, None, view));
    assert_eq!(editor.document.saved_view().horizontal_offset, 0);
}

#[test]
fn test_visual_line_preserves_sticky_column_through_short_lines() {
    let mut editor = editor("hello\nhi\nworld\nhi\nfive\n");
    let config = test_config();
    editor.set_selection(Selection::point(4));

    j(&mut editor, &config);
    assert_eq!(cursor_line(&editor), 1);
    assert_eq!(cursor_col(&editor), 2);

    j(&mut editor, &config);
    assert_eq!(cursor_line(&editor), 2);
    assert_eq!(cursor_col(&editor), 4);

    j(&mut editor, &config);
    assert_eq!(cursor_line(&editor), 3);
    assert_eq!(cursor_col(&editor), 2);

    j(&mut editor, &config);
    assert_eq!(cursor_line(&editor), 4);
    assert_eq!(cursor_col(&editor), 4);
}

/// Apply what a block-cursor mode's settle would.
fn widen(editor: &mut Editor) {
    let selection = {
        let buffer_guard = editor.document.buffer.read();
        editor.document.selection().clone().min_width_1(buffer_guard.rope.slice(..))
    };
    editor.set_selection(selection);
}

#[test]
fn test_sticky_column_survives_widening_between_moves() {
    // Widening moves `head` but leaves `cursor()` and the sticky column alone, so a
    // j/k chain keeps its column either way.
    let mut editor = editor("hello\nhi\nworld\nhi\nfive\n");
    let config = test_config();
    editor.set_selection(Selection::point(4));
    widen(&mut editor);

    for (line, col) in [(1, 2), (2, 4), (3, 2), (4, 4)] {
        j(&mut editor, &config);
        widen(&mut editor);
        assert_eq!(cursor_line(&editor), line);
        assert_eq!(cursor_col(&editor), col);
    }
}

#[test]
fn test_visual_line_j_soft_wrap() {
    // Editor config uses `wrap_indicator = "-> "` (3 chars) by default,
    // viewport 12. Visual layout:
    //   row 0: "abcdefghijkl" cols 0..=11
    //   row 1: "-> " (cols 0..=2 wrap_ind), "mnopqrstu" cols 3..=11
    //   row 2: "-> " cols 0..=2, "vwxyz" cols 3..=7
    //   row 3: "bcde" cols 0..=3, "\n" col 4 (logical line 1, no wrap_ind)
    // Cursor at char 13 ('n', row 1 col 4). j → row 2 col 4 = 'w' (char 22).
    // j → row 3 col 4 — 'bcde' only fills cols 0..=3; the next grapheme
    // is the trailing '\n' at col 4 (char 31). The algorithm pins the
    // target col even when the row is short.
    let mut editor = editor("abcdefghijklmnopqrstuvwxyz\nbcde\n");
    let mut config = test_config();
    config.soft_wrap.enable = true;
    editor.set_selection(Selection::point(13));

    laid_out_in(&config, 12, 10, |area, view| {
        editor.move_visual_line_down(1, Movement::Move, area, None, view)
    });
    assert_eq!(
        editor.document.selection().primary().cursor(editor.document.buffer.read().rope.slice(..)),
        22,
    );

    laid_out_in(&config, 12, 10, |area, view| {
        editor.move_visual_line_down(1, Movement::Move, area, None, view)
    });
    assert_eq!(
        editor.document.selection().primary().cursor(editor.document.buffer.read().rope.slice(..)),
        31,
    );
}

#[test]
fn test_visual_line_extend_keeps_anchor() {
    let mut editor = editor("hello\nhi\nworld\n");
    let config = test_config();
    editor.set_selection(Selection::point(4));

    let original_anchor = editor.document.selection().primary().anchor;
    laid_out(&config, |area, view| {
        editor.move_visual_line_down(1, Movement::Extend, area, None, view)
    });
    // Anchor stays put even though the head moves down.
    assert_eq!(editor.document.selection().primary().anchor, original_anchor);
    assert_eq!(cursor_line(&editor), 1);
    // Cursor clamped to "hi".
    assert_eq!(cursor_col(&editor), 2);
}

#[test]
fn test_textual_line_keeps_sticky_column_too() {
    // `gj`/`gk` (`Textual` mode) keeps the sticky column just like `j`/`k`
    // does. The only behavior the two flavors differ on is soft-wrap
    // awareness, which isn't exercised here, so we just assert that the
    // column is preserved across a jump back up.
    let mut editor = editor("hello\nhi\nworld\n");
    let config = test_config();
    editor.set_selection(Selection::point(4));

    gj(&mut editor, &config);
    assert_eq!(cursor_col(&editor), 2);
    gk(&mut editor, &config);
    // Sticky column restored on the wider line.
    assert_eq!(cursor_col(&editor), 4);
}

#[test]
fn test_horizontal_move_clears_sticky_column() {
    // A horizontal jump should clear the sticky col so the next vertical
    // motion starts fresh from the new cursor column. `put_cursor` clears
    // it for non-extending moves; vertical motion then writes the new col.
    let mut editor = editor("hello\nhi\nworld\n");
    let config = test_config();
    editor.set_selection(Selection::point(4));

    // Build up a sticky col by jumping down twice.
    j(&mut editor, &config);
    j(&mut editor, &config);
    assert_eq!(
        editor.document.selection().primary().old_visual_position,
        Some(Position::new(0, 4))
    );

    // Horizontal move clears it.
    editor.transform_selection(|buffer, range| {
        let text = buffer.rope().slice(..);
        range.put_cursor(text, range.cursor(text) - 1, false)
    });
    assert_eq!(editor.document.selection().primary().old_visual_position, None);
}

#[test]
fn test_vertical_motion_preserves_sticky_column_per_cursor() {
    // With two cursors on a mixed-width buffer, each one should end up
    // with its own sticky column rather than the second range
    // inheriting state from the first.
    let mut editor = editor("hello\nhi\nworld\nshort\n");
    let config = test_config();
    // Cursor 1: line 0, col 4 (sticky col 4 will survive).
    // Cursor 2: line 2, col 1 (sticky col 1 will survive).
    let line2_start = line(&editor, 2);
    editor.set_selection(Selection::new(
        smallvec![Range::new(4, 4), Range::new(line2_start + 1, line2_start + 1)],
        0,
    ));

    laid_out(&config, |area, view| {
        editor.move_visual_line_down(1, Movement::Move, area, None, view)
    });

    // Each range should land on its expected line with the expected
    // sticky column, independently. Cursor 1 should jump from line 0
    // to line 1 (clamped to "hi", col 2), keeping col 4 as its sticky
    // column. Cursor 2 should jump from line 2 to line 3 (clamped to
    // "short", col 5), keeping col 1 as its sticky column.
    let ranges = editor.document.selection().ranges();
    assert_eq!(ranges.len(), 2);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    let first_pos = ranges[0].cursor(slice);
    let second_pos = ranges[1].cursor(slice);

    assert_eq!(slice.char_to_line(first_pos), 1);
    assert_eq!(ranges[0].old_visual_position, Some(Position::new(0, 4)));

    assert_eq!(slice.char_to_line(second_pos), 3);
    assert_eq!(ranges[1].old_visual_position, Some(Position::new(0, 1)));
}

// open_line_below: inserts a blank line below the cursor's line and
// lands the cursor at column 0 of the new blank line.
#[test]
fn test_open_line_below_inserts_blank_line_and_places_cursor_at_col0() {
    let mut editor = editor("hello\nworld");
    editor.set_selection(Selection::point(2)); // middle of "hello"
    let runtime = test_runtime();

    editor.open_line_below(1, &EditorConfig::default(), runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "hello\n\nworld");
    let pos = editor.document.selection().primary().cursor(slice);
    assert_eq!(slice.char_to_line(pos), 1, "cursor should land on the new blank line");
    assert_eq!(pos - slice.line_to_char(1), 0, "cursor should be at column 0");
}

// open_line_above: inserts a blank line above the cursor's line and
// lands the cursor at column 0 of the new blank line.
#[test]
fn test_open_line_above_inserts_blank_line_and_places_cursor_at_col0() {
    let mut editor = editor("hello\nworld");
    editor.set_selection(Selection::point(7)); // middle of "world"
    let runtime = test_runtime();

    editor.open_line_above(1, &EditorConfig::default(), runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "hello\n\nworld");
    let pos = editor.document.selection().primary().cursor(slice);
    assert_eq!(slice.char_to_line(pos), 1, "cursor should land on the new blank line");
    assert_eq!(pos - slice.line_to_char(1), 0, "cursor should be at column 0");
}

// open_line_below with multi-cursor: each cursor produces its own blank
// line; cursors collapse to single points at col 0 of each new line.
#[test]
fn test_open_line_below_multi_cursor() {
    let mut editor = editor("aaa\nbbb\nccc");
    let sel = Selection::new(smallvec![Range::point(1), Range::point(5)], 0);
    editor.set_selection(sel);
    let runtime = test_runtime();

    editor.open_line_below(1, &EditorConfig::default(), runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    // Each cursor's line gets a blank line inserted below it; the inserted
    // blank lines stack up.
    assert_eq!(slice.to_string(), "aaa\n\nbbb\n\nccc");
    let ranges = editor.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    for range in ranges {
        let pos = range.cursor(slice);
        assert_eq!(pos - slice.line_to_char(slice.char_to_line(pos)), 0);
    }
}

// insert_newline_below: inserts a blank line below the cursor's line
// WITHOUT moving the cursor.
#[test]
fn test_insert_newline_below_leaves_cursor_in_place() {
    let mut editor = editor("hello\nworld");
    editor.set_selection(Selection::point(2)); // middle of "hello"
    let runtime = test_runtime();

    editor.insert_newline_below(runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "hello\n\nworld");
    let pos = editor.document.selection().primary().cursor(slice);
    assert_eq!(slice.char_to_line(pos), 0, "cursor should stay on its original line");
    assert_eq!(
        pos - slice.line_to_char(0),
        2,
        "cursor column relative to its line should be unchanged",
    );
}

// insert_newline_above: inserts a blank line above the cursor's line
// WITHOUT moving the cursor.
#[test]
fn test_insert_newline_above_leaves_cursor_in_place() {
    let mut editor = editor("hello\nworld");
    editor.set_selection(Selection::point(7)); // middle of "world"
    let runtime = test_runtime();

    editor.insert_newline_above(runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "hello\n\nworld");
    let pos = editor.document.selection().primary().cursor(slice);
    // After inserting above the cursor's line, the cursor's character
    // position advances by one line ending, but it remains on "world"
    // at the same column.
    assert_eq!(slice.char_to_line(pos), 2, "cursor should still be on 'world'");
    assert_eq!(
        pos - slice.line_to_char(2),
        1,
        "cursor column relative to 'world' should be unchanged",
    );
}

#[test]
fn test_blank_lines_leave_every_selection_on_its_text() {
    let cases: [(&str, &str, &str); 10] = [
        ("#[\n|]#b", "#[\n|]#\nb", "\n#[\n|]#b"),
        ("a#[\n|]#b", "a#[\n|]#\nb", "\na#[\n|]#b"),
        ("#[a\n|]#b", "#[a\n|]#\nb", "\n#[a\n|]#b"),
        ("#[|a\n]#b", "#[|a\n]#\nb", "\n#[|a\n]#b"),
        ("a#[\n|]##(b|)#", "a#[\n|]#\n#(b|)#\n", "\na#[\n|]#\n#(b|)#"),
        ("a#[\r\n|]#b\r\n", "a#[\r\n|]#\r\nb\r\n", "\r\na#[\r\n|]#b\r\n"),
        ("#[|]#", "#[|]#\n", "\n#[|]#"),
        ("a#[|]#", "a#[|]#\n", "\na#[|]#"),
        ("a\n#[|]#", "a\n#[|]#\n", "a\n\n#[|]#"),
        ("#[a|]#b#(|)#", "#[a|]#b#(|)#\n\n", "\n\n#[a|]#b#(|)#"),
    ];
    for (before, below, above) in cases {
        for (open, after) in [(Open::Below, below), (Open::Above, above)] {
            let (text, selection) = print(before);
            let mut editor = editor(&text);
            editor.document.buffer.write().line_ending =
                if text.contains('\r') { LineEnding::Crlf } else { LineEnding::LF };
            editor.set_selection(selection);

            editor.add_blank_lines(test_runtime(), open);

            let rope = editor.document.buffer.read().rope.clone();
            assert_eq!(plain(rope, editor.document.selection()), after, "{before:?}");
        }
    }
}

// Two cursors on the same line should produce ONE new line per cursor
#[test]
fn test_insert_newline_below_same_line_cursors_yield_two_lines() {
    let mut editor = editor("hello\nworld");
    let sel = Selection::new(smallvec![Range::point(1), Range::point(4)], 0);
    editor.set_selection(sel);
    let runtime = test_runtime();

    editor.insert_newline_below(runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(
        slice.to_string(),
        "hello\n\n\nworld",
        "two cursors on the same line should produce two new blank lines",
    );
    let ranges = editor.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    for range in ranges {
        let pos = range.cursor(slice);
        assert_eq!(slice.char_to_line(pos), 0, "cursors should stay on their original line");
    }
}

// Two cursors on the same line pressing `o` should produce two new lines
// with each cursor landing on its own new line.
#[test]
fn test_open_line_below_same_line_cursors_yield_two_lines() {
    let mut editor = editor("hello\nworld");
    let sel = Selection::new(smallvec![Range::point(1), Range::point(4)], 0);
    editor.set_selection(sel);
    let runtime = test_runtime();

    editor.open_line_below(1, &EditorConfig::default(), runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "hello\n\n\nworld");
    let ranges = editor.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    let positions: Vec<usize> = ranges.iter().map(|r| r.cursor(slice)).collect();
    assert_eq!(positions, vec![6, 7], "each cursor lands on its own new blank line");
}

#[test]
fn test_replace_with_char_point_with_count() {
    let mut editor = editor("hello");
    editor.set_selection(Selection::point(0));
    let runtime = test_runtime();

    editor.replace_with_char('x', 3, runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "xxxlo");
    let range = editor.document.selection().primary();
    assert!(range.is_empty());
    assert_eq!(range.head, 0);
}

#[test]
fn test_replace_with_char_point_count_expands_to_count() {
    let mut editor = editor("abc");
    editor.set_selection(Selection::point(1));
    let runtime = test_runtime();

    editor.replace_with_char('x', 5, runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "axxxxx");
    let range = editor.document.selection().primary();
    assert!(range.is_empty());
    assert_eq!(range.head, 1);
}

#[test]
fn test_replace_with_char_counts_from_a_widened_cursor() {
    // A block-cursor mode hands this a one-grapheme range, not an empty one, so a
    // count has to span from the range's start rather than key off emptiness.
    let mut editor = editor("hello");
    editor.set_selection(Selection::point(0));
    widen(&mut editor);

    editor.replace_with_char('x', 3, test_runtime());

    let buffer_guard = editor.document.buffer.read();
    assert_eq!(buffer_guard.rope.slice(..).to_string(), "xxxlo");
}

#[test]
fn test_replace_with_char_count_stops_at_the_next_cursor() {
    for (text, cursors, expected) in [
        ("abcdefgh", [0, 2], "xxxxxfgh"),
        ("abcdefgh", [0, 3], "xxxxxxgh"),
        ("abcdefgh", [0, 4], "xxxdxxxh"),
        ("e\u{301}bcdefg", [0, 3], "xxxxxfg"),
    ] {
        let mut editor = editor(text);
        editor.set_selection(Selection::new(cursors.into_iter().map(Range::point).collect(), 0));
        widen(&mut editor);

        editor.replace_with_char('x', 3, test_runtime());

        assert_eq!(editor.document.buffer.read().rope.to_string(), expected, "{text}");
    }
}

#[test]
fn test_replace_with_char_without_a_count_replaces_the_grapheme_under_the_cursor() {
    let mut editor = editor("hello");
    editor.set_selection(Selection::point(1));
    widen(&mut editor);

    editor.replace_with_char('x', 1, test_runtime());

    let buffer_guard = editor.document.buffer.read();
    assert_eq!(buffer_guard.rope.slice(..).to_string(), "hxllo");
}

#[test]
fn test_replace_with_char_non_empty_replaces_each_char() {
    // Each char in a non-empty selection is replaced with one copy of the
    // typed char; the selection range stays in place over the new text.
    let mut editor = editor("hello world");
    editor.set_selection(Selection::single(0, 5));
    let runtime = test_runtime();

    editor.replace_with_char('x', 1, runtime);

    let buffer_guard = editor.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "xxxxx world");
    let range = editor.document.selection().primary();
    assert_eq!(range.anchor, 0, "selection anchor stays");
    assert_eq!(range.head, 5, "selection head stays");
}

fn test_runtime() -> &'static GlobalRuntime {
    use std::sync::OnceLock;
    static RUNTIME: OnceLock<GlobalRuntime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        GlobalRuntime::new(&ThemeConfig::default(), Catalogs::new()).expect("test runtime")
    })
}

#[test]
fn test_replace_with_char_multi_range_non_empty() {
    // Two 5-char non-empty selections: each char in each selection
    // becomes `t`, the gap chars stay. Buffer length is unchanged and
    // both ranges stay where they were.
    let mut ed = editor("abcde12345fghij");
    let sel = Selection::new(smallvec![Range::new(0, 5), Range::new(10, 15)], 0);
    ed.set_selection(sel);
    ed.replace_with_char('t', 1, test_runtime());
    let buffer_guard = ed.document.buffer.read();
    let slice = buffer_guard.rope.slice(..);
    assert_eq!(slice.to_string(), "ttttt12345ttttt");
    let ranges = ed.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    assert_eq!((ranges[0].anchor, ranges[0].head), (0, 5));
    assert_eq!((ranges[1].anchor, ranges[1].head), (10, 15));
}

#[test]
fn test_change_case_toggle_on_selection() {
    let mut ed = editor("Hello, World!");
    ed.set_selection(Selection::single(0, 5));
    ed.change_case(crate::movement::case::CaseTransform::Toggle, test_runtime());
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hELLO, World!");
    // Selection stays where it was; non-selected chars untouched.
    assert_eq!(ed.document.selection().primary().from(), 0);
    assert_eq!(ed.document.selection().primary().to(), 5);
}

#[test]
fn test_change_case_to_uppercase_and_lowercase() {
    let mut ed = editor("Hello, World!");
    ed.set_selection(Selection::single(0, 5));
    ed.change_case(crate::movement::case::CaseTransform::Upper, test_runtime());
    {
        let buffer_guard = ed.document.buffer.read();
        assert_eq!(buffer_guard.rope.to_string(), "HELLO, World!");
    }
    ed.change_case(crate::movement::case::CaseTransform::Lower, test_runtime());
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hello, World!");
}

#[test]
fn test_change_case_point_range_is_noop() {
    let mut ed = editor("hello");
    ed.set_selection(Selection::point(2));
    ed.change_case(crate::movement::case::CaseTransform::Toggle, test_runtime());
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hello");
    assert_eq!(ed.document.selection().primary().cursor(buffer_guard.rope.slice(..)), 2);
}

#[test]
fn test_change_case_handles_unicode_length_change() {
    // `ß` uppercases to "SS" (1 -> 2 chars). The transaction's
    // selection-offset tracking should move the range to cover the
    // expanded text.
    let mut ed = editor("straße");
    ed.set_selection(Selection::single(0, 6));
    ed.change_case(crate::movement::case::CaseTransform::Upper, test_runtime());
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "STRASSE");
    // Selection moved from [0, 6) to [0, 7) to cover the inserted char.
    assert_eq!(ed.document.selection().primary().from(), 0);
    assert_eq!(ed.document.selection().primary().to(), 7);
}

#[test]
fn test_change_case_multi_range() {
    // Two non-empty ranges: each range is case-transformed in place;
    // the gap between them is untouched.
    let mut ed = editor("abcde12345FGHIJ");
    let sel = Selection::new(smallvec![Range::new(0, 5), Range::new(10, 15)], 0);
    ed.set_selection(sel);
    ed.change_case(crate::movement::case::CaseTransform::Upper, test_runtime());
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "ABCDE12345FGHIJ");
    let ranges = ed.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    assert_eq!((ranges[0].anchor, ranges[0].head), (0, 5));
    assert_eq!((ranges[1].anchor, ranges[1].head), (10, 15));
}

#[test]
fn test_increment_number_basic() {
    let mut ed = editor("count = 42");
    ed.set_selection(Selection::single(8, 10));
    assert!(ed.increment_number(1, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "count = 43");
    // Selection covers the rewritten text.
    assert_eq!(ed.document.selection().primary().from(), 8);
    assert_eq!(ed.document.selection().primary().to(), 10);
}

#[test]
fn test_increment_number_negative_amount_decrements() {
    let mut ed = editor("count = 42");
    ed.set_selection(Selection::single(8, 10));
    assert!(ed.increment_number(-3, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "count = 39");
}

#[test]
fn test_increment_number_zero_amount_keeps_buffer_and_selection() {
    // A zero amount still parses as the same number, so a transaction
    // is applied; the buffer and selection are unchanged.
    let mut ed = editor("n = 5");
    ed.set_selection(Selection::single(4, 5));
    assert!(ed.increment_number(0, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "n = 5");
    assert_eq!(ed.document.selection().primary().from(), 4);
    assert_eq!(ed.document.selection().primary().to(), 5);
}

#[test]
fn test_increment_number_unparseable_text_returns_false_without_changing_buffer() {
    let mut ed = editor("hello world");
    ed.set_selection(Selection::single(0, 5));
    assert!(!ed.increment_number(1, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hello world");
}

#[test]
fn test_increment_number_at_end_of_buffer_is_noop() {
    let mut ed = editor("n = 5");
    ed.set_selection(Selection::point(5));
    assert!(!ed.increment_number(1, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "n = 5");
    assert_eq!(ed.document.selection().primary().from(), 5);
    assert_eq!(ed.document.selection().primary().to(), 5);
}

#[test]
fn test_increment_number_tracks_char_positions_around_multibyte_text() {
    let mut ed = editor("é = 5");
    ed.set_selection(Selection::single(4, 5));
    assert!(ed.increment_number(1, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "é = 6");
    assert_eq!(ed.document.selection().primary().from(), 4);
    assert_eq!(ed.document.selection().primary().to(), 5);
}

#[test]
fn test_increment_number_hex_literal() {
    let mut ed = editor("mask = 0x00ff");
    ed.set_selection(Selection::single(7, 13));
    assert!(ed.increment_number(1, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "mask = 0x0100");
    assert_eq!(ed.document.selection().primary().from(), 7);
    assert_eq!(ed.document.selection().primary().to(), 13);
}

#[test]
fn test_increment_number_hex_grows_length_selection_follows() {
    // 0xff -> 0x100: width grows from 4 to 5. The selection follows
    // the rewritten text.
    let mut ed = editor("0xff");
    ed.set_selection(Selection::single(0, 4));
    assert!(ed.increment_number(1, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "0x100");
    assert_eq!(ed.document.selection().primary().from(), 0);
    assert_eq!(ed.document.selection().primary().to(), 5);
}

#[test]
fn test_increment_number_hex_clamped_at_zero() {
    let mut ed = editor("0x0001");
    ed.set_selection(Selection::single(0, 6));
    assert!(ed.increment_number(-5, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "0x0000");
}

#[test]
fn test_increment_number_multi_range_mixed_parseable() {
    // First range parses ("10"), second does not ("abc"). Only the
    // first is rewritten; the unparseable range passes through
    // unchanged and the gap between them stays intact.
    let mut ed = editor("10 -- abc");
    let sel = Selection::new(smallvec![Range::new(0, 2), Range::new(6, 9)], 0);
    ed.set_selection(sel);
    assert!(ed.increment_number(1, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "11 -- abc");
    let ranges = ed.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    // "10" -> "11" preserves length, so the second range's offset is
    // unchanged.
    assert_eq!(ranges[0].from(), 0);
    assert_eq!(ranges[0].to(), 2);
    assert_eq!(ranges[1].from(), 6);
    assert_eq!(ranges[1].to(), 9);
}

#[test]
fn test_increment_number_multi_range_all_parseable() {
    // +10 turns single-digit numbers into two-digit numbers, so the
    // first range's length growth must shift the offsets of the
    // later ranges.
    let mut ed = editor("1, 2, 3");
    let sel = Selection::new(smallvec![Range::new(0, 1), Range::new(3, 4), Range::new(6, 7)], 0);
    ed.set_selection(sel);
    assert!(ed.increment_number(10, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "11, 12, 13");
    let ranges = ed.document.selection().ranges();
    assert_eq!(ranges.len(), 3);
    assert_eq!((ranges[0].from(), ranges[0].to()), (0, 2));
    assert_eq!((ranges[1].from(), ranges[1].to()), (4, 6));
    assert_eq!((ranges[2].from(), ranges[2].to()), (8, 10));
}

#[test]
fn test_increment_number_returns_false_and_skips_history_when_no_range_parses() {
    let mut ed = editor("hello world");
    let sel = Selection::new(smallvec![Range::new(0, 5), Range::new(6, 11)], 0);
    ed.set_selection(sel);
    let base_revision = ed.document.buffer.read().history.current_revision();
    assert!(!ed.increment_number(1, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hello world");
    assert_eq!(buffer_guard.history.current_revision(), base_revision);
}

#[test]
fn test_indent_inserts_one_indent_level_at_line_start() {
    let mut ed = editor("hello");
    ed.set_selection(Selection::point(2));
    assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "    hello");
}

#[test]
fn test_indent_with_tabs_style_inserts_a_tab() {
    let tabs = Indentation::tabs(TabWidth::new(4).expect("1 to 16"));
    let config = EditorConfig { indentation: tabs, ..EditorConfig::default() };
    let mut ed = editor("hello");
    ed.set_selection(Selection::point(2));
    assert!(ed.indent(1, &config, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "\thello");
}

#[test]
fn test_indent_with_spaces_uses_indent_width() {
    let spaces = Indentation::spaces(IndentWidth::new(2).expect("1 to 16"));
    let config = EditorConfig { indentation: spaces, ..EditorConfig::default() };
    let mut ed = editor("hello");
    ed.set_selection(Selection::point(2));
    assert!(ed.indent(1, &config, test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "  hello");
}

#[test]
fn test_indent_count_multiplies_level() {
    let mut ed = editor("hello");
    ed.set_selection(Selection::point(2));
    assert!(ed.indent(3, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "            hello");
}

#[test]
fn test_indent_multi_line_selection() {
    let mut ed = editor("a\nb\nc");
    ed.set_selection(Selection::single(0, 5));
    assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "    a\n    b\n    c");
}

#[test]
fn test_indent_skips_blank_lines() {
    let mut ed = editor("a\n\nb");
    ed.set_selection(Selection::single(0, 4));
    assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "    a\n\n    b");
}

#[test]
fn test_indent_blanks_only_returns_false() {
    let mut ed = editor("\n\n\n");
    ed.set_selection(Selection::single(0, 0));
    let base_revision = ed.document.buffer.read().history.current_revision();
    assert!(!ed.indent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "\n\n\n");
    assert_eq!(buffer_guard.history.current_revision(), base_revision);
}

#[test]
fn test_indent_dedups_multi_range_same_line() {
    // Three cursors on the same line should produce ONE indent level, not three.
    let mut ed = editor("hello");
    let sel = Selection::new(smallvec![Range::point(1), Range::point(2), Range::point(3)], 0);
    ed.set_selection(sel);
    assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "    hello");
}

#[test]
fn test_unindent_removes_one_indent_level() {
    let mut ed = editor("    hello");
    ed.set_selection(Selection::point(4));
    assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hello");
}

#[test]
fn test_unindent_with_spaces_removes_indent_width() {
    let mut ed = editor("    hello");
    ed.document.buffer.write().set_indent_override(Some(IndentStyle::spaces(2)));
    ed.set_selection(Selection::point(4));
    assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "  hello");
}

#[test]
fn test_unindent_stops_at_first_non_whitespace() {
    let mut ed = editor("  hello");
    ed.set_selection(Selection::point(2));
    assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hello");
}

#[test]
fn test_unindent_no_leading_whitespace_returns_false() {
    let mut ed = editor("hello");
    ed.set_selection(Selection::point(2));
    let base_revision = ed.document.buffer.read().history.current_revision();
    assert!(!ed.unindent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hello");
    assert_eq!(buffer_guard.history.current_revision(), base_revision);
}

#[test]
fn test_unindent_skips_blank_lines() {
    let mut ed = editor("    a\n\n    b");
    ed.set_selection(Selection::single(0, 10));
    assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "a\n\nb");
}

#[test]
fn test_indent_shifts_cursor_with_inserted_indent() {
    let mut ed = editor("hello");
    ed.set_selection(Selection::point(2));
    assert!(ed.indent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "    hello");
    assert_eq!(ed.document.selection().primary().from(), 6);
    assert_eq!(ed.document.selection().primary().to(), 6);
}

#[test]
fn test_unindent_shifts_cursor_with_removed_indent() {
    let mut ed = editor("    hello");
    ed.set_selection(Selection::point(6));
    assert!(ed.unindent(1, &EditorConfig::default(), test_runtime()));
    let buffer_guard = ed.document.buffer.read();
    assert_eq!(buffer_guard.rope.to_string(), "hello");
    assert_eq!(ed.document.selection().primary().from(), 2);
    assert_eq!(ed.document.selection().primary().to(), 2);
}

#[test]
fn test_transform_selection_gives_each_range_its_buffer_and_merges_what_overlaps() {
    let mut editor = editor("one\ntwo\nsix");
    let ranges = smallvec![Range::point(1), Range::new(5, 6), Range::point(9)];
    editor.set_selection(Selection::new(ranges, 1));

    let mut given = Vec::new();
    editor.transform_selection(|buffer, range| {
        assert_eq!(buffer.rope().len_lines(), 3);
        given.push((range.anchor, range.head));
        Range::new(range.anchor + 1, range.head + 2)
    });
    assert_eq!(given, [(1, 1), (5, 6), (9, 9)]);
    let selection = editor.document.selection();
    assert_eq!(selection.ranges(), [Range::new(2, 3), Range::new(6, 8), Range::new(10, 11)]);
    assert_eq!(selection.primary_index(), 1);

    editor.transform_selection(|_, range| Range::new(0, range.head));
    assert_eq!(editor.document.selection().ranges(), [Range::new(0, 11)]);
    assert_eq!(editor.document.selection().primary_index(), 0);
}

#[test]
fn test_transform_selection_by_row_gives_how_the_text_is_drawn() {
    let mut editor = editor("one\ntwo");
    let ranges = smallvec![Range::point(1), Range::point(5)];
    editor.set_selection(Selection::new(ranges, 1));

    let mut config = test_config();
    config.soft_wrap.enable = true;
    let mut given = Vec::new();
    laid_out(&config, |area, view| {
        editor.transform_selection_by_row(area, None, view, |text, range, format, _| {
            assert!(format.soft_wrap);
            given.push((text.len_chars(), range.head));
            Range::point(range.head + 1)
        });
    });
    assert_eq!(given, [(7, 1), (7, 5)]);
    let selection = editor.document.selection();
    assert_eq!(selection.ranges(), [Range::point(2), Range::point(6)]);
    assert_eq!(selection.primary_index(), 1);
}
