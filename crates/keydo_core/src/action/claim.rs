//! A widget action's claim on the key typed after it.

use super::KeyChoices;
use super::WidgetActionOutcome;
use crate::Tendril;
use crate::context::CtxMut;
use crate::context::Of;
use crate::context::Target;
use crate::keymap::KeyChord;
use crate::tui::widget::Focus;
use crate::tui::widget::Focusable;

type Take =
    dyn for<'a> FnOnce(Target<'a, Focus>, KeyChord) -> anyhow::Result<Option<KeyClaim>> + Send;

/// A claim with its widget type erased: it is handed the next key before the keymap is, and may
/// claim the one after.
#[doc(hidden)]
pub struct KeyClaim {
    /// Each key it lists and that key's title.
    pub(crate) listed: Vec<(KeyChord, Tendril)>,
    /// The title of the characters it takes and does not list.
    pub(crate) other: Option<Tendril>,
    pub(crate) take: Box<Take>,
}

impl KeyClaim {
    /// Runs `f` with the character the key types.
    pub(super) fn of_char<W: Focusable>(
        f: impl FnOnce(&mut W, char, &mut CtxMut<'_, Of<W>>) -> anyhow::Result<WidgetActionOutcome<W>>
        + Send
        + 'static,
    ) -> Self {
        Self { listed: Vec::new(), other: None, take: take(|key| key.typed_char(), f) }
    }

    /// Runs `f` with what the key stands for in `choices`.
    pub(super) fn of_choice<W: Focusable, T: Send + 'static>(
        choices: KeyChoices<T>,
        f: impl FnOnce(&mut W, T, &mut CtxMut<'_, Of<W>>) -> anyhow::Result<WidgetActionOutcome<W>>
        + Send
        + 'static,
    ) -> Self {
        Self {
            listed: choices.listed(),
            other: choices.other(),
            take: take(|key| choices.value(key), f),
        }
    }
}

/// Runs `f` with what `read` makes of the key. The claim ends there if that is nothing, or if its
/// widget is not a `W`.
fn take<W: Focusable, T: 'static>(
    read: impl FnOnce(&KeyChord) -> Option<T> + Send + 'static,
    f: impl FnOnce(&mut W, T, &mut CtxMut<'_, Of<W>>) -> anyhow::Result<WidgetActionOutcome<W>>
    + Send
    + 'static,
) -> Box<Take> {
    Box::new(move |target, key| {
        let Some(value) = read(&key) else { return Ok(None) };
        let outcome = target.run::<W, _>(|widget, ctx| f(widget, value, ctx));
        Ok(outcome.transpose()?.and_then(WidgetActionOutcome::into_claim))
    })
}
