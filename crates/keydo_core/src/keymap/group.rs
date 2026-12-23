//! Groups of bindings: the keys that share a prefix, such as `Leader g` for git.

use std::marker::PhantomData;

use super::BindingScope;
use super::BindsIn;
use super::KeyBindingBuilder;
use super::KeyScope;
use super::KeySequence;
use super::KeymapLayer;
use super::UnkeyedBinding;
use crate::Tendril;
use crate::action::Action;
use crate::context::CtxMut;
use crate::context::InWindow;

/// The title one layer gives the bindings under a prefix.
#[derive(Debug, Clone)]
pub(super) struct KeyGroup {
    pub(super) scope: KeyScope,
    pub(super) prefix: KeySequence,
    pub(super) title: Tendril,
}

/// Titles a group and binds keys in it, each written without the group's prefix.
pub struct KeyGroupBuilder<'a, M: BindingScope> {
    layer: &'a mut KeymapLayer,
    prefix: KeySequence,
    _marker: PhantomData<M>,
}

impl<'a, M: BindingScope> KeyGroupBuilder<'a, M> {
    pub(super) fn new(layer: &'a mut KeymapLayer, prefix: KeySequence) -> Self {
        Self { layer, prefix, _marker: PhantomData }
    }

    /// Calls the group `title` where its keys are listed. A title binds nothing, and a group with
    /// no keys never shows it.
    pub fn title(self, title: impl Into<Tendril>) -> Self {
        self.layer.groups.push(KeyGroup {
            scope: M::key_scope(),
            prefix: self.prefix.clone(),
            title: title.into(),
        });
        self
    }

    /// Binds `A` with its default params.
    pub fn action<A>(&mut self) -> UnkeyedBinding<'_>
    where
        A: Action,
        A::Params: Default,
        A::Target: BindsIn<M, A>,
    {
        self.bind().action::<A>()
    }

    /// Binds `A` with `params`.
    pub fn action_with<A>(&mut self, params: impl Into<A::Params>) -> UnkeyedBinding<'_>
    where
        A: Action,
        A::Target: BindsIn<M, A>,
    {
        self.bind().action_with::<A>(params)
    }

    /// Binds code. Give it a [`title`](UnkeyedBinding::title), as it has none of its own.
    pub fn func<F>(&mut self, f: F) -> UnkeyedBinding<'_>
    where
        F: for<'c> Fn(&mut CtxMut<'c, InWindow>) -> anyhow::Result<()> + Send + Sync + 'static,
    {
        self.bind().func(f)
    }

    /// The group under `prefix` in this one.
    ///
    /// # Panics
    ///
    /// As [`UnkeyedBinding::keys`] does.
    #[must_use]
    pub fn group(&mut self, prefix: impl Into<KeySequence>) -> KeyGroupBuilder<'_, M> {
        KeyGroupBuilder::new(self.layer, self.prefix.join(&prefix.into()))
    }

    fn bind(&mut self) -> KeyBindingBuilder<'_, M> {
        KeyBindingBuilder { layer: self.layer, prefix: self.prefix.clone(), _marker: PhantomData }
    }
}

#[cfg(test)]
mod tests;
