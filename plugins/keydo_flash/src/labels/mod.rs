//! Finding the words on screen and giving each a label.

use std::ops::Range;

use keydo_core::chars::char_is_word;
use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::plugin::deps::ratatui::layout::Position;
use keydo_core::tui::widget::document::visible::Shown;
use ropey::RopeSlice;

/// The keys a label is made of. The nearest words get the labels that start with the first.
pub(crate) const ALPHABET: &[char] = &[
    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's',
    't', 'u', 'v', 'w', 'x', 'y', 'z',
];

/// A word on screen and the two keys that name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    /// The chars of the word.
    pub(crate) word: Range<usize>,
    /// The grapheme after the word's first, which the label's second key is drawn over.
    second: usize,
    pub(crate) label: [char; 2],
}

impl Target {
    /// Each key of the label with the char of the grapheme it is drawn over.
    pub(crate) fn cells(&self) -> [(usize, char); 2] {
        [(self.word.start, self.label[0]), (self.second, self.label[1])]
    }
}

/// The labelled words among `shown`, nearest `cursor` first, as many as there are labels for.
///
/// `shown` is every grapheme on screen, in text order. A word is labelled where both of its
/// label's cells are on screen, side by side.
pub(crate) fn targets(text: RopeSlice, shown: &[Shown], cursor: usize) -> Vec<Target> {
    let words = words(text, shown);
    let after = words.partition_point(|(word, _)| word.start < cursor);
    let (before, after) = words.split_at(after);

    let mut nearest = Vec::with_capacity(words.len());
    let (mut before, mut after) = (before.iter().rev(), after.iter());
    loop {
        let (next, prev) = (after.next(), before.next());
        if next.is_none() && prev.is_none() {
            break;
        }
        nearest.extend(next);
        nearest.extend(prev);
    }

    let keys = ALPHABET.len();
    nearest
        .into_iter()
        .take(keys * keys)
        .enumerate()
        .map(|(i, (word, second))| Target {
            word: word.clone(),
            second: *second,
            label: [ALPHABET[i / keys], ALPHABET[i % keys]],
        })
        .collect()
}

/// Every word that starts on screen with room for a label, in text order, with the char of the
/// grapheme its label's second key goes over.
fn words(text: RopeSlice, shown: &[Shown]) -> Vec<(Range<usize>, usize)> {
    let len = text.len_chars();
    let is_word = |char_idx: usize| char_idx < len && char_is_word(text.char(char_idx));

    let mut words = Vec::new();
    for (i, first) in shown.iter().enumerate() {
        let start = first.char_idx;
        if !is_word(start) || (start > 0 && is_word(prev_grapheme_boundary(text, start))) {
            continue;
        }
        // The next grapheme of the text, shown in the next cell: inline text between the two
        // would split the label. The end of the text is shown too, but there is no grapheme
        // there to draw over.
        let second = next_grapheme_boundary(text, start);
        let beside = Position::new(first.cell.x + first.width, first.cell.y);
        let side_by_side = shown
            .get(i + 1)
            .is_some_and(|next| next.char_idx == second && second < len && next.cell == beside);
        if !side_by_side {
            continue;
        }
        let mut end = second;
        while is_word(end) {
            end = next_grapheme_boundary(text, end);
        }
        words.push((start..end, second));
    }
    words
}

#[cfg(test)]
mod tests;
