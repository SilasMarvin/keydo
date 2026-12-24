//! A widget action's claim on the keys typed after it.

use crate::Tendril;
use crate::context::CtxMut;
use crate::context::Of;
use crate::context::Target;
use crate::keymap::KeyChord;
use crate::tui::widget::Focus;
use crate::tui::widget::Focusable;

/// Whether a key claim keeps the keystream after the key it was handed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClaimFlow {
    /// Hand it the next key too.
    Continue,
    /// Hand it the next key too, which these are the choices for.
    ContinueListing(KeyList),
    /// Give the keystream back to the keymap.
    Release,
}

/// Keys a claim takes and what each does, for a menu to show in this order. It is only a guide: the
/// claim is handed every key, listed or not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyList(Vec<(KeyChord, Tendril)>);

impl KeyList {
    /// Lists each key, written as in a binding, with its title.
    ///
    /// # Panics
    ///
    /// If a string is not a valid key.
    pub fn new<K: Into<KeyChord>, T: Into<Tendril>>(
        keys: impl IntoIterator<Item = (K, T)>,
    ) -> Self {
        Self(keys.into_iter().map(|(key, title)| (key.into(), title.into())).collect())
    }

    /// Each key and its title.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&KeyChord, &str)> {
        self.0.iter().map(|(key, title)| (key, title.as_str()))
    }
}

/// A claim with its widget type erased. It is handed each key before the keymap is.
pub(crate) type KeyClaim = Box<dyn for<'a> FnMut(Target<'a, Focus>, KeyChord) -> ClaimFlow + Send>;

/// Erases the widget type of `f`. The claim releases if its widget is not a `W`.
pub(super) fn widget_claim<W: Focusable>(
    mut f: impl FnMut(&mut W, KeyChord, &mut CtxMut<'_, Of<W>>) -> ClaimFlow + Send + 'static,
) -> KeyClaim {
    Box::new(move |target, chord| {
        target.run::<W, _>(|w, ctx| f(w, chord, ctx)).unwrap_or(ClaimFlow::Release)
    })
}

#[cfg(test)]
mod tests;
