use ahash::AHashMap;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use crossterm::event::KeyModifiers;
use std::cmp::Ordering;

use crate::Tendril;
use crate::action::ActionId;
use crate::mode::ModeId;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LayerId(Tendril);

impl LayerId {
    pub fn new(id: impl Into<Tendril>) -> Self {
        Self(id.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl KeyChord {
    pub fn from_key_event(event: KeyEvent) -> Option<Self> {
        match event.kind {
            KeyEventKind::Press | KeyEventKind::Repeat => Some(Self::from(event)),
            KeyEventKind::Release => None,
        }
    }
}

impl From<KeyEvent> for KeyChord {
    fn from(event: KeyEvent) -> Self {
        Self { code: event.code, modifiers: event.modifiers }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySequence(pub Vec<KeyChord>);

impl KeySequence {
    pub fn new(chords: impl Into<Vec<KeyChord>>) -> Self {
        Self(chords.into())
    }
}

#[derive(Debug, Clone)]
pub struct Binding {
    pub mode: ModeId,
    pub sequence: KeySequence,
    pub action: ActionId,
}

#[derive(Debug, Clone)]
pub struct KeymapLayer {
    pub id: LayerId,
    pub priority: i32,
    pub(crate) ordinal: u64,
    pub bindings: Vec<Binding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeymapMatch<'a> {
    NoMatch,
    Prefix,
    Exact { action: &'a ActionId },
    ExactAndPrefix { action: &'a ActionId },
}

#[derive(Default)]
pub struct KeymapRegistry {
    next_ordinal: u64,
    layers: Vec<KeymapLayer>,
}

impl KeymapRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_layer(&mut self, id: LayerId, priority: i32) -> &mut KeymapLayer {
        let ordinal = self.next_ordinal;
        self.next_ordinal = self.next_ordinal.wrapping_add(1);
        self.layers.push(KeymapLayer { id, priority, ordinal, bindings: Vec::new() });
        self.layers.last_mut().expect("just pushed")
    }

    pub fn layers(&self) -> &[KeymapLayer] {
        &self.layers
    }

    pub fn build_trie_for_mode(&self, mode: &ModeId) -> KeymapTrie {
        let mut layers: Vec<&KeymapLayer> = self
            .layers
            .iter()
            .filter(|layer| layer.bindings.iter().any(|b| &b.mode == mode))
            .collect();
        layers.sort_by(|a, b| binding_precedence_cmp(a, b));

        let mut trie = KeymapTrie::default();
        for layer in layers {
            for binding in &layer.bindings {
                if &binding.mode != mode {
                    continue;
                }
                trie.insert(&binding.sequence.0, binding.action.clone());
            }
        }
        trie
    }
}

fn binding_precedence_cmp(a: &KeymapLayer, b: &KeymapLayer) -> Ordering {
    match a.priority.cmp(&b.priority) {
        Ordering::Equal => a.ordinal.cmp(&b.ordinal),
        other => other,
    }
}

#[derive(Default)]
pub struct KeymapTrie {
    root: TrieNode,
}

impl KeymapTrie {
    pub fn insert(&mut self, chords: &[KeyChord], action: ActionId) {
        let mut node = &mut self.root;
        for chord in chords {
            node = node.children.entry(chord.clone()).or_default();
        }
        node.action = Some(action);
    }

    pub fn r#match<'a>(&'a self, prefix: &[KeyChord]) -> KeymapMatch<'a> {
        let mut node = &self.root;
        for chord in prefix {
            let Some(next) = node.children.get(chord) else {
                return KeymapMatch::NoMatch;
            };
            node = next;
        }

        let has_children = !node.children.is_empty();
        match node.action.as_ref() {
            None if has_children => KeymapMatch::Prefix,
            None => KeymapMatch::NoMatch,
            Some(action) if has_children => KeymapMatch::ExactAndPrefix { action },
            Some(action) => KeymapMatch::Exact { action },
        }
    }
}

#[derive(Default)]
struct TrieNode {
    action: Option<ActionId>,
    children: AHashMap<KeyChord, TrieNode>,
}
