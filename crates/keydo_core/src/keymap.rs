//! Which keys run what: layers of bindings, and the keymap they make together.

use std::any::TypeId;
use std::any::type_name;
use std::cmp::Ordering;
use std::collections::HashSet;

use crate::mode::ModeId;
use crate::plugin::Plugin;
use crate::tui::widget::Renderable;

mod binding;
mod builder;
pub mod continuation;
pub mod group;
mod key;
mod layer;
pub(crate) mod scope;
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
use key::dangerous_chord_reason;
pub use key::default_leader_sequence;
pub use layer::KeymapEditError;
pub use layer::KeymapLayer;
pub use layer::LayerId;
pub use scope::BindingScope;
pub use scope::KeyScope;
pub(crate) use scope::ScopeOf;
pub use trie::KeymapMatch;
pub use trie::KeymapTrie;

/// The priority of every plugin's default keys. Between plugins, the one added later wins.
const DEFAULT_KEYS_PRIORITY: i32 = 0;

pub struct KeymapRegistry {
    next_ordinal: u64,
    layers: Vec<KeymapLayer>,
    pub(crate) leader: Vec<KeyChord>,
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
    pub(crate) fn default_keys<P: Plugin>(&mut self) -> &mut KeymapLayer {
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

    /// Makes `leader` the leader key.
    ///
    /// # Errors
    ///
    /// [`SetLeaderError`] if `leader` contains the `Leader` key, keeping the leader there was.
    pub(crate) fn set_leader(&mut self, leader: KeySequence) -> Result<(), SetLeaderError> {
        let Some(chords) = leader.chords_only() else { return Err(SetLeaderError { leader }) };
        self.leader = chords;
        Ok(())
    }

    /// A warning for each chord, in the leader or the editor's own bindings, that a terminal may
    /// take before the editor sees it. A plugin's default keys are its author's choice, and an
    /// editor that disagrees removes them, so they are left out.
    pub(crate) fn dangerous_chords(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let leader = self.leader.iter().map(|chord| (chord, "the leader".to_string()));
        let own = self.layers.iter().filter(|layer| layer.owner.is_none());
        let bound = own.flat_map(|layer| {
            layer.bindings.iter().flat_map(move |binding| {
                let bound_to = match &binding.invocation {
                    BindingInvocation::Action(invocation) => {
                        format!("`{}` in layer {}", invocation.action().as_str(), layer.id)
                    }
                    BindingInvocation::Inline(_) => {
                        format!("an inline binding in layer {}", layer.id)
                    }
                };
                binding.sequence.0.iter().filter_map(move |token| match token {
                    KeySequenceToken::Chord(chord) => Some((chord, bound_to.clone())),
                    _ => None,
                })
            })
        });
        leader
            .chain(bound)
            .filter_map(|(chord, bound_to)| {
                dangerous_chord_reason(chord)
                    .map(|reason| format!("{chord} for {bound_to}: {reason}"))
            })
            // A binding in several modes is one warning.
            .filter(|warning| seen.insert(warning.clone()))
            .collect()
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

/// A leader that contains the `Leader` key, which [`KeymapRegistry::set_leader`] refuses.
#[derive(Debug, snafu::Snafu)]
#[snafu(display("Could not set the leader to `{leader}`, which contains the Leader key"))]
pub(crate) struct SetLeaderError {
    leader: KeySequence,
}

#[cfg(test)]
mod tests;
