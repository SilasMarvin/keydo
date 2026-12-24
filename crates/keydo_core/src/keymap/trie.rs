//! The bindings live in one scope, by their keys.

use ahash::AHashMap;

use super::Binding;
use super::BindingInvocation;
use super::KeyChord;
use super::continuation;
use super::continuation::ContinuedGroup;
use super::continuation::KeyContinuation;
use super::continuation::KeyContinuations;
use crate::Tendril;
use crate::action::registry::ActionRegistry;
use crate::action::registry::WidgetDispatch;

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum KeymapMatch<'a> {
    NoMatch,
    Prefix,
    Exact { invocation: &'a BindingInvocation },
    ExactAndPrefix { invocation: &'a BindingInvocation },
}

#[derive(Default)]
struct TrieNode {
    binding: Option<Binding>,
    /// The title of the group of keys below. Kept only while there are some.
    title: Option<Tendril>,
    children: AHashMap<KeyChord, TrieNode>,
}

#[derive(Default)]
pub struct KeymapTrie {
    root: TrieNode,
}

impl KeymapTrie {
    /// Binds `chords`, which are the binding's sequence with the leader's own keys in place of
    /// `Leader`.
    pub(crate) fn insert(&mut self, chords: &[KeyChord], binding: Binding) {
        let mut node = &mut self.root;
        for chord in chords {
            node = node.children.entry(chord.clone()).or_default();
        }
        node.binding = Some(binding);
    }

    /// Titles the group under `prefix`. Does nothing when no key is bound there, so that a title
    /// never makes a key wait for another.
    pub(super) fn set_title(&mut self, prefix: &[KeyChord], title: &Tendril) {
        let mut node = &mut self.root;
        for chord in prefix {
            let Some(next) = node.children.get_mut(chord) else { return };
            node = next;
        }
        if !node.children.is_empty() {
            node.title = Some(title.clone());
        }
    }

    /// Lays `top` over this trie: its bindings win, and its leaves cut off longer sequences
    /// through them.
    pub(crate) fn merge_over(&mut self, top: KeymapTrie) {
        fn merge(base: &mut TrieNode, top: TrieNode) {
            if let Some(binding) = top.binding {
                base.binding = Some(binding);
                if top.children.is_empty() {
                    base.children.clear();
                    base.title = None;
                }
            }
            if top.title.is_some() {
                base.title = top.title;
            }
            for (chord, child) in top.children {
                merge(base.children.entry(chord).or_default(), child);
            }
        }
        merge(&mut self.root, top.root);
    }

    /// Retargets every focused-widget action bound here at `target`. Inline bindings are
    /// left alone.
    pub(crate) fn pin_to(&mut self, target: WidgetDispatch) {
        let mut stack = vec![&mut self.root];
        while let Some(node) = stack.pop() {
            if let Some(Binding { invocation: BindingInvocation::Action(invocation), .. }) =
                &mut node.binding
                && matches!(invocation.dispatch(), Some(WidgetDispatch::Focused))
            {
                invocation.set_dispatch(Some(target));
            }
            stack.extend(node.children.values_mut());
        }
    }

    pub fn flatten(&self) -> Vec<(Vec<KeyChord>, Binding)> {
        let mut flat = vec![];
        let mut stack: Vec<(Vec<KeyChord>, &TrieNode)> = vec![(vec![], &self.root)];

        while let Some((prefix, item)) = stack.pop() {
            if let Some(binding) = &item.binding {
                flat.push((prefix.clone(), binding.clone()));
            }
            for (chord, node) in &item.children {
                stack.push((prefix.clone().into_iter().chain([chord.clone()]).collect(), node));
            }
        }

        flat
    }

    pub fn match_keys<'a>(&'a self, prefix: &[KeyChord]) -> KeymapMatch<'a> {
        let Some(node) = self.node(prefix) else { return KeymapMatch::NoMatch };

        let has_children = !node.children.is_empty();
        match node.binding.as_ref().map(|binding| &binding.invocation) {
            None if has_children => KeymapMatch::Prefix,
            None => KeymapMatch::NoMatch,
            Some(invocation) if has_children => KeymapMatch::ExactAndPrefix { invocation },
            Some(invocation) => KeymapMatch::Exact { invocation },
        }
    }

    /// The keys that can follow `prefix`, or `None` when none can.
    pub fn continuations(
        &self,
        prefix: &[KeyChord],
        actions: &ActionRegistry,
    ) -> Option<KeyContinuations> {
        let node = self.node(prefix)?;
        if node.children.is_empty() {
            return None;
        }
        let mut keys: Vec<KeyContinuation> = node
            .children
            .iter()
            .map(|(chord, child)| KeyContinuation {
                chord: chord.clone(),
                title: child.binding.as_ref().map(|binding| binding.title_in(actions).into()),
                group: (!child.children.is_empty()).then(|| ContinuedGroup {
                    title: child.title.clone(),
                    key_count: child.children.len(),
                }),
            })
            .collect();
        keys.sort_by_cached_key(|key| continuation::sort_key(&key.chord));
        let title = node.title.clone();
        Some(KeyContinuations { typed: prefix.to_vec(), title, keys, other: None })
    }

    fn node(&self, prefix: &[KeyChord]) -> Option<&TrieNode> {
        prefix.iter().try_fold(&self.root, |node, chord| node.children.get(chord))
    }
}

#[cfg(test)]
mod tests;
