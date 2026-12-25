//! Selecting the word, paragraph, function or other object a cursor is in, and moving between those
//! the syntax tree gives.
//!
//! Word, paragraph and syntax objects are ported from helix-core.

use keydo_core::chars::CharCategory;
use keydo_core::chars::categorize_char;
use keydo_core::chars::char_is_whitespace;
use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::line_ending::rope_is_line_ending;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::movement::pair::FoundPair;
use keydo_core::movement::pair::Pair;
use keydo_core::movement::pair::PairSearch;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::syntax::LanguageRegistry;
use keydo_core::syntax::Syntax;
use keydo_core::syntax::textobject::ObjectPart;
use keydo_core::syntax::textobject::ObjectSearch;
use keydo_core::syntax::textobject::SyntaxObject;
use ropey::RopeSlice;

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

/// `selection` with each range replaced by the `object` at its cursor. `None` when it is a syntax
/// object whose `extent` no language at a cursor marks.
///
/// `count` is how many paragraphs to select, or how many pairs out to go; the other objects ignore
/// it. A range with no such pair or syntax object around it is unchanged. On whitespace there is no
/// word, and only the cursor is left. `syntax` is the text's tree, which holds the syntax objects
/// and tells delimiters in code from those in strings and comments.
pub fn select_textobject(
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
                let Some(FoundPair { open, close, .. }) = search.around(range) else {
                    return range;
                };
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
                let Some(found) = search.around(range.cursor(slice)) else { return range };
                Range::new(found.start, found.end).with_direction(range.direction())
            });
            return search.is_marked().then_some(selected);
        }
    })
}

/// `selection` with each range at the `count`th `object` after or before its cursor, or the last
/// there is, with the cursor at its far end. With [`Movement::Extend`], each extends to there
/// instead. `None` when no language at a cursor marks such objects.
///
/// Only the languages at a cursor are searched: from HTML, the functions in a script are not
/// found. A range with no object in that direction is unchanged.
#[allow(clippy::too_many_arguments)]
pub fn goto_object(
    slice: RopeSlice,
    syntax: &Syntax,
    languages: &LanguageRegistry,
    selection: Selection,
    object: SyntaxObject,
    direction: Direction,
    count: usize,
    behaviour: Movement,
) -> Option<Selection> {
    let mut search = ObjectSearch::new(slice, syntax, languages, object, ObjectPart::Movement);
    let went = selection.transform(|range| {
        let mut found = range;
        for _ in 0..count {
            let Some(next) = search.beside(found.cursor(slice), direction) else { break };
            found = Range::new(next.start, next.end).with_direction(direction);
        }
        match behaviour {
            Movement::Move => found,
            Movement::Extend => range.put_cursor(slice, found.cursor(slice), true),
        }
    });
    search.is_marked().then_some(went)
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
