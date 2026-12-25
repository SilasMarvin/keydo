use super::*;

#[test]
fn line_ending_autodetect() {
    assert_eq!(auto_detect_line_ending(&Rope::from_str("\n")), Some(LineEnding::LF));
    assert_eq!(auto_detect_line_ending(&Rope::from_str("\r\n")), Some(LineEnding::Crlf));
    assert_eq!(auto_detect_line_ending(&Rope::from_str("hello")), None);
    assert_eq!(auto_detect_line_ending(&Rope::from_str("")), None);
    assert_eq!(auto_detect_line_ending(&Rope::from_str("hello\nkeydo\r\n")), Some(LineEnding::LF));
    assert_eq!(auto_detect_line_ending(&Rope::from_str("a formfeed\u{000C}")), None);
    assert_eq!(
        auto_detect_line_ending(&Rope::from_str("\n\u{000A}\n \u{000A}")),
        Some(LineEnding::LF)
    );
    assert_eq!(
        auto_detect_line_ending(&Rope::from_str(
            "a formfeed\u{000C} with a\u{000C} linefeed\u{000A}"
        )),
        Some(LineEnding::LF)
    );
    assert_eq!(
        auto_detect_line_ending(&Rope::from_str(
            "a formfeed\u{000C} with a\u{000C} carriage return linefeed\u{000D}\u{000A} and a linefeed\u{000A}"
        )),
        Some(LineEnding::Crlf)
    );
}

#[test]
fn str_to_line_ending() {
    assert_eq!(LineEnding::from_str("\r"), Some(LineEnding::CR));
    assert_eq!(LineEnding::from_str("\n"), Some(LineEnding::LF));
    assert_eq!(LineEnding::from_str("\r\n"), Some(LineEnding::Crlf));
    assert_eq!(LineEnding::from_str("hello\n"), None);
}

#[test]
fn rope_slice_to_line_ending() {
    let r = Rope::from_str("hello\r\n");
    assert_eq!(LineEnding::from_rope_slice(&r.slice(5..6)), Some(LineEnding::CR));
    assert_eq!(LineEnding::from_rope_slice(&r.slice(6..7)), Some(LineEnding::LF));
    assert_eq!(LineEnding::from_rope_slice(&r.slice(5..7)), Some(LineEnding::Crlf));
    assert_eq!(LineEnding::from_rope_slice(&r.slice(..)), None);
}

#[test]
fn get_line_ending_rope_slice() {
    let r = Rope::from_str("Hello\rworld\nhow\r\nare you?");
    assert_eq!(get_line_ending(&r.slice(..6)), Some(LineEnding::CR));
    assert_eq!(get_line_ending(&r.slice(..12)), Some(LineEnding::LF));
    assert_eq!(get_line_ending(&r.slice(..17)), Some(LineEnding::Crlf));
    assert_eq!(get_line_ending(&r.slice(..)), None);
}

#[test]
fn get_line_ending_str() {
    let text = "Hello\rworld\nhow\r\nare you?";
    assert_eq!(get_line_ending_of_str(&text[..6]), Some(LineEnding::CR));
    assert_eq!(get_line_ending_of_str(&text[..12]), Some(LineEnding::LF));
    assert_eq!(get_line_ending_of_str(&text[..17]), Some(LineEnding::Crlf));
    assert_eq!(get_line_ending_of_str(text), None);
}

#[test]
fn normalize_borrows_when_nothing_changes() {
    assert!(matches!(
        normalize_line_endings("already\nnormal\n", LineEnding::LF),
        Cow::Borrowed(_)
    ));
    assert!(matches!(normalize_line_endings("no breaks", LineEnding::LF), Cow::Borrowed(_)));
}

#[test]
fn normalize_collapses_crlf_to_one_line_ending() {
    // The pair has to match as a unit; matching CR then LF would double every line break.
    assert_eq!(normalize_line_endings("a\r\nb\r\nc", LineEnding::LF), "a\nb\nc");
    assert!(matches!(normalize_line_endings("a\r\nb", LineEnding::Crlf), Cow::Borrowed("a\r\nb")));
}

#[test]
fn normalize_targets_crlf_buffers() {
    assert_eq!(normalize_line_endings("a\nb\nc", LineEnding::Crlf), "a\r\nb\r\nc");
}

#[test]
fn normalize_rewrites_a_lone_cr() {
    assert_eq!(normalize_line_endings("a\rb\rc", LineEnding::LF), "a\nb\nc");
    assert_eq!(normalize_line_endings("a\r\nb\rc\nd", LineEnding::LF), "a\nb\nc\nd");
    assert_eq!(normalize_line_endings("a\rb", LineEnding::Crlf), "a\r\nb");
    assert_eq!(normalize_line_endings("a\r", LineEnding::LF), "a\n");
}

#[test]
fn normalize_preserves_multibyte_text_around_line_endings() {
    // The scan walks bytes, so a two-char window must never split a multibyte char.
    assert_eq!(normalize_line_endings("héllo\r\n🎉\r\nwörld", LineEnding::LF), "héllo\n🎉\nwörld");
}

/// The characters that have ever been considered a line break by anyone, so that adding
/// one to `LineEnding` without telling ropey, or the reverse, is caught here.
const EVERY_CANDIDATE: [char; 7] =
    ['\u{000A}', '\u{000B}', '\u{000C}', '\u{000D}', '\u{0085}', '\u{2028}', '\u{2029}'];

#[test]
fn a_line_of_nothing_but_line_endings_is_blank() {
    // Walking chunks instead of chars got this wrong: ropey hands "\n\n" over as one
    // chunk, which is not itself a single line ending.
    let blank = Rope::from_str("\n\n");
    assert!(rope_is_line_ending(blank.slice(..)), "two newlines and nothing else");

    let crlf = Rope::from_str("\r\n");
    assert!(rope_is_line_ending(crlf.slice(..)), "one break spelled with two characters");

    let text = Rope::from_str("a\n");
    assert!(!rope_is_line_ending(text.slice(..)), "a line with a character on it is not");
}

#[test]
fn the_rope_breaks_lines_exactly_where_line_ending_says_it_should() {
    for candidate in EVERY_CANDIDATE {
        let ours = LineEnding::from_char(candidate).is_some();
        // Two lines back from the rope means it treated the character as a break.
        let ropes = Rope::from_str(&format!("a{candidate}b")).len_lines() == 2;
        assert_eq!(
            ours, ropes,
            "U+{:04X}: LineEnding says break={ours}, the rope says break={ropes}. \
                 These must agree or every line number keydo computes is its own opinion.",
            candidate as u32
        );
    }
}

#[test]
fn line_end_char_index_rope_slice() {
    let r = Rope::from_str("Hello\rworld\nhow\r\nare you?");
    let s = &r.slice(..);
    assert_eq!(line_end_char_index(s, 0), 5);
    assert_eq!(line_end_char_index(s, 1), 11);
    assert_eq!(line_end_char_index(s, 2), 15);
}
