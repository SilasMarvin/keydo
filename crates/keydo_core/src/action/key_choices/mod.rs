//! The keys an action can be given next.

use crate::Tendril;
use crate::keymap::KeyChord;

/// The keys an action can be given next and the `T` each stands for, for
/// [`WidgetActionOutcome::choose_key`](super::WidgetActionOutcome::choose_key).
///
/// ```
/// # use keydo_core::action::KeyChoices;
/// # use keydo_core::term::KeyCode;
/// enum Around {
///     Lines,
///     Char(char),
/// }
///
/// let choices = KeyChoices::new()
///     .key('(', "Parentheses", Around::Char('('))
///     .key(KeyCode::Enter, "Line Breaks", Around::Lines)
///     .or_char("Other Character", |ch| Some(Around::Char(ch)));
/// ```
#[must_use]
pub struct KeyChoices<T> {
    keys: Vec<(KeyChord, Tendril, T)>,
    other: Option<(Tendril, Box<ReadChar<T>>)>,
}

type ReadChar<T> = dyn FnOnce(char) -> Option<T> + Send;

impl<T> KeyChoices<T> {
    pub fn new() -> Self {
        Self { keys: Vec::new(), other: None }
    }

    /// `key` stands for `value`. A menu lists it as `title`, in the order added. A key added again
    /// replaces the first.
    pub fn key(mut self, key: impl Into<KeyChord>, title: impl Into<Tendril>, value: T) -> Self {
        let key = key.into();
        self.keys.retain(|(listed, ..)| *listed != key);
        self.keys.push((key, title.into(), value));
        self
    }

    /// Any other character stands for what `read` makes of it, or for nothing on `None`. A menu
    /// lists them last, together, as `title`.
    pub fn or_char(
        mut self,
        title: impl Into<Tendril>,
        read: impl FnOnce(char) -> Option<T> + Send + 'static,
    ) -> Self {
        self.other = Some((title.into(), Box::new(read)));
        self
    }

    pub(super) fn listed(&self) -> Vec<(KeyChord, Tendril)> {
        self.keys.iter().map(|(key, title, _)| (key.clone(), title.clone())).collect()
    }

    pub(super) fn other(&self) -> Option<Tendril> {
        self.other.as_ref().map(|(title, _)| title.clone())
    }

    /// What `key` stands for.
    pub(super) fn value(self, key: &KeyChord) -> Option<T> {
        if let Some((.., value)) = self.keys.into_iter().find(|(listed, ..)| listed == key) {
            return Some(value);
        }
        let (_, read) = self.other?;
        read(key.typed_char()?)
    }
}

impl<T> Default for KeyChoices<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
