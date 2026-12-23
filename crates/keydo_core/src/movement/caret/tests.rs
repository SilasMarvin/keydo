use ropey::Rope;

use super::*;

/// Moves from the selection `text` marks, `[` at the anchor and `|` at the caret, and marks where
/// it ends up. A bare caret is a `|` alone.
fn moved(text: &str, motion: CaretMotion, behaviour: Movement) -> String {
    let (rope, range) = parse(text);
    mark(&rope, move_caret(rope.slice(..), range, motion, behaviour))
}

fn parse(marked: &str) -> (Rope, Range) {
    let (mut text, mut anchor, mut head) = (String::new(), None, None);
    for ch in marked.chars() {
        let at = text.chars().count();
        match ch {
            '[' => anchor = Some(at),
            '|' => head = Some(at),
            ch => text.push(ch),
        }
    }
    let head = head.expect("a caret");
    (Rope::from(text), Range::new(anchor.unwrap_or(head), head))
}

fn mark(rope: &Rope, range: Range) -> String {
    let mut text: Vec<char> = rope.chars().collect();
    let mut marks = vec![(range.head, '|')];
    if !range.is_empty() {
        marks.push((range.anchor, '['));
    }
    marks.sort_by_key(|mark| std::cmp::Reverse(mark.0));
    for (at, mark) in marks {
        text.insert(at, mark);
    }
    text.into_iter().collect()
}

#[track_caller]
fn moves(motion: CaretMotion, cases: &[(&str, &str)]) {
    for (from, to) in cases {
        assert_eq!(moved(from, motion, Movement::Move), *to, "{motion:?} from {from:?}");
    }
}

#[track_caller]
fn extends(motion: CaretMotion, cases: &[(&str, &str)]) {
    for (from, to) in cases {
        assert_eq!(moved(from, motion, Movement::Extend), *to, "{motion:?} from {from:?}");
    }
}

#[test]
fn left_and_right_step_over_one_character() {
    moves(
        CaretMotion::Right,
        &[("|ab", "a|b"), ("a|b", "ab|"), ("ab|", "ab|"), ("a|\nb", "a\n|b")],
    );
    moves(CaretMotion::Left, &[("ab|", "a|b"), ("|ab", "|ab"), ("a\n|b", "a|\nb")]);
}

#[test]
fn a_character_of_several_chars_is_one_step() {
    for whole in ["e\u{301}", "\r\n", "👩‍👩‍👧", "🇫🇷"] {
        moves(CaretMotion::Right, &[(&format!("|{whole}x"), &format!("{whole}|x"))]);
        moves(CaretMotion::Left, &[(&format!("{whole}|x"), &format!("|{whole}x"))]);
    }
}

#[test]
fn extending_selects_exactly_what_the_caret_crosses() {
    extends(CaretMotion::Right, &[("|hello", "[h|ello"), ("[h|ello", "[he|llo")]);
    extends(CaretMotion::Left, &[("hell|o", "hel|l[o"), ("hel|l[o", "he|ll[o")]);
}

#[test]
fn extending_back_over_the_anchor_turns_the_selection_round() {
    extends(CaretMotion::Left, &[("a[b|c", "a|bc"), ("a|bc", "|a[bc")]);
    extends(CaretMotion::Right, &[("|a[bc", "a|bc")]);
}

#[test]
fn moving_off_a_selection_lands_on_its_edge() {
    for selected in ["a[bcd|e", "a|bcd[e"] {
        moves(CaretMotion::Left, &[(selected, "a|bcde")]);
        moves(CaretMotion::Right, &[(selected, "abcd|e")]);
    }
}

#[test]
fn word_right_stops_after_each_word_and_operator() {
    moves(
        CaretMotion::WordRight,
        &[
            ("|foo bar", "foo| bar"),
            ("foo| bar", "foo bar|"),
            ("f|oo.bar()", "foo|.bar()"),
            ("foo|.bar()", "foo.|bar()"),
            ("foo.bar|()", "foo.bar()|"),
            ("|snake_case x", "snake_case| x"),
            ("a |  ", "a   |"),
        ],
    );
}

#[test]
fn word_left_stops_before_each_word_and_operator() {
    moves(
        CaretMotion::WordLeft,
        &[
            ("foo bar|", "foo |bar"),
            ("foo |bar", "|foo bar"),
            ("foo.bar()|", "foo.bar|()"),
            ("foo.|bar", "foo|.bar"),
            ("x snake_ca|se", "x |snake_case"),
            ("  | a", "|   a"),
        ],
    );
}

#[test]
fn words_cross_one_line_break_at_a_time() {
    moves(
        CaretMotion::WordRight,
        &[
            ("foo|\n  bar x", "foo\n  bar| x"),
            ("foo|\r\nbar", "foo\r\nbar|"),
            ("foo |  \nbar", "foo   |\nbar"),
            ("a|\n\nb", "a\n|\nb"),
            ("a|\n", "a\n|"),
        ],
    );
    moves(
        CaretMotion::WordLeft,
        &[
            ("foo bar\n|x", "foo |bar\nx"),
            ("foo\r\n|x", "|foo\r\nx"),
            ("foo\n  |x", "foo\n|  x"),
            ("a\n\n|b", "a\n|\nb"),
        ],
    );
}

#[test]
fn words_in_other_scripts_and_emoji_stay_whole() {
    moves(
        CaretMotion::WordRight,
        &[("|привет мир", "привет| мир"), ("|👩‍👩‍👧 x", "👩‍👩‍👧| x"), ("|ok👍👍", "ok|👍👍")],
    );
    moves(CaretMotion::WordLeft, &[("cafe\u{301}|", "|cafe\u{301}")]);
}

#[test]
fn extending_by_word_keeps_the_anchor() {
    extends(CaretMotion::WordRight, &[("f|oo bar", "f[oo| bar"), ("f[oo| bar", "f[oo bar|")]);
    extends(CaretMotion::WordLeft, &[("foo ba|r", "foo |ba[r"), ("foo |ba[r", "|foo ba[r")]);
}

#[test]
fn line_start_goes_to_the_text_then_to_the_first_column() {
    moves(
        CaretMotion::LineStart,
        &[
            ("  foo|", "  |foo"),
            ("  |foo", "|  foo"),
            ("|  foo", "  |foo"),
            (" | foo", "  |foo"),
            ("foo|", "|foo"),
            ("   |", "|   "),
            ("a\n|", "a\n|"),
        ],
    );
}

#[test]
fn line_end_goes_past_the_last_character() {
    moves(
        CaretMotion::LineEnd,
        &[
            ("|foo\nbar", "foo|\nbar"),
            ("|foo\r\nbar", "foo|\r\nbar"),
            ("foo\n|bar", "foo\nbar|"),
            ("a\n|", "a\n|"),
            ("|", "|"),
        ],
    );
    extends(CaretMotion::LineEnd, &[("f|oo\n", "f[oo|\n")]);
}

#[test]
fn buffer_ends_are_the_very_first_and_last_positions() {
    moves(CaretMotion::BufferStart, &[("a\nb|", "|a\nb")]);
    moves(CaretMotion::BufferEnd, &[("|a\nb\n", "a\nb\n|")]);
    extends(CaretMotion::BufferEnd, &[("a|b\nc", "a[b\nc|")]);
    extends(CaretMotion::BufferStart, &[("ab|\nc", "|ab[\nc")]);
}

fn rows(text: &str, dir: Direction, count: usize, behaviour: Movement) -> String {
    let (rope, range) = parse(text);
    mark(&rope, by_rows(&rope, range, dir, count, behaviour))
}

fn by_rows(rope: &Rope, range: Range, dir: Direction, count: usize, behaviour: Movement) -> Range {
    let (format, mut annotations) = (TextFormat::default(), TextAnnotations::default());
    move_caret_vertically(rope.slice(..), range, dir, count, behaviour, &format, &mut annotations)
}

#[test]
fn up_and_down_keep_the_column_across_a_shorter_line() {
    let (rope, start) = parse("hello|\nhi\nworld\n");
    let down = |range| by_rows(&rope, range, Direction::Forward, 1, Movement::Move);
    let up = |range| by_rows(&rope, range, Direction::Backward, 1, Movement::Move);

    let short = down(start);
    assert_eq!(mark(&rope, short), "hello\nhi|\nworld\n");
    assert_eq!(mark(&rope, down(short)), "hello\nhi\nworld|\n");
    assert_eq!(mark(&rope, up(down(short))), "hello\nhi|\nworld\n");
}

#[test]
fn past_the_first_and_last_rows_is_the_end_of_the_text() {
    assert_eq!(rows("ab|c\nd", Direction::Backward, 1, Movement::Move), "|abc\nd");
    assert_eq!(rows("a\nb|cd", Direction::Forward, 1, Movement::Move), "a\nbcd|");
    assert_eq!(rows("a\n|", Direction::Forward, 1, Movement::Move), "a\n|");
    assert_eq!(rows("ab|c", Direction::Backward, 1, Movement::Extend), "|ab[c");
}

#[test]
fn a_page_past_the_end_stops_on_the_last_row() {
    assert_eq!(rows("ab|c\nabc\nabc", Direction::Forward, 50, Movement::Move), "abc\nabc\nab|c");
    assert_eq!(rows("abc\nabc\nab|c", Direction::Backward, 50, Movement::Move), "ab|c\nabc\nabc");
}

#[test]
fn extending_down_and_up_selects_from_the_anchor() {
    assert_eq!(rows("a|b\ncd\n", Direction::Forward, 1, Movement::Extend), "a[b\nc|d\n");
    assert_eq!(rows("a[b\nc|d\n", Direction::Backward, 1, Movement::Extend), "a|b\ncd\n");
    assert_eq!(rows("ab|\n", Direction::Forward, 1, Movement::Extend), "ab[\n|");
}

#[test]
fn moving_vertically_off_a_selection_starts_from_its_near_edge() {
    assert_eq!(
        rows("abc\na[b\nc|c\nabc", Direction::Backward, 1, Movement::Move),
        "a|bc\nab\ncc\nabc"
    );
    assert_eq!(rows("a|b\nc[c\nabc", Direction::Forward, 1, Movement::Move), "ab\ncc\na|bc");
}

/// What is left after deleting between the caret and `target`.
fn deleted(text: &str, target: fn(RopeSlice<'_>, usize) -> usize) -> String {
    let (mut rope, range) = parse(text);
    let to = target(rope.slice(..), range.head);
    let (from, to) = (range.head.min(to), range.head.max(to));
    rope.remove(from..to);
    mark(&rope, Range::point(from))
}

#[test]
fn deleting_a_word_left() {
    for (from, to) in [
        ("foo bar|", "foo |"),
        ("foo |", "|"),
        ("foo   |", "foo|"),
        ("    |x", "|x"),
        ("foo\n|bar", "foo|bar"),
        ("foo\r\n|bar", "foo|bar"),
        ("a\n  b|", "a\n  |"),
        ("|a", "|a"),
    ] {
        assert_eq!(deleted(from, delete_word_left), to, "from {from:?}");
    }
}

#[test]
fn deleting_a_word_right() {
    for (from, to) in [
        ("|foo bar", "| bar"),
        ("| bar", "|"),
        ("|   bar", "|bar"),
        ("foo|\n    bar", "foo|bar"),
        ("foo|\r\nbar", "foo|bar"),
        ("a|", "a|"),
        ("|", "|"),
    ] {
        assert_eq!(deleted(from, delete_word_right), to, "from {from:?}");
    }
}

/// Every motion from every selection of awkward texts keeps to character boundaries in the text,
/// moves the way it says and leaves the anchor alone when extending.
#[test]
fn every_motion_stays_on_character_boundaries() {
    let texts = [
        "",
        "\n",
        "\r\n\r\n",
        "a\r\n",
        " \t\n x",
        "e\u{301}.\u{301} 👩‍👩‍👧\n🇫🇷_a",
        "foo.bar()\n\n  baz\t",
    ];
    for text in texts {
        let rope = Rope::from(text);
        let slice = rope.slice(..);
        let mut stops = vec![0];
        while *stops.last().unwrap() < slice.len_chars() {
            stops.push(next_grapheme_boundary(slice, *stops.last().unwrap()));
        }
        let ranges = stops.iter().flat_map(|a| stops.iter().map(|b| Range::new(*a, *b)));
        for range in ranges {
            let check = |moved: Range, forward: Option<bool>, what: &str| {
                assert!(stops.contains(&moved.head), "{what} from {range:?} in {text:?}");
                match forward {
                    Some(true) => assert!(moved.head >= range.head, "{what} {range:?} {text:?}"),
                    Some(false) => assert!(moved.head <= range.head, "{what} {range:?} {text:?}"),
                    None => {}
                }
            };
            for (motion, forward) in [
                (CaretMotion::Left, Some(false)),
                (CaretMotion::Right, Some(true)),
                (CaretMotion::WordLeft, Some(false)),
                (CaretMotion::WordRight, Some(true)),
                (CaretMotion::LineStart, None),
                (CaretMotion::LineEnd, Some(true)),
                (CaretMotion::BufferStart, Some(false)),
                (CaretMotion::BufferEnd, Some(true)),
            ] {
                let moved = move_caret(slice, range, motion, Movement::Extend);
                assert_eq!(moved.anchor, range.anchor, "{motion:?} moved the anchor");
                check(moved, forward, &format!("{motion:?}"));
                let moved = move_caret(slice, range, motion, Movement::Move);
                assert!(moved.is_empty(), "{motion:?} left a selection");
                check(moved, None, &format!("{motion:?}"));
            }
            for (dir, forward) in [(Direction::Backward, false), (Direction::Forward, true)] {
                for count in [1, 3] {
                    let moved = by_rows(&rope, range, dir, count, Movement::Extend);
                    check(moved, Some(forward), "rows");
                }
            }
            check(Range::point(delete_word_left(slice, range.head)), Some(false), "delete left");
            check(Range::point(delete_word_right(slice, range.head)), Some(true), "delete right");
        }
    }
}
