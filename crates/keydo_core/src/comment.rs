//! Toggling line and block comments.
//!
//! Partly derived from <https://github.com/helix-editor/helix/blob/master/helix-core/src/comment.rs>

use std::borrow::Cow;
use std::fmt;

use keydo_stdx::rope::RopeSliceExt;
use ropey::RopeSlice;

use crate::Tendril;
use crate::chars::char_is_word;
use crate::graphemes::next_grapheme_boundary;
use crate::indent::IndentContext;
use crate::indent::comment_token;
use crate::selection::Range;
use crate::selection::Selection;
use crate::syntax::config::BlockComment;
use crate::syntax::config::LanguageConfig;
use crate::transaction::Transaction;

/// Which comments [`Editor::toggle_comments`](crate::tui::widget::editor::Editor::toggle_comments)
/// puts in and takes out. A language with only one kind of token always uses that kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommentStyle {
    /// Takes out either kind, and puts in line comments.
    Either,
    Line,
    /// Around each selection, or the text of the line a bare cursor is on.
    Block,
}

/// No language at the selection has comment tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct NoCommentTokens;

impl fmt::Display for NoCommentTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("No comment tokens for this language")
    }
}

impl std::error::Error for NoCommentTokens {}

/// Text to comment, with no whitespace at either end, and the language to do it in.
#[derive(Clone, Copy)]
struct Piece<'a> {
    from: usize,
    to: usize,
    config: &'a LanguageConfig,
}

/// Selected lines next to each other, commented in one language. It has at least one line, and none
/// is blank.
struct Group<'a> {
    config: &'a LanguageConfig,
    lines: Vec<Piece<'a>>,
}

impl Group<'_> {
    fn has_line_tokens(&self) -> bool {
        !self.config.comment_tokens.is_empty()
    }
}

/// A token put in at `from`, or the text from `from` to `to` taken out.
struct Edit {
    from: usize,
    to: usize,
    token: Option<Tendril>,
    closes: bool,
}

impl Edit {
    fn remove(from: usize, to: usize) -> Self {
        Self { from, to, token: None, closes: false }
    }

    fn open(at: usize, token: &str) -> Self {
        Self { from: at, to: at, token: Some(format!("{token} ").into()), closes: false }
    }

    fn close(at: usize, token: &str) -> Self {
        Self { from: at, to: at, token: Some(format!(" {token}").into()), closes: true }
    }
}

impl<'a> IndentContext<'a> {
    /// Uncomments the selection when all of it is commented, and comments it otherwise. Changes
    /// nothing when it is blank.
    pub(crate) fn toggle_comments(
        &self,
        selection: &Selection,
        style: CommentStyle,
    ) -> Result<Transaction, NoCommentTokens> {
        let text = self.text();
        let groups = self.selected_lines(selection)?;
        let regions = self.selected_regions(selection);
        let edits = match style {
            CommentStyle::Block
                if regions.iter().all(|piece| !piece.config.block_comment_tokens.is_empty()) =>
            {
                remove_blocks(text, &regions).unwrap_or_else(|| add_blocks(text, &regions))
            }
            CommentStyle::Either => {
                remove_blocks(text, groups.iter().flat_map(|group| &group.lines))
                    .or_else(|| remove_blocks(text, &regions))
                    .unwrap_or_else(|| toggle_lines(text, &groups))
            }
            CommentStyle::Line | CommentStyle::Block => toggle_lines(text, &groups),
        };
        if edits.is_empty() {
            return Ok(Transaction::default());
        }
        let selection = map_selection(text, selection, &edits);
        let changes = edits.into_iter().map(|edit| (edit.from, edit.to, edit.token));
        Ok(Transaction::change(self.rope(), changes).with_selection(selection))
    }

    /// The lines selected that have text, each group in the language its first line is in.
    fn selected_lines(&self, selection: &Selection) -> Result<Vec<Group<'a>>, NoCommentTokens> {
        let mut unknown = false;
        let mut groups = Vec::new();
        for (start, end) in selection.line_ranges(self.text()) {
            let lines: Vec<_> =
                (start..=end).filter_map(|line| self.trimmed(self.line_bounds(line))).collect();
            let Some(&(from, to)) = lines.first() else { continue };
            let Some(config) = self.comment_language(from, to) else {
                unknown = true;
                continue;
            };
            let lines = lines.into_iter().map(|(from, to)| Piece { from, to, config }).collect();
            groups.push(Group { config, lines });
        }
        if groups.is_empty() && unknown { Err(NoCommentTokens) } else { Ok(groups) }
    }

    /// The text of each selection, and of the line each bare cursor is on.
    fn selected_regions(&self, selection: &Selection) -> Vec<Piece<'a>> {
        let mut bounds: Vec<_> = selection
            .iter()
            .filter_map(|range| {
                self.trimmed(if is_cursor(self.text(), range) {
                    self.line_bounds(self.text().char_to_line(range.from()))
                } else {
                    (range.from(), range.to())
                })
            })
            .collect();
        // A cursor's line can start before a selection earlier on it.
        bounds.sort_unstable();
        let mut regions: Vec<Piece> = Vec::with_capacity(bounds.len());
        for (from, to) in bounds {
            match regions.last_mut() {
                Some(last) if from < last.to => last.to = last.to.max(to),
                _ => {
                    let config = self.comment_language(from, to);
                    regions.extend(config.map(|config| Piece { from, to, config }));
                }
            }
        }
        regions
    }

    /// The language to comment the text between `from` and `to` in: the one it already is a comment
    /// in, or the innermost that all of it is in, of those with comment tokens.
    fn comment_language(&self, from: usize, to: usize) -> Option<&'a LanguageConfig> {
        let text = self.text();
        let byte = |pos| text.char_to_byte(pos) as u32;
        let mut configs = self.languages_over(byte(from), byte(to - 1));
        configs.retain(|config| {
            !config.comment_tokens.is_empty() || !config.block_comment_tokens.is_empty()
        });
        // Comments can hold another language, as Rust's doc comments do, and commenting the end of
        // embedded code out puts that line in the code.
        let line = text.char_to_line(from);
        let commented = configs.iter().find(|&&config| {
            line_token(text, line, config).is_some()
                || block_ends(text, &Piece { from, to, config }).is_some()
        });
        if commented.is_some() {
            return commented.copied();
        }
        match configs[..] {
            // The body of an `html!` macro is highlighted as HTML, but read by Rust.
            [html, rust, ..] if html.name() == "html" && rust.name() == "rust" => Some(rust),
            _ => configs.first().copied(),
        }
    }

    fn line_bounds(&self, line: usize) -> (usize, usize) {
        let start = self.text().line_to_char(line);
        (start, start + self.text().line(line).len_chars())
    }

    /// The text between `from` and `to` without whitespace at either end; `None` when it is blank.
    fn trimmed(&self, (from, to): (usize, usize)) -> Option<(usize, usize)> {
        let slice = self.text().slice(from..to);
        let start = slice.first_non_whitespace_char()?;
        let end = slice.last_non_whitespace_char()?;
        Some((from + start, from + end + 1))
    }
}

fn is_cursor(text: RopeSlice, range: &Range) -> bool {
    range.to() <= next_grapheme_boundary(text, range.from())
}

/// The longest line comment token `line` starts with, unless it is part of what opens a block
/// comment, as `--` is in Lua's `--[[`, or of a word, as `REM` can be.
fn line_token<'c>(text: RopeSlice, line: usize, config: &'c LanguageConfig) -> Option<&'c str> {
    let token = comment_token(text, line, config)?;
    let slice = text.line(line);
    let rest = slice.slice(slice.first_non_whitespace_char()?..);
    let opens_block = config
        .block_comment_tokens
        .iter()
        .any(|block| block.open.len() > token.len() && rest.starts_with(&block.open));
    let in_word = token.ends_with(char_is_word)
        && rest.get_char(token.chars().count()).is_some_and(char_is_word);
    (!opens_block && !in_word).then_some(token)
}

/// Uncomments `groups` when every line is commented, and comments them otherwise, with line
/// comments where the language has them.
fn toggle_lines(text: RopeSlice, groups: &[Group]) -> Vec<Edit> {
    let removed: Option<Vec<_>> = groups
        .iter()
        .map(|group| {
            if group.has_line_tokens() {
                remove_line_tokens(text, group)
            } else {
                remove_blocks(text, &group.lines)
            }
        })
        .collect();
    let edits = removed.unwrap_or_else(|| {
        let add = |group: &Group| {
            if group.has_line_tokens() {
                add_line_tokens(text, group)
            } else {
                add_blocks(text, &group.lines)
            }
        };
        groups.iter().map(add).collect()
    });
    edits.into_iter().flatten().collect()
}

/// `None` when a line has no token.
fn remove_line_tokens(text: RopeSlice, group: &Group) -> Option<Vec<Edit>> {
    let lines = &group.lines;
    let ends = lines
        .iter()
        .map(|line| {
            let token = line_token(text, text.char_to_line(line.from), group.config)?;
            Some(line.from + token.chars().count())
        })
        .collect::<Option<Vec<_>>>()?;
    // The space after a token goes with it only when every line has one, to keep them aligned. A
    // line that is just a token has nothing to align.
    let spaced = |end| text.get_char(end) == Some(' ');
    let margin = lines.iter().zip(&ends).all(|(line, &end)| spaced(end) || end == line.to);
    let edits = lines.iter().zip(&ends);
    Some(
        edits
            .map(|(line, &end)| Edit::remove(line.from, end + usize::from(margin && spaced(end))))
            .collect(),
    )
}

/// Puts the tokens as many characters into each line as the least indented one is.
fn add_line_tokens(text: RopeSlice, group: &Group) -> Vec<Edit> {
    let lines = &group.lines;
    let start = |line: &Piece| text.line_to_char(text.char_to_line(line.from));
    let column = lines.iter().map(|line| line.from - start(line)).min().unwrap_or(0);
    let token = &group.config.comment_tokens[0];
    lines.iter().map(|line| Edit::open(start(line) + column, token)).collect()
}

/// `None` when there are no pieces, or one is not a block comment.
fn remove_blocks<'p>(
    text: RopeSlice,
    pieces: impl IntoIterator<Item = &'p Piece<'p>>,
) -> Option<Vec<Edit>> {
    let mut edits = Vec::new();
    for piece in pieces {
        let (open, close) = block_ends(text, piece)?;
        let start = open + usize::from(open < close && text.char(open) == ' ');
        let end = close - usize::from(start < close && text.char(close - 1) == ' ');
        edits.push(Edit::remove(piece.from, start));
        edits.push(Edit::remove(end, piece.to));
    }
    (!edits.is_empty()).then_some(edits)
}

/// Leaves alone the pieces that are block comments already.
fn add_blocks(text: RopeSlice, pieces: &[Piece]) -> Vec<Edit> {
    let mut edits = Vec::with_capacity(pieces.len() * 2);
    for piece in pieces.iter().filter(|piece| block_ends(text, piece).is_none()) {
        let tokens = &piece.config.block_comment_tokens[0];
        edits.push(Edit::open(piece.from, &tokens.open));
        edits.push(Edit::close(piece.to, &tokens.close));
    }
    edits
}

/// Where the opening token of the block comment `piece` is ends, and where the closing one starts.
fn block_ends(text: RopeSlice, piece: &Piece) -> Option<(usize, usize)> {
    let slice = text.slice(piece.from..piece.to);
    let tokens = piece
        .config
        .block_comment_tokens
        .iter()
        .filter(|tokens| {
            let len = tokens.open.chars().count() + tokens.close.chars().count();
            slice.len_chars() >= len
                && slice.starts_with(&tokens.open)
                && slice.ends_with(&tokens.close)
        })
        .max_by_key(|tokens| (tokens.open.len(), tokens.close.len()))?;
    let inner = slice.byte_slice(tokens.open.len()..slice.len_bytes() - tokens.close.len());
    (!closes_early(&Cow::from(inner), tokens)).then(|| {
        let open = piece.from + tokens.open.chars().count();
        (open, piece.to - tokens.close.chars().count())
    })
}

/// Whether a comment that `inner` is in ends within it, as in `/* a */ b /* c */`.
fn closes_early(inner: &str, tokens: &BlockComment) -> bool {
    let mut nested = 0;
    let mut rest = inner;
    while let Some(close) = rest.find(&tokens.close) {
        if tokens.open != tokens.close {
            nested += rest[..close].matches(&tokens.open).count();
        }
        if nested == 0 {
            return true;
        }
        nested -= 1;
        rest = &rest[close + tokens.close.len()..];
    }
    false
}

/// Keeps a cursor on its character, and has a selection take in the tokens put at its ends, so that
/// toggling again takes them out. [`Selection::map`] can't: where two selections touch, it has no
/// position between the token that closes one and the one that opens the next.
fn map_selection(text: RopeSlice, selection: &Selection, edits: &[Edit]) -> Selection {
    // How far the text after each edit moves.
    let mut moved = Vec::with_capacity(edits.len() + 1);
    let mut total = 0isize;
    moved.push(total);
    for edit in edits {
        let added = edit.token.as_ref().map_or(0, |token| token.chars().count());
        total += added as isize - (edit.to - edit.from) as isize;
        moved.push(total);
    }
    let map = |pos: usize, after_open: bool| {
        let before = edits.partition_point(|edit| {
            edit.to < pos || (edit.to == pos && (edit.token.is_none() || edit.closes || after_open))
        });
        // Text taken out leaves its positions where it was.
        let pos = edits.get(before).map_or(pos, |edit| pos.min(edit.from));
        pos.saturating_add_signed(moved[before])
    };

    let ranges = selection.iter().map(|range| {
        if is_cursor(text, range) {
            let start = map(range.from(), true);
            // No further than its character still goes, when some of it was taken out.
            let end = (start + range.len()).min(map(range.to(), false)).max(start);
            Range::new(start, end).with_direction(range.direction())
        } else {
            Range::new(map(range.from(), false), map(range.to(), false))
                .with_direction(range.direction())
        }
    });
    Selection::new(ranges.collect(), selection.primary_index())
}

#[cfg(test)]
mod tests;
