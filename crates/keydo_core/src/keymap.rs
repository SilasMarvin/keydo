//! Which keys run what: layers of bindings, and the keymap they make together.

use std::any::TypeId;
use std::any::type_name;
use std::cmp::Ordering;

use tracing::warn;

use crate::mode::ModeId;
use crate::plugin::Plugin;
use crate::tui::widget::Renderable;

mod binding;
mod builder;
pub mod continuation;
pub mod group;
mod key;
mod layer;
mod scope;
mod trie;

pub use binding::Binding;
pub use binding::BindingInvocation;
pub use binding::ParamsSource;
pub use builder::BindsIn;
pub use builder::KeyBindingBuilder;
pub use builder::UnkeyedBinding;
pub use key::KeyChord;
pub use key::KeySequence;
pub use key::KeySequenceToken;
pub use key::ParseKeySequenceError;
pub use key::dangerous_chord_reason;
pub use key::default_leader_sequence;
pub use layer::KeymapEditError;
pub use layer::KeymapLayer;
pub use layer::LayerId;
pub use scope::BindingScope;
pub use scope::KeyScope;
pub use scope::ScopeOf;
pub use trie::KeymapMatch;
pub use trie::KeymapTrie;

/// The priority of every plugin's default keys. Between plugins, the one added later wins.
const DEFAULT_KEYS_PRIORITY: i32 = 0;

pub struct KeymapRegistry {
    next_ordinal: u64,
    layers: Vec<KeymapLayer>,
    leader: Vec<KeyChord>,
}

impl KeymapRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_layer(&mut self, id: LayerId, priority: i32) -> &mut KeymapLayer {
        let ordinal = self.next_ordinal;
        self.next_ordinal = self.next_ordinal.wrapping_add(1);
        self.layers.push(KeymapLayer {
            id,
            priority,
            ordinal,
            bindings: Vec::new(),
            groups: Vec::new(),
            owner: None,
        });
        self.layers.last_mut().expect("just pushed")
    }

    /// The layer of `P`'s default keys, created empty the first time.
    #[doc(hidden)]
    pub fn default_keys<P: Plugin>(&mut self) -> &mut KeymapLayer {
        let owner = TypeId::of::<P>();
        if let Some(at) = self.layers.iter().position(|layer| layer.owner == Some(owner)) {
            return &mut self.layers[at];
        }
        let path = type_name::<P>();
        let krate = path.split("::").next().unwrap_or(path);
        let layer =
            self.push_layer(LayerId::new(format!("{krate}.defaults")), DEFAULT_KEYS_PRIORITY);
        layer.owner = Some(owner);
        layer
    }

    pub fn layers(&self) -> &[KeymapLayer] {
        &self.layers
    }

    pub fn set_leader(&mut self, leader: KeySequence) {
        let Some(chords) = leader.chords_only() else {
            warn!("Leader sequence cannot include the Leader token; keeping existing leader.");
            return;
        };

        for chord in &chords {
            if let Some(reason) = dangerous_chord_reason(chord) {
                warn!(chord = ?chord, "{reason}");
            }
        }

        self.leader = chords;
    }

    pub fn build_trie_for_widget_and_mode<T: Renderable>(&self, mode: &ModeId) -> KeymapTrie {
        self.build_trie(KeyScope::Mode { widget_type: TypeId::of::<T>(), mode: *mode })
    }

    pub fn build_trie(&self, scope: KeyScope) -> KeymapTrie {
        let mut layers: Vec<&KeymapLayer> = self.layers.iter().collect();
        layers.sort_by(|a, b| binding_precedence_cmp(a, b));

        let mut trie = KeymapTrie::default();
        for layer in &layers {
            for binding in &layer.bindings {
                if binding.scope != scope {
                    continue;
                }
                let sequence = binding.sequence.expand_with_leader(&self.leader);
                trie.insert(&sequence, binding.clone());
            }
        }
        // Titles go on last, as one with no keys under its prefix is dropped.
        for group in layers.iter().flat_map(|layer| &layer.groups) {
            if group.scope == scope {
                trie.set_title(&group.prefix.expand_with_leader(&self.leader), &group.title);
            }
        }

        trie
    }
}

impl Default for KeymapRegistry {
    fn default() -> Self {
        let leader = default_leader_sequence()
            .chords_only()
            .expect("default leader sequence has no Leader token");
        Self { next_ordinal: 0, layers: Vec::new(), leader }
    }
}

fn binding_precedence_cmp(a: &KeymapLayer, b: &KeymapLayer) -> Ordering {
    match a.priority.cmp(&b.priority) {
        Ordering::Equal => a.ordinal.cmp(&b.ordinal),
        other => other,
    }
}

#[cfg(test)]
mod tests;
