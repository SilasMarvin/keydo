//! Named groups of bindings: the keys that share a prefix, such as `Leader g` for git.

use std::marker::PhantomData;

use super::BindingScope;
use super::BindsIn;
use super::KeyBindingActionBuilder;
use super::KeyBindingBuilder;
use super::KeyBindingFnBuilder;
use super::KeyScope;
use super::KeySequence;
use super::KeymapLayer;
use crate::Tendril;
use crate::action::Action;
use crate::context::CtxMut;
use crate::context::InWindow;

/// The name one layer gives the bindings under a prefix.
///
/// A group is its scope and prefix, so every binding under the prefix is in it, whichever layer
/// made the binding and whether or not it was made through [`KeymapLayer::group`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct KeyGroup {
    pub scope: KeyScope,
    pub prefix: KeySequence,
    pub title: Tendril,
}

/// Binds keys inside a group, each written without the group's prefix.
pub struct KeyGroupBuilder<'a, M: BindingScope> {
    layer: &'a mut KeymapLayer,
    prefix: KeySequence,
    _marker: PhantomData<M>,
}

impl<'a, M: BindingScope> KeyGroupBuilder<'a, M> {
    pub(super) fn new(layer: &'a mut KeymapLayer, prefix: KeySequence) -> Self {
        Self { layer, prefix, _marker: PhantomData }
    }

    /// Binds `A` with its default params.
    pub fn action<A>(&mut self) -> KeyBindingActionBuilder<'_, M, A>
    where
        A: Action,
        A::Params: Default,
        A::Target: BindsIn<M, A>,
    {
        self.bind().action::<A>()
    }

    /// Binds `A` with `params`.
    pub fn action_with<A>(
        &mut self,
        params: impl Into<A::Params>,
    ) -> KeyBindingActionBuilder<'_, M, A>
    where
        A: Action,
        A::Target: BindsIn<M, A>,
    {
        self.bind().action_with::<A>(params)
    }

    pub fn func<F>(&mut self, f: F) -> KeyBindingFnBuilder<'_, M>
    where
        F: for<'c> Fn(&mut CtxMut<'c, InWindow>) -> anyhow::Result<()> + Send + Sync + 'static,
    {
        self.bind().func(f)
    }

    /// A group inside this one.
    pub fn group(
        &mut self,
        prefix: impl Into<KeySequence>,
        title: impl Into<Tendril>,
        bind: impl FnOnce(&mut KeyGroupBuilder<'_, M>),
    ) -> &mut Self {
        self.layer.group::<M>(self.prefix.join(&prefix.into()), title, bind);
        self
    }

    fn bind(&mut self) -> KeyBindingBuilder<'_, M> {
        KeyBindingBuilder { layer: self.layer, prefix: self.prefix.clone(), _marker: PhantomData }
    }
}
