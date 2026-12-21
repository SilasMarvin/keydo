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
mod tests {
    use std::borrow::Cow;

    use keydo_core::graphemes::grapheme_width;
    use ropey::Rope;

    use super::*;

    /// Every grapheme of `text` on screen, one row per line.
    fn all_shown(text: &Rope) -> Vec<Shown> {
        let slice = text.slice(..);
        let mut shown = Vec::new();
        let (mut at, mut column, mut row) = (0, 0, 0);
        while at < slice.len_chars() {
            let line = slice.char_to_line(at) as u16;
            if line != row {
                (column, row) = (0, line);
            }
            let next = next_grapheme_boundary(slice, at);
            let width = grapheme_width(&Cow::from(slice.slice(at..next))) as u16;
            shown.push(Shown { char_idx: at, cell: Position::new(column, row), width });
            column += width;
            at = next;
        }
        let end = Position::new(0, slice.len_lines() as u16);
        shown.push(Shown { char_idx: at, cell: end, width: 1 });
        shown
    }

    fn labelled(text: &str, cursor: usize) -> Vec<(String, String)> {
        let rope = Rope::from_str(text);
        targets(rope.slice(..), &all_shown(&rope), cursor)
            .into_iter()
            .map(|target| {
                (rope.slice(target.word.clone()).to_string(), target.label.iter().collect())
            })
            .collect()
    }

    fn pairs(labels: &[(&str, &str)]) -> Vec<(String, String)> {
        labels.iter().map(|(word, label)| (word.to_string(), label.to_string())).collect()
    }

    #[test]
    fn every_word_is_labelled_and_nothing_between_words_is() {
        let labels = labelled("let total_1 = (x + yy);\n", 0);

        assert_eq!(labels, pairs(&[("let", "aa"), ("total_1", "ab"), ("x", "ac"), ("yy", "ad")]));
    }

    #[test]
    fn labels_go_to_the_words_nearest_the_cursor_first_on_either_side() {
        // The cursor is on `three`.
        let labels = labelled("one two three four five\n", 8);

        assert_eq!(
            labels,
            pairs(&[("three", "aa"), ("two", "ab"), ("four", "ac"), ("one", "ad"), ("five", "ae")])
        );
    }

    #[test]
    fn the_word_the_cursor_is_inside_counts_as_before_it() {
        // The cursor is on the `r` of `three`.
        let labels = labelled("one two three four\n", 10);

        assert_eq!(labels, pairs(&[("four", "aa"), ("three", "ab"), ("two", "ac"), ("one", "ad")]));
    }

    #[test]
    fn a_word_of_one_grapheme_puts_its_second_key_over_what_follows_it() {
        let rope = Rope::from_str("a\nb");

        let targets = targets(rope.slice(..), &all_shown(&rope), 0);

        // `a` is followed by its line ending; `b` by the end of the text, which is no grapheme.
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].cells(), [(0, 'a'), (1, 'a')]);
    }

    #[test]
    fn a_word_that_starts_off_screen_or_has_one_cell_on_screen_is_not_labelled() {
        let rope = Rope::from_str("alpha beta gamma\n");
        // Scrolled sideways: `pha beta g` is what shows.
        let drawn: Vec<_> = all_shown(&rope)
            .into_iter()
            .filter(|shown| (2..12).contains(&shown.char_idx))
            .collect();

        let targets = targets(rope.slice(..), &drawn, 0);

        let words: Vec<String> =
            targets.iter().map(|target| rope.slice(target.word.clone()).to_string()).collect();
        assert_eq!(words, ["beta"]);
    }

    #[test]
    fn a_word_split_over_two_rows_after_its_first_grapheme_is_not_labelled() {
        let rope = Rope::from_str("ab cd\n");
        let mut drawn = all_shown(&rope);
        // A soft wrap between `c` and `d`.
        for shown in &mut drawn[4..] {
            shown.cell.y += 1;
        }

        let targets = targets(rope.slice(..), &drawn, 0);

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].word, 0..2);
    }

    #[test]
    fn a_word_whose_second_cell_is_pushed_along_by_inline_text_is_not_labelled() {
        let rope = Rope::from_str("x = yy\n");
        let mut drawn = all_shown(&rope);
        // Five columns of inline text after `x`.
        for shown in &mut drawn[1..] {
            shown.cell.x += 5;
        }

        let targets = targets(rope.slice(..), &drawn, 0);

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].word, 4..6);
    }

    #[test]
    fn a_wide_grapheme_takes_two_columns_of_a_label() {
        let labels = labelled("中文 x\n", 0);

        assert_eq!(labels, pairs(&[("中文", "aa"), ("x", "ab")]));
    }

    #[test]
    fn a_grapheme_of_several_chars_is_one_cell_of_a_word() {
        // `e` with a combining acute accent, twice over.
        let labels = labelled("e\u{301}e\u{301}t x\n", 0);

        assert_eq!(labels, pairs(&[("e\u{301}e\u{301}t", "aa"), ("x", "ab")]));
    }

    #[test]
    fn the_words_farthest_from_the_cursor_go_without_once_the_labels_run_out() {
        let all = ALPHABET.len() * ALPHABET.len();
        let text: String = (0..all + 5).map(|i| format!("w{i} ")).collect();
        let rope = Rope::from_str(&text);

        let targets = targets(rope.slice(..), &all_shown(&rope), 0);

        assert_eq!(targets.len(), all);
        assert_eq!(targets[0].label, ['a', 'a']);
        assert_eq!(targets[all - 1].label, ['z', 'z']);
        let last = rope.slice(targets[all - 1].word.clone()).to_string();
        assert_eq!(last, format!("w{}", all - 1), "the five past it are the farthest");
    }
}
