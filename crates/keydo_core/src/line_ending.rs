use std::borrow::Cow;

use ropey::Rope;
use ropey::RopeSlice;

use crate::diff;
use crate::transaction::ChangeSet;
use crate::transaction::Operation;

#[cfg(target_os = "windows")]
pub const NATIVE_LINE_ENDING: LineEnding = LineEnding::Crlf;
#[cfg(not(target_os = "windows"))]
pub const NATIVE_LINE_ENDING: LineEnding = LineEnding::LF;

/// Represents one of the valid Unicode line endings.
#[derive(PartialEq, Eq, Copy, Clone, Debug)]
pub enum LineEnding {
    Crlf, // CarriageReturn followed by LineFeed
    LF,   // U+000A -- LineFeed
    CR,   // U+000D -- CarriageReturn
}

impl LineEnding {
    #[inline]
    pub const fn len_chars(&self) -> usize {
        match self {
            Self::Crlf => 2,
            _ => 1,
        }
    }

    #[inline]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Crlf => "\u{000D}\u{000A}",
            Self::LF => "\u{000A}",
            Self::CR => "\u{000D}",
        }
    }

    #[inline]
    pub const fn from_char(ch: char) -> Option<LineEnding> {
        match ch {
            '\u{000A}' => Some(LineEnding::LF),
            '\u{000D}' => Some(LineEnding::CR),
            // Not a line ending
            _ => None,
        }
    }

    // Normally we'd want to implement the FromStr trait, but in this case
    // that would force us into a different return type than from_char or
    // or from_rope_slice, which would be weird.
    #[allow(clippy::should_implement_trait)]
    #[inline]
    pub fn from_str(g: &str) -> Option<LineEnding> {
        match g {
            "\u{000D}\u{000A}" => Some(LineEnding::Crlf),
            "\u{000A}" => Some(LineEnding::LF),
            "\u{000D}" => Some(LineEnding::CR),
            // Not a line ending
            _ => None,
        }
    }

    #[inline]
    pub fn from_rope_slice(g: &RopeSlice) -> Option<LineEnding> {
        if let Some(text) = g.as_str() {
            LineEnding::from_str(text)
        } else {
            // Non-contiguous, so it can't be a line ending.
            // Specifically, Ropey guarantees that CRLF is always
            // contiguous.  And the remaining line endings are all
            // single `char`s, and therefore trivially contiguous.
            None
        }
    }
}

#[inline]
pub fn str_is_line_ending(s: &str) -> bool {
    LineEnding::from_str(s).is_some()
}

/// Whether `r` holds nothing but line endings, which is what makes a line blank.
///
/// Walks characters rather than chunks: a chunk is however ropey happened to split its
/// storage, so `"\n\n"` arrives as one chunk that is not itself a single line ending.
#[inline]
pub fn rope_is_line_ending(r: RopeSlice) -> bool {
    r.chars().all(|ch| LineEnding::from_char(ch).is_some())
}

/// Rewrites every line ending in `text` to `target`, borrowing when there is nothing to change.
///
/// Intended for text arriving from outside the editor -- a bracketed paste or the system clipboard
/// -- whose line endings are whatever its origin used rather than what this buffer wants.
pub fn normalize_line_endings(text: &str, target: LineEnding) -> Cow<'_, str> {
    // Built lazily so text that already agrees with `target` is returned borrowed.
    let mut normalized: Option<String> = None;
    let mut byte = 0;

    while byte < text.len() {
        let rest = &text[byte..];
        let mut chars = rest.chars();
        let first = chars.next().expect("byte < text.len() leaves at least one char");
        let one = first.len_utf8();
        let two = one + chars.next().map_or(0, char::len_utf8);

        // Two-character window first so CRLF matches as a unit instead of as a lone CR, the same
        // order `get_line_ending` uses. Both windows sit on char boundaries by construction.
        let found = LineEnding::from_str(&rest[..two])
            .map(|ending| (ending, two))
            .or_else(|| LineEnding::from_char(first).map(|ending| (ending, one)));

        match found {
            Some((ending, len)) if ending != target => {
                normalized
                    .get_or_insert_with(|| {
                        let mut owned = String::with_capacity(text.len());
                        owned.push_str(&text[..byte]);
                        owned
                    })
                    .push_str(target.as_str());
                byte += len;
            }
            Some((_, len)) => {
                if let Some(owned) = normalized.as_mut() {
                    owned.push_str(&rest[..len]);
                }
                byte += len;
            }
            None => {
                if let Some(owned) = normalized.as_mut() {
                    owned.push(first);
                }
                byte += one;
            }
        }
    }

    normalized.map_or(Cow::Borrowed(text), Cow::Owned)
}

/// The changes that turn `before` into `after`, as [`diff::changes`] finds them, but blind to the
/// kind of each line break: a break `after` has where `before` has one of another kind is left as
/// it is, and each break the changes insert is written as `line_ending`. Two breaks never become
/// one: a lone CR left before an LF it was not paired with is written as `line_ending`.
pub(crate) fn changes_keeping_line_endings(
    before: &Rope,
    after: &Rope,
    line_ending: LineEnding,
) -> ChangeSet {
    let as_lf = |text: &Rope| Rope::from(normalize_line_endings(&text.to_string(), LineEnding::LF));
    let changes = diff::changes(&as_lf(before), &as_lf(after));
    // Each char of `before` as LF has one in `before`, but a CRLF, which has two.
    let mut chars = before.chars().peekable();
    let mut width = |count: usize| {
        let mut width = 0;
        for _ in 0..count {
            let ch = chars.next().expect("the changes span `before`");
            width += 1;
            if ch == '\r' && chars.next_if_eq(&'\n').is_some() {
                width += 1;
            }
        }
        width
    };
    let mut kept = String::with_capacity(after.len_bytes());
    let mut at = 0;
    for operation in changes.changes() {
        match operation {
            Operation::Retain(count) => {
                let width = width(*count);
                push_apart(&mut kept, &before.slice(at..at + width).to_string(), line_ending);
                at += width;
            }
            Operation::Delete(count) => at += width(*count),
            Operation::Insert(text) => {
                push_apart(&mut kept, &normalize_line_endings(text, line_ending), line_ending);
            }
        }
    }
    diff::changes(before, &Rope::from(kept))
}

/// Appends `piece` to `text`, keeping a CR that ends `text` and an LF that starts `piece` two line
/// breaks: the CRs ending `text` are written as `line_ending`, or, in a file of CR breaks, the
/// LFs that start `piece` as CRs.
fn push_apart(text: &mut String, piece: &str, line_ending: LineEnding) {
    if !(text.ends_with('\r') && piece.starts_with('\n')) {
        text.push_str(piece);
        return;
    }
    if line_ending == LineEnding::CR {
        let rest = piece.trim_start_matches('\n');
        text.extend(std::iter::repeat_n('\r', piece.len() - rest.len()));
        text.push_str(rest);
    } else {
        // Each CR of the run ending `text` is a break of its own; written as LF, one would pair
        // with the CR before it.
        let kept = text.trim_end_matches('\r').len();
        let run = text.len() - kept;
        text.truncate(kept);
        text.extend(std::iter::repeat_n(line_ending.as_str(), run));
        text.push_str(piece);
    }
}

/// Attempts to detect what line ending the passed document uses.
pub fn auto_detect_line_ending(doc: &Rope) -> Option<LineEnding> {
    // Return first matched line ending. Not all possible line endings
    // are being matched, as they might be special-use only
    for line in doc.lines().take(100) {
        match get_line_ending(&line) {
            None => {}
            ending => return ending,
        }
    }
    None
}

/// Returns the passed line's line ending, if any.
pub fn get_line_ending(line: &RopeSlice) -> Option<LineEnding> {
    // Last character as str.
    let g1 = line.slice(line.len_chars().saturating_sub(1)..).as_str().unwrap();

    // Last two characters as str, or empty str if they're not contiguous.
    // It's fine to punt on the non-contiguous case, because Ropey guarantees
    // that CRLF is always contiguous.
    let g2 = line.slice(line.len_chars().saturating_sub(2)..).as_str().unwrap_or("");

    // First check the two-character case for CRLF, then check the single-character case.
    LineEnding::from_str(g2).or_else(|| LineEnding::from_str(g1))
}

/// Returns the passed line's line ending, if any.
pub fn get_line_ending_of_str(line: &str) -> Option<LineEnding> {
    if line.ends_with("\u{000D}\u{000A}") {
        Some(LineEnding::Crlf)
    } else if line.ends_with('\u{000A}') {
        Some(LineEnding::LF)
    } else if line.ends_with('\u{000D}') {
        Some(LineEnding::CR)
    } else {
        None
    }
}

/// Returns the char index of the end of the given line, not including its line ending.
pub fn line_end_char_index(slice: &RopeSlice, line: usize) -> usize {
    slice.line_to_char(line + 1)
        - get_line_ending(&slice.line(line)).map(|le| le.len_chars()).unwrap_or(0)
}

/// Returns the char index of the end of the given RopeSlice, not including
/// any final line ending.
pub fn rope_end_without_line_ending(slice: &RopeSlice) -> usize {
    slice.len_chars() - get_line_ending(slice).map(|le| le.len_chars()).unwrap_or(0)
}

#[cfg(test)]
mod line_ending_tests {
    use super::*;

    #[test]
    fn line_ending_autodetect() {
        assert_eq!(auto_detect_line_ending(&Rope::from_str("\n")), Some(LineEnding::LF));
        assert_eq!(auto_detect_line_ending(&Rope::from_str("\r\n")), Some(LineEnding::Crlf));
        assert_eq!(auto_detect_line_ending(&Rope::from_str("hello")), None);
        assert_eq!(auto_detect_line_ending(&Rope::from_str("")), None);
        assert_eq!(
            auto_detect_line_ending(&Rope::from_str("hello\nkeydo\r\n")),
            Some(LineEnding::LF)
        );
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
        assert!(matches!(
            normalize_line_endings("a\r\nb", LineEnding::Crlf),
            Cow::Borrowed("a\r\nb")
        ));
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
        assert_eq!(
            normalize_line_endings("héllo\r\n🎉\r\nwörld", LineEnding::LF),
            "héllo\n🎉\nwörld"
        );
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
}
