//! Edits that keep indentation and line comments going: Enter, Tab and Backspace in leading
//! whitespace, opening a line, inserting on an empty line, and joining lines.
//!
//! Partly derived from <https://github.com/helix-editor/helix/blob/master/helix-term/src/commands.rs>

use std::cmp::Reverse;

use keydo_stdx::rope::RopeSliceExt;
use smallvec::SmallVec;
use smallvec::smallvec;

use super::IndentContext;
use super::IndentStyle;
use crate::Tendril;
use crate::graphemes::prev_grapheme_boundary;
use crate::line_ending::line_end_char_index;
use crate::movement::skip_while;
use crate::selection::Range;
use crate::selection::Selection;
use crate::syntax::config::LanguageConfiguration;
use crate::transaction::Change;
use crate::transaction::Transaction;

/// The brackets and quotes that Enter between an open and its close splits onto three lines.
const PAIRS: [(char, char); 6] =
    [('(', ')'), ('{', '}'), ('[', ']'), ('\'', '\''), ('"', '"'), ('`', '`')];

/// Which side of each selected line [`IndentContext::open_lines`] opens a line on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    Below,
    Above,
}

/// Where [`Editor::insert_with_indent`](crate::tui::widget::editor::Editor::insert_with_indent)
/// puts the cursor on a line that has text; an empty line gets its computed indentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEdge {
    /// The line's first non-whitespace character.
    Start,
    /// The end of the line, before its line ending.
    End,
}

impl<'a> IndentContext<'a> {
    /// Enter at each range's cursor, or over each range when `replace`.
    ///
    /// Whitespace before the break is trimmed back to the previous range's break. The new line
    /// gets its computed indentation, or continues the line comment it breaks, and a break
    /// between a bracket or quote and its close puts the close on a line of its own. A cursor
    /// with only whitespace before it breaks at the start of its line, leaving that line empty.
    pub(crate) fn insert_newline(&self, selection: &Selection, replace: bool) -> Transaction {
        let text = self.text;
        let line_ending = self.line_ending.as_str();
        let mut changes: Vec<Change> = Vec::with_capacity(selection.len());
        let mut ranges: SmallVec<[Range; 1]> = SmallVec::with_capacity(selection.len());
        // How far the changes so far move what follows them.
        let mut global_offs: isize = 0;
        let mut last_end = 0;
        // The line a cursor in leading whitespace last broke at the start of.
        let mut broken_line = None;

        for range in selection.iter() {
            let (pos, end) = if replace {
                (range.from(), range.to())
            } else {
                let cursor = range.cursor(text);
                (cursor, cursor)
            };
            let line = text.char_to_line(pos);
            let line_start = text.line_to_char(line);

            let (local_offs, edits): (isize, SmallVec<[Change; 2]>) =
                match text.slice(line_start..pos).last_non_whitespace_char() {
                    Some(last) => {
                        let from = (line_start + last + 1).max(last_end).min(pos);
                        let (new_text, cursor) = self.break_line(line, pos, end);
                        let local = (from + cursor) as isize - pos as isize;
                        (local, smallvec![(from, end, Some(Tendril::from(new_text)))])
                    }
                    // Another cursor on the line already moved it down.
                    None if !replace && broken_line == Some(line) => (0, SmallVec::new()),
                    None => {
                        broken_line = Some(line);
                        // Not before what an earlier range on the line replaced.
                        let at = if replace { line_start.max(last_end) } else { line_start };
                        let mut edits: SmallVec<[Change; 2]> =
                            smallvec![(at, at, Some(Tendril::from(line_ending)))];
                        if pos < end {
                            edits.push((pos, end, None));
                        }
                        (self.line_ending.len_chars() as isize, edits)
                    }
                };
            let delta: isize = edits
                .iter()
                .map(|(from, to, inserted)| char_len(inserted) as isize - (to - from) as isize)
                .sum();

            let shift = |at: usize, by: isize| (at as isize + by + global_offs) as usize;
            // The anchor moves with the text around it.
            let anchor_offs: isize = edits
                .iter()
                .map(|(from, to, inserted)| match range.anchor {
                    anchor if *to < anchor || (*to == anchor && anchor < range.head) => {
                        char_len(inserted) as isize - (to - from) as isize
                    }
                    anchor if *from < anchor => *from as isize - anchor as isize,
                    _ => 0,
                })
                .sum();
            ranges.push(if replace || range.anchor == range.head {
                Range::point(shift(pos, local_offs))
            } else {
                let anchor = shift(range.anchor, anchor_offs);
                // A forward range ends on its cursor, which may sit inside what it inserted.
                let anchor = if range.anchor < range.head {
                    anchor.min(shift(pos, local_offs))
                } else {
                    anchor
                };
                Range::new(anchor, shift(range.head, local_offs))
            });
            global_offs += delta;
            last_end = end;
            changes.extend(edits);
        }

        Transaction::change(self.rope, changes.into_iter())
            .with_selection(Selection::new(ranges, selection.primary_index()))
    }

    /// The text that breaks `line` at `pos`, the text up to `end` replaced, and where the cursor
    /// goes in it.
    fn break_line(&self, line: usize, pos: usize, end: usize) -> (String, usize) {
        let text = self.text;
        let line_ending = self.line_ending.as_str();
        let comment = self.continue_comments.then(|| self.continued_comment_token(line)).flatten();
        let slice = text.line(line);
        let indent = match slice.first_non_whitespace_char() {
            Some(first) if comment.is_some() => slice.slice(..first).to_string(),
            _ => self.indent_for_new_line(text.char_to_line(end), end, line),
        };
        let prev = if pos == 0 { ' ' } else { text.char(pos - 1) };
        let curr = text.get_char(end).unwrap_or(' ');

        let mut new_text = String::from(line_ending);
        new_text.push_str(&indent);
        if let Some(token) = comment {
            new_text.push_str(token);
            new_text.push(' ');
        } else if PAIRS.contains(&(prev, curr)) {
            new_text.push_str(self.indentation.unit());
            let cursor = new_text.chars().count();
            new_text.push_str(line_ending);
            new_text.push_str(&indent);
            return (new_text, cursor);
        }
        let cursor = new_text.chars().count();
        (new_text, cursor)
    }

    /// One level of indentation at each range's cursor, `count` times; with spaces, the first
    /// level only reaches the next display column that is a multiple of the level width.
    pub(crate) fn insert_tab(&self, selection: &Selection, count: usize) -> Transaction {
        let text = self.text;
        let unit = self.indentation.unit().repeat(count.max(1));
        Transaction::change_by_selection(self.rope, selection, |range| {
            let cursor = range.cursor(text);
            let indent = match self.indentation.style() {
                IndentStyle::Tabs => unit.as_str(),
                IndentStyle::Spaces(_) => {
                    let line_start = text.line_to_char(text.char_to_line(cursor));
                    let tab_width = self.indentation.tab_columns();
                    let column = super::visual_width(text.slice(line_start..cursor), tab_width);
                    &unit[column % self.indentation.level_columns()..]
                }
            };
            (cursor, cursor, Some(Tendril::from(indent)))
        })
    }

    /// Backspace at each range's cursor. In leading whitespace it deletes back to the previous
    /// indent stop, or one tab; elsewhere one grapheme. `None` when every cursor is at the start.
    pub(crate) fn delete_char_backward(&self, selection: &Selection) -> Option<Transaction> {
        let text = self.text;
        let deletions: Vec<(usize, usize)> = selection
            .iter()
            .map(|range| range.cursor(text))
            .filter(|&pos| pos > 0)
            .map(|pos| self.dedent(pos).unwrap_or_else(|| (prev_grapheme_boundary(text, pos), pos)))
            .collect();
        (!deletions.is_empty()).then(|| Transaction::delete(self.rope, deletions.into_iter()))
    }

    /// What Backspace at `pos` deletes when only spaces and tabs come before it on its line.
    fn dedent(&self, pos: usize) -> Option<(usize, usize)> {
        let text = self.text;
        let line_start = text.line_to_char(text.char_to_line(pos));
        let fragment = text.slice(line_start..pos);
        if fragment.len_chars() == 0 || !fragment.chars().all(|ch| ch == ' ' || ch == '\t') {
            return None;
        }
        if text.char(pos - 1) == '\t' {
            return Some((pos - 1, pos));
        }
        let width = super::visual_width(fragment, self.indentation.tab_columns());
        let level = self.indentation.level_columns();
        let drop = match width % level {
            0 => level,
            drop => drop,
        };
        let spaces = fragment
            .chars_at(fragment.len_chars())
            .reversed()
            .take(drop)
            .take_while(|&ch| ch == ' ')
            .count();
        Some((pos - spaces, pos))
    }

    /// `count` new lines on the `open` side of each range's line, each indented as computed or,
    /// with `continue_comments` and the editor's setting on, continuing the line's comment, with a
    /// cursor after the indentation of each.
    pub(crate) fn open_lines(
        &self,
        selection: &Selection,
        open: Open,
        count: usize,
        continue_comments: bool,
    ) -> Transaction {
        let text = self.text;
        let count = count.max(1);
        let line_ending = self.line_ending.as_str();
        let line_ending_len = self.line_ending.len_chars();
        let mut changes: Vec<Change> = Vec::with_capacity(selection.len());
        let mut ranges: SmallVec<[Range; 1]> = SmallVec::with_capacity(selection.len() * count);
        let mut offs = 0;

        for range in selection.iter() {
            let line = text.char_to_line(match open {
                Open::Below if !range.is_empty() => prev_grapheme_boundary(text, range.to()),
                Open::Below => range.head,
                Open::Above => range.from(),
            });
            let new_line = match open {
                Open::Below => line + 1,
                Open::Above => line,
            };
            let above = new_line.saturating_sub(1);
            let comment = (continue_comments && self.continue_comments)
                .then(|| self.continued_comment_token(line))
                .flatten();
            let (insert_at, insert_at_width) = if new_line == 0 {
                (0, 0)
            } else {
                (line_end_char_index(&text, above), line_ending_len)
            };
            let slice = text.line(line);
            let mut indent = match slice.first_non_whitespace_char() {
                Some(first) if comment.is_some() => slice.slice(..first).to_string(),
                _ => self.indent_for_new_line(above, insert_at, line),
            };
            if let Some(token) = comment {
                indent.push_str(token);
                indent.push(' ');
            }

            let one = if new_line == 0 {
                format!("{indent}{line_ending}")
            } else {
                format!("{line_ending}{indent}")
            };
            let inserted = one.repeat(count);
            let indent_len = indent.chars().count();
            let pos = offs + insert_at + insert_at_width;
            ranges.extend(
                (0..count)
                    .map(|i| Range::point(pos + i * (line_ending_len + indent_len) + indent_len)),
            );
            offs += inserted.chars().count();
            changes.push((insert_at, insert_at, Some(Tendril::from(inserted))));
        }

        let primary = selection.primary_index() * count;
        Transaction::change(self.rope, changes.into_iter())
            .with_selection(Selection::new(ranges, primary))
    }

    /// A cursor per range: on an empty line, after the indentation computed for it; on a line
    /// with text, at its `edge`.
    pub(crate) fn insert_with_indent(&self, selection: &Selection, edge: LineEdge) -> Transaction {
        let text = self.text;
        let mut changes: Vec<Change> = Vec::new();
        let mut ranges: SmallVec<[Range; 1]> = SmallVec::with_capacity(selection.len());
        let mut offs = 0;

        for range in selection.iter() {
            let line = range.cursor_line(text);
            let line_start = text.line_to_char(line);
            let line_end = line_end_char_index(&text, line);
            if line_end == line_start {
                let indent = match line.checked_sub(1) {
                    Some(above) => {
                        self.indent_for_new_line(above, line_end_char_index(&text, above), line)
                    }
                    None => self.indent_for_new_line(0, 0, 0),
                };
                let width = indent.chars().count();
                ranges.push(Range::point(offs + line_start + width));
                offs += width;
                if width > 0 {
                    changes.push((line_start, line_start, Some(Tendril::from(indent))));
                }
            } else {
                // Placed in the old text, then moved past the indentation inserted above.
                let pos = match edge {
                    LineEdge::Start => text
                        .line(line)
                        .first_non_whitespace_char()
                        .map_or(line_start, |first| line_start + first),
                    LineEdge::End => line_end,
                };
                ranges.push(Range::point(pos + offs));
            }
        }

        Transaction::change(self.rope, changes.into_iter())
            .with_selection(Selection::new(ranges, selection.primary_index()))
    }

    /// Each range's lines joined into one, or a range on one line joined with the `count` lines
    /// below it. A joined line loses its leading whitespace, and the comment token it repeats
    /// from the line above, and is separated by a space unless it was blank. With
    /// `select_space`, each separating space is selected. `None` when there is nothing to join.
    pub(crate) fn join_lines(
        &self,
        selection: &Selection,
        count: usize,
        select_space: bool,
    ) -> Option<Transaction> {
        let text = self.text;
        let is_blank = |ch: char| matches!(ch, ' ' | '\t');
        let mut changes: Vec<Change> = Vec::new();
        // Joining onto the empty line after a final line ending would delete that line ending.
        let last_line = text.char_to_line(text.len_chars().saturating_sub(1));

        let mut spans: Vec<(usize, usize)> = selection
            .iter()
            .map(|range| {
                let (start, end) = range.line_range(text);
                let end = if start == end { end + count.max(1) } else { end };
                (start, end.min(last_line))
            })
            .collect();
        spans.sort_unstable();
        // Spans that share a line break are joined as one, so no break is changed twice.
        let spans = spans.into_iter().fold(Vec::<(usize, usize)>::new(), |mut spans, span| {
            match spans.last_mut() {
                Some(last) if span.0 < last.1 => last.1 = last.1.max(span.1),
                _ => spans.push(span),
            }
            spans
        });

        for (start, end) in spans {
            let byte = text.char_to_byte(text.line_to_char(start));
            let mut tokens: Vec<&str> = self
                .language_at(byte)
                .map(|config| config.comment_tokens.iter().map(String::as_str).collect())
                .unwrap_or_default();
            // Longest first, so `///` is not read as `//`.
            tokens.sort_unstable_by_key(|token| Reverse(token.len()));

            let first = text.line_to_char(start);
            let first = skip_while(text, first, is_blank).unwrap_or(first);
            let first_line = text.slice(first..);
            let mut current = tokens.iter().copied().find(|token| first_line.starts_with(token));

            for line in start..end {
                let from = line_end_char_index(&text, line);
                let mut to = text.line_to_char(line + 1);
                to = skip_while(text, to, is_blank).unwrap_or(text.len_chars());
                let rest = text.slice(to..);
                if let Some(token) = tokens.iter().copied().find(|token| rest.starts_with(token)) {
                    if Some(token) == current {
                        to += token.chars().count();
                        to = skip_while(text, to, is_blank).unwrap_or(text.len_chars());
                    } else {
                        current = Some(token);
                    }
                }
                let separator =
                    (to != line_end_char_index(&text, line + 1)).then(|| Tendril::from(" "));
                changes.push((from, to, separator));
            }
        }

        if changes.is_empty() {
            return None;
        }
        changes.sort_unstable_by_key(|(from, _, _)| *from);
        changes.dedup();

        let spaces: SmallVec<[Range; 1]> = if select_space {
            let mut offset = 0;
            changes
                .iter()
                .filter_map(|(from, to, separator)| {
                    let removed = to - from - usize::from(separator.is_some());
                    let space = separator.is_some().then(|| Range::point(from - offset));
                    offset += removed;
                    space
                })
                .collect()
        } else {
            SmallVec::new()
        };
        let transaction = Transaction::change(self.rope, changes.into_iter());
        if spaces.is_empty() {
            return Some(transaction);
        }
        Some(transaction.with_selection(Selection::new(spaces, 0)))
    }

    /// The configuration of the innermost language at `byte`.
    fn language_at(&self, byte: usize) -> Option<&'a LanguageConfiguration> {
        let Some(syntax) = self.syntax else { return self.language };
        let layer = syntax.layer_for_byte_range(byte as u32, byte as u32);
        Some(&**self.languages.language(syntax.layer_language(layer)).config())
    }
}

fn char_len(text: &Option<Tendril>) -> usize {
    text.as_ref().map_or(0, |text| text.chars().count())
}

#[cfg(test)]
mod tests;
