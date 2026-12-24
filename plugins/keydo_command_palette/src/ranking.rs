//! Ranks the actions a query fuzzily matches, with nucleo.

use std::cell::RefCell;
use std::cmp::Reverse;

use nucleo::Config;
use nucleo::Matcher;
use nucleo::Utf32Str;
use nucleo::pattern::Atom;
use nucleo::pattern::AtomKind;
use nucleo::pattern::CaseMatching;
use nucleo::pattern::Normalization;

use crate::widget::ActionEntry;

thread_local! {
    /// Reused: a matcher carries a sizeable scratch buffer.
    static MATCHER: RefCell<Matcher> = RefCell::new(Matcher::new(Config::DEFAULT));
}

/// How well an action fits a query, best first: the action the query names exactly, then those
/// every word matches in id or title, then those it matches only with category or description.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    Named,
    InName(Reverse<u32>),
    InDetails(Reverse<u32>),
}

/// The indices of the `actions` every word of `query` fuzzily matches, in id and title, or else
/// with category, description, usage and full help too; best fit first, then shorter id, then id.
/// Every action, by id, when `query` is empty.
pub(crate) fn rank(actions: &[ActionEntry], query: &str) -> Vec<usize> {
    if query.trim().is_empty() {
        let mut all: Vec<usize> = (0..actions.len()).collect();
        all.sort_by(|a, b| actions[*a].id.cmp(&actions[*b].id));
        return all;
    }
    let words: Vec<Atom> = query
        .split_whitespace()
        .map(|word| {
            Atom::new(word, CaseMatching::Ignore, Normalization::Smart, AtomKind::Fuzzy, false)
        })
        .collect();
    let first = query.split_whitespace().next();
    let mut ranked: Vec<(Fit, usize)> = MATCHER.with_borrow_mut(|matcher| {
        let mut chars = Vec::new();
        let mut score = |text: &str| -> Option<u32> {
            let text = Utf32Str::new(text, &mut chars);
            words.iter().map(|word| word.score(text, matcher).map(u32::from)).sum()
        };
        actions
            .iter()
            .enumerate()
            .filter_map(|(index, action)| {
                let fit = if first.is_some_and(|first| first.eq_ignore_ascii_case(&action.id)) {
                    Fit::Named
                } else if let Some(score) = score(&action.name) {
                    Fit::InName(Reverse(score))
                } else {
                    Fit::InDetails(Reverse(score(&action.details)?))
                };
                Some((fit, index))
            })
            .collect()
    });
    ranked.sort_by(|(fit, a), (other, b)| {
        let (a, b) = (&actions[*a].id, &actions[*b].id);
        fit.cmp(other).then(a.len().cmp(&b.len())).then(a.cmp(b))
    });
    ranked.into_iter().map(|(_, index)| index).collect()
}

#[cfg(test)]
mod tests;
