//! A widget's claim on the keystream: the keys that follow go to it and not to the keymap.

use crate::action::ActionId;
use crate::action::KeyList;
use crate::action::registry::ActionRegistry;
use crate::keymap::KeyChord;
use crate::keymap::continuation::KeyContinuation;
use crate::keymap::continuation::KeyContinuations;
use crate::tui::widget::KeyClaim;
use crate::tui::widget::WidgetId;

pub(crate) struct ActiveClaim {
    pub(crate) claimant: WidgetId,
    /// The action that made the claim.
    pub(super) action: ActionId,
    /// The keys that fired the action, then those the claim has taken.
    pub(crate) typed: Vec<KeyChord>,
    /// The choices for the next key.
    pub(crate) next: KeyList,
    pub(crate) feed: KeyClaim,
}

impl ActiveClaim {
    /// `None` when the claim does not say what it takes.
    pub(super) fn continuations(&self, actions: &ActionRegistry) -> Option<KeyContinuations> {
        let keys: Vec<KeyContinuation> = self
            .next
            .iter()
            .map(|(chord, title)| KeyContinuation {
                chord: chord.clone(),
                title: Some(title.into()),
                group: None,
            })
            .collect();
        if keys.is_empty() {
            return None;
        }
        let title = actions.get(&self.action).map(|action| action.metadata.title.clone());
        Some(KeyContinuations { typed: self.typed.clone(), title, keys })
    }
}
