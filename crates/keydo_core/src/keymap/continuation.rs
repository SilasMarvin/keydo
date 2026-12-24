//! What can follow the keys typed so far, for a menu of them.

use super::KeyChord;
use crate::Tendril;
use crate::term::KeyCode;

/// The keys that continue an unfinished sequence.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct KeyContinuations {
    /// The sequence so far. Empty when an action that no key ran waits for the next one.
    pub typed: Vec<KeyChord>,
    /// The title of the group the sequence is the prefix of, or of the action that waits
    /// for the next key. `None` for a group no layer has titled.
    pub title: Option<Tendril>,
    /// Bound keys have letters first, then other characters, then named keys, with chords that
    /// hold a modifier after those that do not. The choices of an action are in its own order.
    pub keys: Vec<KeyContinuation>,
    /// What any other character does, when an action takes one. `keys` is empty only if this is
    /// not `None`.
    pub other: Option<Tendril>,
}

/// One key that continues a sequence: it does something, starts a group, or both.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct KeyContinuation {
    pub chord: KeyChord,
    /// What the key does: the title of the binding it completes, or the one its action gives it.
    pub title: Option<Tendril>,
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
