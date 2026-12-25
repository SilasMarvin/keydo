//! Selecting the word, paragraph, function or other object a cursor is in, and moving between those
//! the syntax tree gives.
//!
//! Word, paragraph and syntax objects are ported from helix-core.

use ropey::RopeSlice;

use crate::chars::CharCategory;
use crate::chars::categorize_char;
use crate::chars::char_is_whitespace;
use crate::graphemes::next_grapheme_boundary;
use crate::graphemes::prev_grapheme_boundary;
use crate::line_ending::rope_is_line_ending;
use crate::movement::Direction;
use crate::movement::pair::FoundPair;
use crate::movement::pair::Pair;
use crate::movement::pair::PairSearch;
use crate::selection::Range;
use crate::selection::Selection;
use crate::syntax::LanguageRegistry;
use crate::syntax::Syntax;
use crate::syntax::textobject::ObjectPart;
use crate::syntax::textobject::ObjectSearch;
use crate::syntax::textobject::SyntaxObject;

/// Something in the text to select from anywhere within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextObject {
    /// A run of word characters, or of punctuation.
    Word,
    /// A run of anything but whitespace.
    LongWord,
    /// Lines with no blank line between them.
    Paragraph,
    /// What a pair of delimiters holds.
    Pair(Pair),
    /// A part of the code, as the language's query marks it.
    Syntax(SyntaxObject),
}

/// How much of a [`TextObject`] to select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extent {
    /// The object alone. Of a function, type, test or element, its body.
    Inside,
    /// The whole of a function, type, test or element. Of the others, the object with what sets it
    /// apart: the whitespace beside a word, the blank lines after a paragraph, the delimiters
    /// themselves, or the comma after a parameter.
    Around,
}

/// `selection` with each range replaced by the `object` at its cursor, as
/// [`Editor::select_textobject`](crate::tui::widget::editor::Editor::select_textobject) describes.
/// `syntax` is the text's tree, which holds the syntax objects and tells delimiters in code from
/// those in strings and comments. `None` when no language at a cursor marks the syntax object.
pub(crate) fn select_textobject(
    slice: RopeSlice,
    syntax: Option<&Syntax>,
    languages: &LanguageRegistry,
    selection: Selection,
    object: TextObject,
    extent: Extent,
    count: usize,
) -> Option<Selection> {
    Some(match object {
        TextObject::Word => selection.transform(|range| select_word(slice, range, extent, false)),
        TextObject::LongWord => {
            selection.transform(|range| select_word(slice, range, extent, true))
        }
        TextObject::Paragraph => {
            selection.transform(|range| select_paragraph(slice, range, extent, count))
        }
        TextObject::Pair(pair) => {
            let mut search = PairSearch::new(slice, syntax, pair, count);
            selection.transform(|range| {
                let Some(FoundPair { open, close }) = search.around(range) else { return range };
                let (from, to) = match extent {
                    Extent::Inside => (next_grapheme_boundary(slice, open), close),
                    Extent::Around => (open, next_grapheme_boundary(slice, close)),
                };
                Range::new(from, to).with_direction(range.direction())
            })
        }
        TextObject::Syntax(object) => {
            let syntax = syntax?;
            let part = match extent {
                Extent::Inside => ObjectPart::Inside,
                Extent::Around => ObjectPart::Around,
            };
            let mut search = ObjectSearch::new(slice, syntax, languages, object, part);
            let selected = selection.transform(|range| {
                let cursor = slice.char_to_byte(range.cursor(slice));
                let Some(found) = search.around(cursor) else { return range };
                Range::new(slice.byte_to_char(found.start), slice.byte_to_char(found.end))
                    .with_direction(range.direction())
            });
            return search.is_marked().then_some(selected);
        }
    })
}

/// The `count`th object `search` finds from the cursor of `range` in `direction`, or the last one
/// there is, with the cursor at its far end. `range` itself when there is none.
pub(crate) fn goto_object(
    slice: RopeSlice,
    search: &mut ObjectSearch,
    range: Range,
    direction: Direction,
    count: usize,
) -> Range {
    let mut range = range;
    for _ in 0..count {
        let cursor = slice.char_to_byte(range.cursor(slice));
        let Some(found) = search.beside(cursor, direction) else { break };
        range = Range::new(slice.byte_to_char(found.start), slice.byte_to_char(found.end))
            .with_direction(direction);
    }
    range
}

fn select_word(slice: RopeSlice, range: Range, extent: Extent, long: bool) -> Range {
    let cursor = range.cursor(slice);
    // By the first char of each grapheme, so a combining mark does not end the word it is in.
    let category = |pos: usize| slice.get_char(pos).map(categorize_char);
    let is_blank = |category: &Option<CharCategory>| {
        matches!(category, None | Some(CharCategory::Whitespace | CharCategory::Eol))
    };
    let here = category(cursor);
    if is_blank(&here) {
        return Range::point(cursor);
    }
    let in_word = |pos: usize| {
        let there = category(pos);
        if long { !is_blank(&there) } else { there == here }
    };

    let mut start = cursor;
    while start > 0 {
        let prev = prev_grapheme_boundary(slice, start);
        if !in_word(prev) {
            break;
        }
        start = prev;
    }
    let mut end = next_grapheme_boundary(slice, cursor);
    while in_word(end) {
        end = next_grapheme_boundary(slice, end);
    }

    if extent == Extent::Around {
        let after = slice.chars_at(end).take_while(|&ch| char_is_whitespace(ch)).count();
        if after > 0 {
            end += after;
        } else {
            let before = slice.chars_at(start).reversed();
            start -= before.take_while(|&ch| char_is_whitespace(ch)).count();
        }
    }
    Range::new(start, end)
}

fn select_paragraph(slice: RopeSlice, range: Range, extent: Extent, count: usize) -> Range {
    let mut end = range.cursor_line(slice);
    let is_blank = |line: usize| rope_is_line_ending(slice.line(line));
    let here_blank = is_blank(end);
    let mut start = end;
    let before_paragraph = here_blank && end + 1 < slice.len_lines() && !is_blank(end + 1);
    if before_paragraph {
        // The last blank line before a paragraph selects that paragraph.
        start += 1;
        end += 1;
    } else {
        // From its first line, a paragraph starts here rather than at the one before.
        if !here_blank && is_blank(end.saturating_sub(1)) {
            start += 1;
        }
        start = paragraph_start(slice, start);
    }

    let mut lines = slice.lines_at(end).map(rope_is_line_ending).peekable();
    let mut selected = 0;
    for _ in 0..count {
        let first = end;
        while lines.next_if(|&blank| !blank).is_some() {
            end += 1;
        }
        selected += usize::from(end > first);
        while lines.next_if(|&blank| blank).is_some() {
            end += 1;
        }
        if lines.peek().is_none() {
            break;
        }
    }
    // Too few to the end of the text: take in the paragraph before as well, unless the blank lines
    // that end it already led back to one.
    let has_led_back = selected == 0 && !before_paragraph;
    if selected + usize::from(has_led_back) < count && lines.peek().is_none() {
        start = paragraph_start(slice, start);
    }

    if extent == Extent::Inside {
        while end > start && is_blank(end - 1) {
            end -= 1;
        }
    }
    Range::new(slice.line_to_char(start), slice.line_to_char(end))
}

/// The first line of the paragraph that ends before `line`, passing over blank lines to reach it.
fn paragraph_start(slice: RopeSlice, mut line: usize) -> usize {
    let mut lines = slice.lines_at(line).reversed().map(rope_is_line_ending).peekable();
    while lines.next_if(|&blank| blank).is_some() {
        line -= 1;
    }
    while lines.next_if(|&blank| !blank).is_some() {
        line -= 1;
    }
    line
}

#[cfg(test)]
mod tests;
