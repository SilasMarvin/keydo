//! A layer of bindings, which a plugin or a user fills and edits.

use std::any::TypeId;

use snafu::Snafu;

use super::Binding;
use super::BindingScope;
use super::KeyBindingBuilder;
use super::KeySequence;
use super::group::KeyGroup;
use super::group::KeyGroupBuilder;
use crate::Tendril;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LayerId(Tendril);

impl LayerId {
    pub fn new(id: impl Into<Tendril>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Display for LayerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone)]
pub struct KeymapLayer {
    pub(crate) id: LayerId,
    pub(crate) priority: i32,
    pub(crate) ordinal: u64,
    pub(crate) bindings: Vec<Binding>,
    pub(super) groups: Vec<KeyGroup>,
    /// The plugin whose default keys these are.
    pub(super) owner: Option<TypeId>,
}

impl KeymapLayer {
    pub fn id(&self) -> &LayerId {
        &self.id
    }

    pub fn priority(&self) -> i32 {
        self.priority
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    #[cfg(test)]
    pub(crate) fn push_binding(&mut self, binding: Binding) {
        self.bindings.push(binding);
    }

    /// Binds keys in `M`, written in full.
    pub fn bind<M: BindingScope>(&mut self) -> KeyBindingBuilder<'_, M> {
        KeyBindingBuilder {
            layer: self,
            prefix: KeySequence(Vec::new()),
            _marker: std::marker::PhantomData,
        }
    }

    /// The group of keys under `prefix` in `M`, to title it or bind keys in it.
    ///
    /// Groups are open: a binding under the prefix is in the group whichever layer makes it, and
    /// whether it is made here or in full with [`bind`](Self::bind). Where layers give a group
    /// different titles, the precedence of bindings decides.
    ///
    /// ```
    /// # use keydo_core::keymap::BindingScope;
    /// # use keydo_core::keymap::KeymapLayer;
    /// # fn bind<Normal: BindingScope>(layer: &mut KeymapLayer) {
    /// let mut git = layer.group::<Normal>("Leader g").title("Git");
    /// git.func(|_ctx| Ok(())).title("Fetch").keys("f"); // `Leader g f`
    ///
    /// let mut main = git.group("m").title("Against main");
    /// main.func(|_ctx| Ok(())).title("Log").keys("l"); // `Leader g m l`
    ///
    /// # }
    /// ```
    #[must_use]
    pub fn group<M: BindingScope>(
        &mut self,
        prefix: impl Into<KeySequence>,
    ) -> KeyGroupBuilder<'_, M> {
        KeyGroupBuilder::new(self, prefix.into())
    }

    /// Removes this layer's binding of `sequence` in `M`. Other layers keep theirs.
    ///
    /// Write the keys as the layer does: `Leader f` does not match `Space f`, even when the leader
    /// is `Space`.
    pub fn unbind<M: BindingScope>(
        &mut self,
        sequence: impl Into<KeySequence>,
    ) -> Result<&mut Self, KeymapEditError> {
        let scope = M::key_scope();
        let keys = sequence.into();
        let before = self.bindings.len();
        self.bindings.retain(|binding| binding.scope != scope || binding.sequence != keys);
        if self.bindings.len() == before {
            return NotBoundSnafu { layer: self.id.clone(), keys, scope: scope.title() }.fail();
        }
        Ok(self)
    }

    /// Removes this layer's bindings under `prefix` in `M`, and its titles for the groups there.
    /// Other layers keep theirs, and a binding of `prefix` itself stays.
    ///
    /// Write the prefix as the layer does, as for [`unbind`](Self::unbind).
    pub fn unbind_group<M: BindingScope>(
        &mut self,
        prefix: impl Into<KeySequence>,
    ) -> Result<&mut Self, KeymapEditError> {
        let scope = M::key_scope();
        let prefix = prefix.into();
        let under = |keys: &KeySequence| keys.0.starts_with(&prefix.0);
        let before = self.bindings.len() + self.groups.len();
        self.bindings.retain(|Binding { scope: bound, sequence, .. }| {
            *bound != scope || *sequence == prefix || !under(sequence)
        });
        self.groups.retain(|group| group.scope != scope || !under(&group.prefix));
        if self.bindings.len() + self.groups.len() == before {
            return EmptyGroupSnafu { layer: self.id.clone(), prefix, scope: scope.title() }.fail();
        }
        Ok(self)
    }

    /// Removes every binding and group title this layer has in `M`, if any.
    pub fn clear<M: BindingScope>(&mut self) -> &mut Self {
        let scope = M::key_scope();
        self.bindings.retain(|binding| binding.scope != scope);
        self.groups.retain(|group| group.scope != scope);
        self
    }

    /// Removes every binding and group title in this layer, in every mode.
    ///
    /// For a plugin with its own widget, that includes the keys that accept and close it. To free
    /// only the editor's keys, use [`clear`](Self::clear).
    pub fn clear_all(&mut self) -> &mut Self {
        self.bindings.clear();
        self.groups.clear();
        self
    }
}

/// An edit to a keymap layer named a binding that is not there.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum KeymapEditError {
    #[snafu(display("Keymap layer '{layer}' does not bind '{keys}' in {scope}"))]
    #[non_exhaustive]
    NotBound { layer: LayerId, keys: KeySequence, scope: &'static str },

    #[snafu(display("Keymap layer '{layer}' binds nothing under '{prefix}' in {scope}"))]
    #[non_exhaustive]
    EmptyGroup { layer: LayerId, prefix: KeySequence, scope: &'static str },
}

#[cfg(test)]
mod tests;
