use std::borrow::Cow;

use ropey::Rope;
use ropey::RopeSlice;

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
mod tests;
