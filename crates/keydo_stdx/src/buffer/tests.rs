use ratatui::layout::Rect;

use super::*;

#[test]
fn truncation_stays_within_the_last_row_and_only_marks_clipped_text() {
    for (text, width, from_start, expected) in [
        ("abcd", 4, false, "abcd"),
        ("abcd", 4, true, "abcd"),
        ("abcde", 10, false, "abc…"),
        ("abcde", 10, true, "…cde"),
        ("界", 1, true, "…"),
        ("界", 1, false, "…"),
    ] {
        let mut buffer = Buffer::empty(Rect::new(5, 6, 4, 1));
        let end =
            buffer.set_string_truncated(5, 6, text, width, |_| Style::default(), true, from_start);
        assert_eq!(end, (5 + expected.width() as u16, 6));
        let drawn: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert_eq!(drawn.trim_end(), expected);
    }
}

#[test]
fn a_wide_suffix_clears_its_hidden_cell_and_keeps_original_style_offsets() {
    let mut buffer = Buffer::empty(Rect::new(0, 0, 3, 1));
    buffer.set_string(0, 0, "old", Style::default());
    let end = buffer.set_string_truncated(
        0,
        0,
        "ab界",
        3,
        |offset| {
            assert_eq!(offset, 2);
            Style::default()
        },
        true,
        true,
    );
    assert_eq!(end, (3, 0));
    assert_eq!(buffer[(0, 0)].symbol(), "…");
    assert_eq!(buffer[(1, 0)].symbol(), "界");
    assert_eq!(buffer[(2, 0)].symbol(), " ");
}
