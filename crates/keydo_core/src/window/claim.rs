//! A widget's claim on the next key, which goes to it and not to the keymap.

use super::pending_keys::PendingKeysSnapshot;
use crate::action::ActionId;
use crate::action::KeyClaim;
use crate::action::registry::ActionRegistry;
use crate::keymap::continuation::KeyContinuation;
use crate::keymap::continuation::KeyContinuations;
use crate::tui::widget::WidgetId;

pub(crate) struct ActiveClaim {
    pub(crate) claimant: WidgetId,
    /// The action that made the claim.
    pub(crate) action: ActionId,
    /// The keys and count that fired the action, then the keys it has taken since.
    pub(crate) keys: PendingKeysSnapshot,
    pub(crate) claim: KeyClaim,
}

impl ActiveClaim {
    /// `None` when the claim does not say what it takes.
    pub(super) fn continuations(&self, actions: &ActionRegistry) -> Option<KeyContinuations> {
        let KeyClaim { listed, other, .. } = &self.claim;
        if listed.is_empty() && other.is_none() {
            return None;
        }
        let keys = listed
            .iter()
            .map(|(chord, title)| KeyContinuation {
                chord: chord.clone(),
                title: Some(title.clone()),
                group: None,
            })
            .collect();
        let title = actions.get(&self.action).map(|action| action.metadata.title.clone());
        Some(KeyContinuations { typed: self.keys.keys.clone(), title, keys, other: other.clone() })
    }
}
