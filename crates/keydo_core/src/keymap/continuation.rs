//! What can follow the keys typed so far, for a menu of them.

use super::Binding;
use super::KeyChord;
use crate::Tendril;
use crate::term::KeyCode;

/// The keys that continue an unfinished sequence.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct KeyContinuations {
    /// The sequence so far.
    pub typed: Vec<KeyChord>,
    /// The title of the group the sequence is the prefix of, if it has one.
    pub title: Option<Tendril>,
    /// Never empty. Letters first, then other characters, then named keys, with chords that hold
    /// a modifier after those that do not.
    pub keys: Vec<KeyContinuation>,
}

/// One key that continues a sequence: it completes a binding, starts a group, or both.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct KeyContinuation {
    pub chord: KeyChord,
    pub binding: Option<Binding>,
    pub group: Option<ContinuedGroup>,
}

/// The longer sequences through a key.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContinuedGroup {
    /// `None` for a group no layer has titled.
    pub title: Option<Tendril>,
    /// How many different keys can come next.
    pub key_count: usize,
}

/// Sorts chords as [`KeyContinuations::keys`] lists them: `a`, `A`, `b`, `/`, `Down`, `Ctrl+a`.
pub(super) fn sort_key(chord: &KeyChord) -> impl Ord + use<> {
    let (class, folded, upper) = match chord.code {
        KeyCode::Char(' ') => (2, "Space".to_owned(), false),
        KeyCode::Char(c) if c.is_alphabetic() => (0, c.to_lowercase().collect(), c.is_uppercase()),
        KeyCode::Char(c) => (1, c.to_string(), false),
        _ => (2, chord.to_string(), false),
    };
    (!chord.modifiers.is_empty(), class, folded, upper, chord.to_string())
}

#[cfg(test)]
mod tests;
