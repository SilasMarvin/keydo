//! A buffer's text as Vim sees it: lines whose terminator is one position past their last
//! character, and no line after a final terminator.

use keydo_buffer_search::LastSearch;
use keydo_core::chars::char_is_word;
use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::line_ending::line_end_char_index;
use keydo_core::movement::last_nonblank_line;
use keydo_core::syntax::Syntax;
use ropey::RopeSlice;

use crate::state::Place;

/// What kind of word a character belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// Whitespace, and a line's end.
    Blank,
    Punctuation,
    Word,
}

/// Where [`Text::forward`] or [`Text::backward`] went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// To another character of the line.
    Within,
    /// Onto a line's end.
    LineEnd,
    /// Forward, to the start of the next line.
    NextLine,
}

#[derive(Clone, Copy)]
pub(crate) struct Text<'a> {
    slice: RopeSlice<'a>,
    /// What it was last searched for, which `n` goes to.
    search: Option<&'a LastSearch>,
    /// Its tree, which tells brackets in code from those in strings.
    syntax: Option<&'a Syntax>,
    /// Whether the empty line after a final terminator counts, as it does for a cursor typing
    /// there.
    typing: bool,
}

impl<'a> Text<'a> {
    pub(crate) fn new(slice: RopeSlice<'a>) -> Self {
        Self { slice, search: None, syntax: None, typing: false }
    }

    pub(crate) fn searched_for(self, search: Option<&'a LastSearch>) -> Self {
        Self { search, ..self }
    }

    pub(crate) fn parsed_as(self, syntax: Option<&'a Syntax>) -> Self {
        Self { syntax, ..self }
    }

    pub(crate) fn while_typing(self) -> Self {
        Self { typing: true, ..self }
    }

    pub(crate) fn search(&self) -> Option<&'a LastSearch> {
        self.search
    }

    pub(crate) fn syntax(&self) -> Option<&'a Syntax> {
        self.syntax
    }

    pub(crate) fn slice(&self) -> RopeSlice<'a> {
        self.slice
    }

    pub(crate) fn len(&self) -> usize {
        self.slice.len_chars()
    }

    /// The last line, which is not the empty one a rope has after a final terminator unless
    /// typing.
    pub(crate) fn last_line(&self) -> usize {
        if self.typing { self.slice.len_lines() - 1 } else { last_nonblank_line(self.slice) }
    }

    pub(crate) fn line_of(&self, pos: usize) -> usize {
        self.slice.char_to_line(pos.min(self.len())).min(self.last_line())
    }

    pub(crate) fn line_start(&self, line: usize) -> usize {
        self.slice.line_to_char(line.min(self.slice.len_lines()))
    }

    /// The position of the line's terminator, or the text's end.
    pub(crate) fn line_end(&self, line: usize) -> usize {
        line_end_char_index(&self.slice, line)
    }

    /// The start of the line after, past this one's terminator.
    pub(crate) fn next_line_start(&self, line: usize) -> usize {
        self.line_start(line + 1)
    }

    pub(crate) fn is_empty_line(&self, line: usize) -> bool {
        self.line_start(line) == self.line_end(line)
    }

    pub(crate) fn is_line_end(&self, pos: usize) -> bool {
        pos >= self.line_end(self.line_of(pos))
    }

    pub(crate) fn char(&self, pos: usize) -> Option<char> {
        if self.is_line_end(pos) { None } else { self.slice.get_char(pos) }
    }

    /// The line's first character that is not whitespace, or its end.
    pub(crate) fn indent_end(&self, line: usize) -> usize {
        self.skip_blanks(self.line_start(line))
    }

    pub(crate) fn skip_blanks(&self, mut pos: usize) -> usize {
        while self.char(pos).is_some_and(char::is_whitespace) {
            pos += 1;
        }
        pos
    }

    /// Where a block cursor sent to a line's first word lands: on its last character when it is
    /// all whitespace.
    pub(crate) fn first_non_blank(&self, line: usize) -> usize {
        self.on_char(self.indent_end(line))
    }

    /// `pos`, or the last character of its line when it is past that.
    pub(crate) fn on_char(&self, pos: usize) -> usize {
        let line = self.line_of(pos);
        let (start, end) = (self.line_start(line), self.line_end(line));
        if pos < end || end == start { pos.clamp(start, end) } else { self.prev(end).max(start) }
    }

    /// The grapheme after `pos`.
    pub(crate) fn next(&self, pos: usize) -> usize {
        next_grapheme_boundary(self.slice, pos)
    }

    /// The grapheme before `pos`.
    pub(crate) fn prev(&self, pos: usize) -> usize {
        prev_grapheme_boundary(self.slice, pos)
    }

    /// The class of the character at `pos`, all but [`Class::Blank`] alike when `long`.
    pub(crate) fn class(&self, pos: usize, long: bool) -> Class {
        match self.char(pos) {
            None => Class::Blank,
            Some(ch) if ch.is_whitespace() => Class::Blank,
            Some(ch) if long || char_is_word(ch) => Class::Word,
            Some(_) => Class::Punctuation,
        }
    }

    /// Steps `pos` forward over line ends; `None`, unmoved, at the end of the last line.
    pub(crate) fn forward(&self, pos: &mut usize) -> Option<Step> {
        let line = self.line_of(*pos);
        if *pos >= self.line_end(line) {
            if line == self.last_line() {
                return None;
            }
            *pos = self.line_start(line + 1);
            return Some(Step::NextLine);
        }
        *pos = self.next(*pos).min(self.line_end(line));
        Some(if *pos == self.line_end(line) { Step::LineEnd } else { Step::Within })
    }

    /// Steps `pos` back over line ends; `None`, unmoved, at the start of the text.
    pub(crate) fn backward(&self, pos: &mut usize) -> Option<Step> {
        let line = self.line_of(*pos);
        if *pos > self.line_start(line) {
            *pos = self.prev(*pos).max(self.line_start(line));
            return Some(Step::Within);
        }
        let above = line.checked_sub(1)?;
        *pos = self.line_end(above);
        Some(Step::LineEnd)
    }

    /// Whether `pos` is on an empty line.
    pub(crate) fn on_empty_line(&self, pos: usize) -> bool {
        self.is_empty_line(self.line_of(pos))
    }

    pub(crate) fn is_line_start(&self, pos: usize) -> bool {
        self.line_start(self.line_of(pos)) == pos
    }

    /// Whether only whitespace is before `pos` on its line.
    pub(crate) fn is_in_indent(&self, pos: usize) -> bool {
        self.indent_end(self.line_of(pos)) >= pos
    }

    pub(crate) fn string(&self, start: usize, end: usize) -> String {
        self.slice.slice(start..end).to_string()
    }

    pub(crate) fn place(&self, pos: usize) -> Place {
        let line = self.line_of(pos);
        Place { line, offset: pos.saturating_sub(self.line_start(line)) }
    }

    /// Where `place` is, or as near to it as the text goes.
    pub(crate) fn at(&self, place: Place) -> usize {
        let line = place.line.min(self.last_line());
        (self.line_start(line) + place.offset).min(self.line_end(line))
    }

    /// The position after the character at `pos`, or `pos` at a line's end.
    pub(crate) fn past(&self, pos: usize) -> usize {
        if self.is_line_end(pos) { pos } else { self.next(pos) }
    }

    /// The word at `pos` or after it on the line, or else what is there between whitespace.
    pub(crate) fn word_at(&self, pos: usize) -> Option<(usize, usize)> {
        let end = self.line_end(self.line_of(pos));
        let find = |is_wanted: fn(Class) -> bool| {
            let mut start = pos;
            while start < end && !is_wanted(self.class(start, false)) {
                start = self.next(start);
            }
            (start < end).then_some(start)
        };
        let mut start =
            find(|class| class == Class::Word).or_else(|| find(|class| class != Class::Blank))?;
        let class = self.class(start, false);
        let mut last = start;
        // Punctuation takes what follows it, up to whitespace.
        let goes_on =
            |next| if class == Class::Word { next == class } else { next != Class::Blank };
        while last < end && goes_on(self.class(last, false)) {
            last = self.next(last);
        }
        while !self.is_line_start(start) && self.class(self.prev(start), false) == class {
            start = self.prev(start);
        }
        Some((start, last))
    }
}
