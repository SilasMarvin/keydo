//! Finding the pair of delimiters around a range: brackets, quotes, or any character used as one.

use std::collections::HashMap;

use ropey::RopeSlice;
use tree_house::tree_sitter::Node;

use crate::movement::bracket::BRACKET_LIMIT;
use crate::movement::bracket::BRACKETS;
use crate::movement::bracket::bracket_pair;
use crate::movement::bracket::matching_bracket_within;
use crate::selection::Range;
use crate::syntax::Syntax;

/// The characters that open and close alike and count as a pair without being asked for by name.
/// Only a syntax tree can tell which two belong together.
const QUOTES: [char; 4] = ['"', '\'', '`', '|'];

/// Cap on how far to look for a character the syntax tree does not pair.
const TEXT_SEARCH_LIMIT: usize = 16384;

/// Cap on brackets with no match to pass over, each of which can cost a search that long.
const UNMATCHED_LIMIT: usize = 256;

/// The longest token read as a delimiter, such as the `r##"` that opens a raw string.
const DELIMITER_LIMIT: usize = 32;

/// Which pair of delimiters to look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Pair {
    /// The innermost pair of brackets, or of quotes where there is a syntax tree, that is around
    /// the whole selection.
    Closest,
    /// The pair this character opens or closes, around the cursor. A character that is not a
    /// bracket pairs with itself.
    Of(char),
}

/// What opens and closes the pair `ch` belongs to: both sides for a bracket, else `ch` twice.
pub fn delimiters(ch: char) -> (char, char) {
    bracket_pair(ch).unwrap_or((ch, ch))
}

/// Where the delimiters of a pair are. What [`PairSearch`] finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FoundPair {
    /// The char index of the opening delimiter.
    pub open: usize,
    /// The char index of the closing delimiter.
    pub close: usize,
}

/// A half-open span of chars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    start: usize,
    end: usize,
}

impl Span {
    fn contains(self, other: Span) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

#[derive(Debug, Clone, Copy)]
struct Found {
    open: usize,
    close: usize,
    /// The pair with the rest of its delimiters, such as all of `r#"a"#`.
    extent: Span,
}

impl Found {
    fn brackets(open: usize, close: usize) -> Self {
        Self { open, close, extent: Span { start: open, end: close + 1 } }
    }

    /// Whether `span` is the pair itself, delimiters and all.
    fn is_all_of(&self, span: Span) -> bool {
        span == self.extent || span == Span { start: self.open, end: self.close + 1 }
    }
}

/// A search for the same pair around each range of a selection.
///
/// Ranges share what they look at, so many of them cost little more than one when they are searched
/// in the order they come in the text. In any other order the result is the same.
pub struct PairSearch<'a> {
    text: RopeSlice<'a>,
    syntax: Option<&'a Syntax>,
    pair: Pair,
    count: usize,
    /// What the text searched so far holds, for each of [`BRACKETS`].
    passed: [Vec<Passed>; BRACKETS.len()],
    matches: HashMap<usize, Option<usize>>,
}

/// `stop..=span.start` has no bracket that opens a pair around `span`, nor so around anything
/// after `span`.
#[derive(Debug, Clone, Copy)]
struct Passed {
    span: Span,
    stop: usize,
}

impl<'a> PairSearch<'a> {
    /// A search of `text` for the `count`th `pair` out, counting from 1. `syntax` is the text's
    /// tree, which tells delimiters in code from those in strings and comments.
    pub fn new(text: RopeSlice<'a>, syntax: Option<&'a Syntax>, pair: Pair, count: usize) -> Self {
        let passed = Default::default();
        Self { text, syntax, pair, count: count.max(1), passed, matches: HashMap::new() }
    }

    /// The pair around `range`, passing over a [`Pair::Closest`] that is
    /// all of what is selected, so selecting around the closest pair again grows the selection.
    pub fn around(&mut self, range: Range) -> Option<FoundPair> {
        self.search(range, false)
    }

    /// [`Self::around`], or the pair that `range` itself is.
    pub fn around_or_selected(&mut self, range: Range) -> Option<FoundPair> {
        self.search(range, true)
    }

    fn search(&mut self, range: Range, or_selected: bool) -> Option<FoundPair> {
        let cursor = range.cursor(self.text);
        let span = match self.pair {
            Pair::Closest => Span { start: range.from(), end: range.to().max(range.from() + 1) },
            Pair::Of(_) => Span { start: cursor, end: cursor + 1 },
        };
        let Some(mut found) = self.next(span, or_selected) else {
            return match self.pair {
                Pair::Of(ch) if bracket_pair(ch).is_none() => self.nearest_in_text(ch, cursor),
                _ => None,
            };
        };
        for _ in 1..self.count {
            found = self.next(found.extent, false)?;
        }
        Some(FoundPair { open: found.open, close: found.close })
    }

    /// The innermost pair around `span`, or that is `span` if `or_same`.
    fn next(&mut self, span: Span, or_same: bool) -> Option<Found> {
        match self.pair {
            Pair::Of(ch) => match bracket_pair(ch) {
                Some(pair) => {
                    let kind = BRACKETS.iter().position(|&brackets| brackets == pair)?;
                    self.brackets(kind, span, or_same, 0)
                }
                None => self.quotes(&[ch], span, or_same),
            },
            Pair::Closest => {
                let mut best = self.quotes(&QUOTES, span, or_same);
                for kind in 0..BRACKETS.len() {
                    // Only a pair that opens later is closer.
                    let floor = best.map_or(0, |best| best.open + 1);
                    best = self.brackets(kind, span, or_same, floor).or(best);
                }
                best
            }
        }
    }

    /// The innermost brackets of `kind` around `span` that open at `floor` or after.
    fn brackets(&mut self, kind: usize, span: Span, or_same: bool, floor: usize) -> Option<Found> {
        let (open, close) = BRACKETS[kind];
        let mut earlier = self.passed[kind].partition_point(|passed| passed.span.end <= span.start);
        let mut unmatched = 0;
        let mut found = None;
        // Everything from here up to the span has been looked at.
        let mut at = (span.start + 1).min(self.text.len_chars());
        let stop = loop {
            let mut bound = floor;
            if let Some(i) = earlier.checked_sub(1) {
                let passed = self.passed[kind][i];
                if at <= passed.span.start + 1 {
                    at = at.min(passed.stop);
                    earlier = i;
                    continue;
                }
                bound = bound.max(passed.span.start + 1);
            }
            if at <= floor {
                break floor;
            }
            let mut before = self.text.chars_at(at).reversed().take(at - bound);
            let Some(skipped) = before.position(|ch| ch == open || ch == close) else {
                at = bound;
                continue;
            };
            at -= skipped + 1;
            let Some(other) = self.matching(at) else {
                unmatched += 1;
                if unmatched == UNMATCHED_LIMIT {
                    break 0;
                }
                continue;
            };
            let pair = Found::brackets(at.min(other), at.max(other));
            if pair.open >= floor
                && pair.extent.contains(span)
                && (or_same || !pair.is_all_of(span))
            {
                found = Some(pair);
                break at + 1;
            }
            // Step over a pair that closes before the span, with all it holds.
            at = at.min(other);
        };
        let passed = &mut self.passed[kind];
        if passed.last().is_none_or(|last| last.span.end <= span.start) {
            while passed.last().is_some_and(|last| last.stop >= stop) {
                passed.pop();
            }
            passed.push(Passed { span, stop });
        }
        found
    }

    fn matching(&mut self, pos: usize) -> Option<usize> {
        let (text, syntax) = (self.text, self.syntax);
        *self
            .matches
            .entry(pos)
            .or_insert_with(|| matching_bracket_within(text, syntax, pos, BRACKET_LIMIT))
    }

    /// The innermost node around `span` that the grammar delimits with one of `quotes`.
    fn quotes(&self, quotes: &[char], span: Span, or_same: bool) -> Option<Found> {
        self.quoted_at(quotes, span.start)
            .filter(|found| found.extent.contains(span) && (or_same || !found.is_all_of(span)))
            .max_by_key(|found| found.open)
    }

    /// Every node over `pos` that the grammar delimits with one of `quotes`, in any layer.
    fn quoted_at<'q>(
        &self,
        quotes: &'q [char],
        pos: usize,
    ) -> impl Iterator<Item = Found> + use<'a, 'q> {
        let text = self.text;
        let byte = text.char_to_byte(pos.min(text.len_chars())) as u32;
        self.syntax
            .into_iter()
            .flat_map(move |syntax| {
                syntax.layers_for_byte_range(byte, byte).filter_map(move |layer| {
                    syntax.layer_tree(layer)?.root_node().descendant_for_byte_range(byte, byte)
                })
            })
            .flat_map(|node| std::iter::successors(Some(node), Node::parent))
            .filter_map(move |node| quotes_of(text, &node, quotes))
            .filter(move |found| found.extent.start <= pos && pos < found.extent.end)
    }

    /// The `count`th `ch` on each side of `cursor`. `None` with the cursor on a `ch`, which may
    /// open a pair or close one, and when one on the way delimits something in the grammar: the
    /// quotes that end one string and begin the next are no pair.
    fn nearest_in_text(&self, ch: char, cursor: usize) -> Option<FoundPair> {
        if self.text.get_char(cursor)? == ch {
            return None;
        }
        let nth = |found: &mut dyn Iterator<Item = usize>| {
            let mut last = None;
            for pos in found.take(self.count) {
                if self.quoted_at(&[ch], pos).next().is_some() {
                    return None;
                }
                last = Some(pos);
            }
            last
        };
        let is_ch = |&(_, c): &(usize, char)| c == ch;
        let before = self.text.chars_at(cursor).reversed().take(TEXT_SEARCH_LIMIT);
        let after = self.text.chars_at(cursor).take(TEXT_SEARCH_LIMIT);
        let mut opens = before.enumerate().filter(is_ch).map(|(i, _)| cursor - i - 1);
        let mut closes = after.enumerate().filter(is_ch).map(|(i, _)| cursor + i);
        Some(FoundPair { open: nth(&mut opens)?, close: nth(&mut closes)? })
    }
}

/// The quotes that `node` starts and ends with, as tokens of its own or as the text of a leaf.
fn quotes_of(text: RopeSlice, node: &Node<'_>, quotes: &[char]) -> Option<Found> {
    let extent = span_of(text, node)?;
    let is_leaf = node.child_count() == 0;
    let (open, close) = if is_leaf {
        (extent.start, extent.end.checked_sub(1)?)
    } else {
        let first = node.child(0)?;
        let last = node.child(node.child_count() - 1)?;
        let hidden_open = Span { end: span_of(text, &first)?.start, ..extent };
        let hidden_close = Span { start: span_of(text, &last)?.end, ..extent };
        let open = delimiter(text, hidden_open, &first)?;
        let close = delimiter(text, hidden_close, &last)?;
        (open.end - 1, close.start)
    };
    let quote = text.get_char(open)?;
    if open >= close || !quotes.contains(&quote) || text.get_char(close) != Some(quote) {
        return None;
    }
    let is_quote = |ch: &char| *ch == quote;
    if is_leaf {
        // A leaf of nothing else is an operator such as `||`, or one side of `"""a"""`.
        let holds_text = !text.slice(extent.start..extent.end).chars().all(|ch| is_quote(&ch));
        return holds_text.then_some(Found { open, close, extent });
    }
    // `"a" + "b"` also starts and ends with quotes, but those are of the strings at its ends.
    let before = text.slice(extent.start..open).chars_at(open - extent.start).reversed();
    let after = text.slice(close + 1..extent.end).chars();
    if before.skip_while(is_quote).any(|ch| is_quote(&ch))
        || after.skip_while(is_quote).any(|ch| is_quote(&ch))
    {
        return None;
    }
    Some(Found { open, close, extent })
}

/// The delimiter at one end of a node: the text there that its outermost `child` leaves out, which
/// is how Rust's grammar hides those of raw strings, or else that child.
fn delimiter(text: RopeSlice, hidden: Span, child: &Node<'_>) -> Option<Span> {
    let span = if hidden.start < hidden.end {
        hidden
    } else if child.child_count() == 0 {
        span_of(text, child)?
    } else {
        return None;
    };
    (1..=DELIMITER_LIMIT).contains(&span.end.saturating_sub(span.start)).then_some(span)
}

/// Where `node` is in `text`, which an edit not yet parsed can leave it outside of.
fn span_of(text: RopeSlice, node: &Node<'_>) -> Option<Span> {
    let start = text.try_byte_to_char(node.start_byte() as usize).ok()?;
    let end = text.try_byte_to_char(node.end_byte() as usize).ok()?;
    Some(Span { start, end })
}

#[cfg(test)]
mod tests;
