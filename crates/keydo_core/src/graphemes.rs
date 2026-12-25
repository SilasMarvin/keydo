//! Utility functions to traverse the unicode graphemes of a `Rope`'s text contents.
//!
//! Based on <https://github.com/cessen/led/blob/c4fa72405f510b7fd16052f90a598c429b3104a6/src/graphemes.rs>
use std::borrow::Cow;
use std::fmt::Debug;
use std::fmt::Display;
use std::fmt::{self};
use std::marker::PhantomData;
use std::ops::Deref;
use std::ptr::NonNull;
use std::slice;
use std::str;

use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;
use ropey::str_utils::byte_to_char_idx;
use unicode_segmentation::GraphemeCursor;
use unicode_segmentation::GraphemeIncomplete;
use unicode_width::UnicodeWidthStr;

use crate::chars::char_is_whitespace;
use crate::chars::char_is_word;
use crate::line_ending::LineEnding;

#[inline]
pub fn tab_width_at(visual_x: usize, tab_width: usize) -> usize {
    tab_width - (visual_x % tab_width)
}

/// The column after `grapheme`, which is drawn at `column`.
pub fn next_column(grapheme: RopeSlice, column: usize, tab_width: usize) -> usize {
    column
        + if grapheme == "\t" {
            tab_width_at(column, tab_width)
        } else {
            grapheme_width(&Cow::from(grapheme))
        }
}

/// The columns `text`, one row without line breaks, takes.
pub fn visual_width(text: RopeSlice, tab_width: usize) -> usize {
    text.graphemes().fold(0, |column, grapheme| next_column(grapheme, column, tab_width))
}

/// A character of a row, by the column it is drawn at. What [`char_at_column`] finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CharAtColumn {
    /// Its char index in the row, or the row's length for the end of the row.
    pub char_idx: usize,
    /// The column it starts at, or the row's width for the end of the row.
    pub column: usize,
}

/// The first character of `text`, one row without line breaks, that starts at `column` or after.
///
/// It starts after `column` when that is inside a tab or a wide character, and is the end of the
/// row, at a column before the one asked for, when the row is shorter. The inverse of
/// [`visual_width`] of the text before a character.
pub fn char_at_column(text: RopeSlice, column: usize, tab_width: usize) -> CharAtColumn {
    let mut at = CharAtColumn { char_idx: 0, column: 0 };
    for grapheme in text.graphemes() {
        if at.column >= column {
            break;
        }
        at.column = next_column(grapheme, at.column, tab_width);
        at.char_idx += grapheme.len_chars();
    }
    at
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grapheme<'a> {
    Newline,
    Tab { width: usize },
    Other { g: GraphemeStr<'a> },
}

impl<'a> Grapheme<'a> {
    pub fn new(g: GraphemeStr<'a>, visual_x: usize, tab_width: u16) -> Grapheme<'a> {
        match g {
            g if g == "\t" => {
                Grapheme::Tab { width: tab_width_at(visual_x, usize::from(tab_width)) }
            }
            _ if LineEnding::from_str(&g).is_some() => Grapheme::Newline,
            _ => Grapheme::Other { g },
        }
    }

    pub fn change_position(&mut self, visual_x: usize, tab_width: u16) {
        if let Grapheme::Tab { width } = self {
            *width = tab_width_at(visual_x, usize::from(tab_width))
        }
    }

    /// Returns this grapheme’s width in terminal cells.
    #[inline]
    pub fn width(&self) -> usize {
        match *self {
            Grapheme::Other { ref g } => grapheme_width(g),
            Grapheme::Tab { width } => width,
            Grapheme::Newline => 1,
        }
    }

    pub fn is_whitespace(&self) -> bool {
        !matches!(&self, Grapheme::Other { g } if !g.chars().next().is_some_and(char_is_whitespace))
    }

    /// Soft wrapping treats non-word graphemes as break opportunities.
    pub fn is_word_boundary(&self) -> bool {
        !matches!(&self, Grapheme::Other { g,.. } if g.chars().next().is_some_and(char_is_word))
    }
}

impl Display for Grapheme<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Grapheme::Newline => write!(f, " "),
            Grapheme::Tab { width } => {
                for _ in 0..width {
                    write!(f, " ")?;
                }
                Ok(())
            }
            Grapheme::Other { ref g } => {
                write!(f, "{g}")
            }
        }
    }
}

#[must_use]
pub fn grapheme_width(g: &str) -> usize {
    if g.as_bytes()[0] <= 127 {
        1
    } else {
        // Even a zero-width cluster needs a cell for the cursor.
        UnicodeWidthStr::width(g).max(1)
    }
}

// NOTE: for byte indexing versions of these functions see `RopeSliceExt`'s
// `floor_grapheme_boundary` and `ceil_grapheme_boundary` and the rope grapheme iterators.

#[must_use]
pub fn nth_prev_grapheme_boundary(slice: RopeSlice, char_idx: usize, n: usize) -> usize {
    // Bounds check
    debug_assert!(char_idx <= slice.len_chars());

    // We work with bytes for this, so convert.
    let mut byte_idx = slice.char_to_byte(char_idx);

    // Get the chunk with our byte index in it.
    let (mut chunk, mut chunk_byte_idx, mut chunk_char_idx, _) = slice.chunk_at_byte(byte_idx);

    // Set up the grapheme cursor.
    let mut gc = GraphemeCursor::new(byte_idx, slice.len_bytes(), true);

    // Find the previous grapheme cluster boundary.
    for _ in 0..n {
        loop {
            match gc.prev_boundary(chunk, chunk_byte_idx) {
                Ok(None) => return 0,
                Ok(Some(n)) => {
                    byte_idx = n;
                    break;
                }
                Err(GraphemeIncomplete::PrevChunk) => {
                    let (a, b, c, _) = slice.chunk_at_byte(chunk_byte_idx - 1);
                    chunk = a;
                    chunk_byte_idx = b;
                    chunk_char_idx = c;
                }
                Err(GraphemeIncomplete::PreContext(n)) => {
                    let ctx_chunk = slice.chunk_at_byte(n - 1).0;
                    gc.provide_context(ctx_chunk, n - ctx_chunk.len());
                }
                _ => unreachable!(),
            }
        }
    }
    let tmp = byte_to_char_idx(chunk, byte_idx - chunk_byte_idx);
    chunk_char_idx + tmp
}

/// Finds the previous grapheme boundary before the given char position.
#[must_use]
#[inline(always)]
pub fn prev_grapheme_boundary(slice: RopeSlice, char_idx: usize) -> usize {
    nth_prev_grapheme_boundary(slice, char_idx, 1)
}

#[must_use]
pub fn nth_next_grapheme_boundary(slice: RopeSlice, char_idx: usize, n: usize) -> usize {
    // Bounds check
    debug_assert!(char_idx <= slice.len_chars());

    // We work with bytes for this, so convert.
    let mut byte_idx = slice.char_to_byte(char_idx);

    // Get the chunk with our byte index in it.
    let (mut chunk, mut chunk_byte_idx, mut chunk_char_idx, _) = slice.chunk_at_byte(byte_idx);

    // Set up the grapheme cursor.
    let mut gc = GraphemeCursor::new(byte_idx, slice.len_bytes(), true);

    // Find the nth next grapheme cluster boundary.
    for _ in 0..n {
        loop {
            match gc.next_boundary(chunk, chunk_byte_idx) {
                Ok(None) => return slice.len_chars(),
                Ok(Some(n)) => {
                    byte_idx = n;
                    break;
                }
                Err(GraphemeIncomplete::NextChunk) => {
                    chunk_byte_idx += chunk.len();
                    let (a, _, c, _) = slice.chunk_at_byte(chunk_byte_idx);
                    chunk = a;
                    chunk_char_idx = c;
                }
                Err(GraphemeIncomplete::PreContext(n)) => {
                    let ctx_chunk = slice.chunk_at_byte(n - 1).0;
                    gc.provide_context(ctx_chunk, n - ctx_chunk.len());
                }
                _ => unreachable!(),
            }
        }
    }
    let tmp = byte_to_char_idx(chunk, byte_idx - chunk_byte_idx);
    chunk_char_idx + tmp
}

/// Finds the next grapheme boundary after the given char position.
#[must_use]
#[inline(always)]
pub fn next_grapheme_boundary(slice: RopeSlice, char_idx: usize) -> usize {
    nth_next_grapheme_boundary(slice, char_idx, 1)
}

/// Returns the passed char index if it's already a grapheme boundary,
/// or the next grapheme boundary char index if not.
#[must_use]
#[inline]
pub fn ensure_grapheme_boundary_next(slice: RopeSlice, char_idx: usize) -> usize {
    if char_idx == 0 { char_idx } else { next_grapheme_boundary(slice, char_idx - 1) }
}

/// Returns the passed char index if it's already a grapheme boundary,
/// or the prev grapheme boundary char index if not.
#[must_use]
#[inline]
pub fn ensure_grapheme_boundary_prev(slice: RopeSlice, char_idx: usize) -> usize {
    if char_idx == slice.len_chars() {
        char_idx
    } else {
        prev_grapheme_boundary(slice, char_idx + 1)
    }
}

/// A highly compressed Cow<'a, str> that holds
/// atmost u31::MAX bytes and is readonly
pub struct GraphemeStr<'a> {
    ptr: NonNull<u8>,
    len: u32,
    phantom: PhantomData<&'a str>,
}

impl GraphemeStr<'_> {
    const MASK_OWNED: u32 = 1 << 31;

    fn compute_len(&self) -> usize {
        (self.len & !Self::MASK_OWNED) as usize
    }
}

impl Deref for GraphemeStr<'_> {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        unsafe {
            let bytes = slice::from_raw_parts(self.ptr.as_ptr(), self.compute_len());
            str::from_utf8_unchecked(bytes)
        }
    }
}

impl Drop for GraphemeStr<'_> {
    fn drop(&mut self) {
        if self.len & Self::MASK_OWNED != 0 {
            // free allocation
            unsafe {
                drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                    self.ptr.as_ptr(),
                    self.compute_len(),
                )));
            }
        }
    }
}

impl<'a> From<&'a str> for GraphemeStr<'a> {
    fn from(g: &'a str) -> Self {
        GraphemeStr {
            ptr: unsafe { NonNull::new_unchecked(g.as_bytes().as_ptr() as *mut u8) },
            len: i32::try_from(g.len()).unwrap() as u32,
            phantom: PhantomData,
        }
    }
}

impl From<String> for GraphemeStr<'_> {
    fn from(g: String) -> Self {
        let len = g.len();
        let ptr = Box::into_raw(g.into_bytes().into_boxed_slice()) as *mut u8;
        GraphemeStr {
            ptr: unsafe { NonNull::new_unchecked(ptr) },
            len: (i32::try_from(len).unwrap() as u32) | Self::MASK_OWNED,
            phantom: PhantomData,
        }
    }
}

impl<'a> From<Cow<'a, str>> for GraphemeStr<'a> {
    fn from(g: Cow<'a, str>) -> Self {
        match g {
            Cow::Borrowed(g) => g.into(),
            Cow::Owned(g) => g.into(),
        }
    }
}

impl<T: Deref<Target = str>> PartialEq<T> for GraphemeStr<'_> {
    fn eq(&self, other: &T) -> bool {
        self.deref() == other.deref()
    }
}
impl PartialEq<str> for GraphemeStr<'_> {
    fn eq(&self, other: &str) -> bool {
        self.deref() == other
    }
}
impl Eq for GraphemeStr<'_> {}
impl Debug for GraphemeStr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Debug::fmt(self.deref(), f)
    }
}
impl Display for GraphemeStr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Display::fmt(self.deref(), f)
    }
}
impl Clone for GraphemeStr<'_> {
    fn clone(&self) -> Self {
        self.deref().to_owned().into()
    }
}

#[cfg(test)]
mod tests {
    use ropey::Rope;

    use super::*;

    fn find(row: &str, column: usize) -> (usize, usize) {
        let row = Rope::from(row);
        let found = char_at_column(row.slice(..), column, 4);
        (found.char_idx, found.column)
    }

    #[test]
    fn a_column_finds_the_character_that_starts_there() {
        assert_eq!(find("abc", 0), (0, 0));
        assert_eq!(find("abc", 2), (2, 2));
    }

    #[test]
    fn a_column_inside_a_wide_character_or_tab_finds_the_next() {
        // Drawn over columns 0 to 3, 4 and 5, and 6.
        let row = "\t\u{6f22}b";
        assert_eq!(find(row, 1), (1, 4));
        assert_eq!(find(row, 4), (1, 4));
        assert_eq!(find(row, 5), (2, 6));
    }

    #[test]
    fn a_column_past_a_row_finds_its_end() {
        assert_eq!(find("ab", 2), (2, 2));
        assert_eq!(find("ab", 9), (2, 2));
        assert_eq!(find("", 3), (0, 0));
    }

    #[test]
    fn a_tab_is_as_wide_as_what_is_left_to_the_next_stop() {
        let width = |row: &str| visual_width(Rope::from(row).slice(..), 4);
        assert_eq!(width("\t"), 4);
        assert_eq!(width("a\t"), 4);
        assert_eq!(width("abcd\t"), 8);
    }

    #[test]
    fn every_character_is_found_at_the_width_of_the_text_before_it() {
        // Accents that are characters of their own, wide characters, and a tab after each.
        let row = Rope::from("a\u{310}e\u{301}\t\u{4eca}\u{65e5}\tx\u{6f22}\t\ty");
        let row = row.slice(..);
        let mut start = 0;
        while start < row.len_chars() {
            let column = visual_width(row.slice(..start), 4);
            assert_eq!(char_at_column(row, column, 4), CharAtColumn { char_idx: start, column });
            start = next_grapheme_boundary(row, start);
        }
    }
}
