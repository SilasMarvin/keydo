use ropey::Rope;

use super::*;
use crate::selection::Range;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::text_annotation::TextAnnotations;

fn textual(
    slice: RopeSlice<'_>,
    range: Range,
    dir: Direction,
    count: usize,
    behaviour: Movement,
) -> Range {
    let text_fmt = TextFormat::default();
    let annotations = TextAnnotations::default();
    move_vertically(slice, range, dir, count, behaviour, &text_fmt, &annotations)
}

#[test]
fn textual_clamps_cursor_to_shorter_line_but_remembers_column() {
    let rope = Rope::from("hello\nhi\nworld\n");
    let slice = rope.slice(..);

    let range = textual(slice, Range::point(3), Direction::Forward, 1, Movement::Move);
    assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
    assert_eq!(range.old_visual_position, Some(Position::new(0, 3)));

    let range = textual(slice, range, Direction::Forward, 1, Movement::Move);
    assert_eq!(range.cursor(slice), slice.line_to_char(2) + 3);
}

#[test]
fn a_count_of_zero_stays_whatever_column_is_kept() {
    let rope = Rope::from("one two three four");
    let annotations = TextAnnotations::default();
    for format in [soft_wrap_fmt(12), TextFormat::default()] {
        let kept = Some(Position::new(0, 5));
        let dir = Direction::Forward;
        let to = visual_target(rope.slice(..), 2, kept, dir, 0, &format, &annotations);
        assert_eq!((to.char_idx, to.kept.col), (2, 5));
    }
}

#[test]
fn the_largest_counts_go_as_far_as_the_text_does() {
    let rope = Rope::from("one two three four\nfive six seven eight");
    let slice = rope.slice(..);
    for format in [soft_wrap_fmt(12), TextFormat::default()] {
        let to = |pos, dir, count| {
            let annotations = TextAnnotations::default();
            visual_target(slice, pos, None, dir, count, &format, &annotations)
        };
        for pos in [9, 16, 30] {
            for dir in [Direction::Forward, Direction::Backward] {
                let end = to(pos, dir, 99);
                assert_eq!(to(pos, dir, usize::MAX), end, "{dir:?} from {pos}");
                assert_eq!(to(pos, dir, isize::MAX as usize), end, "{dir:?} from {pos}");
            }
        }
    }
}

#[test]
fn textual_clamps_at_last_line() {
    let rope = Rope::from("one\ntwo");
    let slice = rope.slice(..);

    let range = textual(slice, Range::point(0), Direction::Forward, 10, Movement::Move);
    assert_eq!(slice.char_to_line(range.cursor(slice)), 1);
}

#[test]
fn textual_preserves_sticky_column_across_lines() {
    let rope = Rope::from("Multiline\ntext sample\nwhich\nis merely alphabetic\nand whitespaced\n");
    let slice = rope.slice(..);

    let mut range = Range::point(slice.line_to_char(0) + 8);

    range = textual(slice, range, Direction::Forward, 1, Movement::Move);
    assert_eq!(range.cursor(slice), slice.line_to_char(1) + 8);

    range = textual(slice, range, Direction::Forward, 1, Movement::Move);
    assert_eq!(range.cursor(slice), slice.line_to_char(2) + 5);
    assert_eq!(range.old_visual_position, Some(Position::new(0, 8)));

    range = textual(slice, range, Direction::Forward, 1, Movement::Move);
    assert_eq!(range.cursor(slice), slice.line_to_char(3) + 8);

    range = textual(slice, range, Direction::Backward, 999, Movement::Move);
    assert_eq!(range.cursor(slice), slice.line_to_char(0) + 8);
}

#[test]
fn textual_uses_current_column_after_horizontal_jump() {
    let rope = Rope::from("hello\nhi\nworld\n");
    let slice = rope.slice(..);

    let mut range = textual(slice, Range::point(4), Direction::Forward, 1, Movement::Move);
    range = textual(slice, range, Direction::Forward, 1, Movement::Move);
    assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));

    range = range.put_cursor(slice, range.cursor(slice) - 1, false);
    assert_eq!(range.old_visual_position, None);

    range = textual(slice, range, Direction::Forward, 1, Movement::Move);
    assert_eq!(range.cursor(slice), slice.line_to_char(3));
    assert_eq!(range.old_visual_position, Some(Position::new(0, 3)));
}

#[test]
fn textual_extend_records_sticky_column() {
    let rope = Rope::from("hello\nhi\nworld\n");
    let slice = rope.slice(..);

    let range = textual(
        slice,
        Range::new(slice.line_to_char(0) + 4, slice.line_to_char(0) + 4),
        Direction::Forward,
        1,
        Movement::Extend,
    );
    assert_eq!(range.anchor, slice.line_to_char(0) + 4);
    assert_eq!(range.cursor(slice), slice.line_to_char(1) + 2);
    assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));
}

#[test]
fn visual_collapses_to_textual_when_soft_wrap_disabled() {
    let rope = Rope::from("hello\nhi\nworld\n");
    let slice = rope.slice(..);
    let text_fmt = TextFormat::default();
    assert!(!text_fmt.soft_wrap);

    let a_annot = TextAnnotations::default();
    let b_annot = TextAnnotations::default();
    let range = Range::point(4);
    let lhs =
        move_vertically(slice, range, Direction::Forward, 1, Movement::Move, &text_fmt, &a_annot);
    let rhs = move_vertically_visual(
        slice,
        range,
        Direction::Forward,
        1,
        Movement::Move,
        &text_fmt,
        &b_annot,
    );
    assert_eq!(lhs, rhs);
}

fn soft_wrap_fmt(width: u16) -> TextFormat {
    TextFormat {
        soft_wrap: true,
        viewport_width: width,
        wrap_indicator: Box::from("-> "),
        ..TextFormat::default()
    }
}

#[test]
fn visual_within_wrapped_line() {
    let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
    let slice = rope.slice(..);
    let text_fmt = soft_wrap_fmt(12);
    assert!(text_fmt.soft_wrap);

    let mut range = Range::point(13);
    let annot = TextAnnotations::default();
    range = move_vertically_visual(
        slice,
        range,
        Direction::Forward,
        1,
        Movement::Move,
        &text_fmt,
        &annot,
    );
    assert_eq!(range.cursor(slice), 22);
    assert_eq!(range.old_visual_position, Some(Position::new(0, 4)));
}

#[test]
fn visual_crosses_line_boundary() {
    let rope = Rope::from("abcdefghijklmnopqrstuvwxyz\nbcde\n");
    let slice = rope.slice(..);
    let text_fmt = soft_wrap_fmt(12);

    let mut range = Range::point(25);
    let annot = TextAnnotations::default();
    range = move_vertically_visual(
        slice,
        range,
        Direction::Forward,
        1,
        Movement::Move,
        &text_fmt,
        &annot,
    );
    assert_eq!(range.cursor(slice), 31);
}

#[test]
fn visual_backward_within_wrapped_line() {
    let rope = Rope::from("abcdefghijklmnopqrstuvwxyz");
    let slice = rope.slice(..);
    let text_fmt = soft_wrap_fmt(12);

    let mut range = Range::point(25);
    let annot = TextAnnotations::default();
    range = move_vertically_visual(
        slice,
        range,
        Direction::Backward,
        1,
        Movement::Move,
        &text_fmt,
        &annot,
    );
    assert_eq!(range.cursor(slice), 16);
}

#[test]
fn a_target_carries_on_at_the_place_kept() {
    let rope = Rope::from("abcdefghijklmnopqrstuvwxyz\nbc\nabcdef\n");
    let slice = rope.slice(..);
    let target = |text_fmt: &TextFormat, pos, kept, dir, count| {
        let annotations = TextAnnotations::default();
        visual_target(slice, pos, kept, dir, count, text_fmt, &annotations)
    };

    let plain = TextFormat::default();
    let first = target(&plain, 4, None, Direction::Forward, 1);
    assert_eq!((first.char_idx, first.kept), (29, Position::new(0, 4)));
    let second = target(&plain, first.char_idx, Some(first.kept), Direction::Forward, 1);
    assert_eq!((second.char_idx, second.kept), (34, Position::new(0, 4)));
    let anew = target(&plain, first.char_idx, None, Direction::Forward, 1);
    assert_eq!((anew.char_idx, anew.kept), (32, Position::new(0, 2)));

    let annotations = TextAnnotations::default();
    let (format, down) = (soft_wrap_fmt(12), Direction::Forward);
    let line = textual_target(slice, 4, None, down, 1, &format, &annotations);
    assert_eq!((line.char_idx, line.kept), (29, Position::new(0, 4)), "over every row of it");

    // The first row holds twelve characters, and the indicator opens the next.
    let wrapped = target(&soft_wrap_fmt(12), 4, None, Direction::Forward, 1);
    assert_eq!((wrapped.char_idx, wrapped.kept), (13, Position::new(0, 4)));
}
