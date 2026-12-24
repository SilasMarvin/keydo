//! Binding what to run, then the keys that run it.

use std::sync::Arc;

use super::Binding;
use super::BindingInvocation;
use super::BindingScope;
use super::KeySequence;
use super::KeymapLayer;
use super::ParamsSource;
use crate::Tendril;
use crate::action::Action;
use crate::action::ActionId;
use crate::action::PluginTarget;
use crate::action::WidgetActionIn;
use crate::action::invocation::ActionInvocation;
use crate::action::registry::WidgetDispatch;
use crate::action::sealed::TargetSealed;
use crate::attachment::Attachment;
use crate::attachment::AttachmentTarget;
use crate::context::CtxMut;
use crate::context::InWindow;
use crate::mode::Mode;

pub struct KeyBindingBuilder<'a, M: BindingScope> {
    pub(super) layer: &'a mut KeymapLayer,
    /// What the keys go after: the prefix of the group they are bound in, or nothing.
    pub(super) prefix: KeySequence,
    pub(super) _marker: std::marker::PhantomData<M>,
}

impl<'a, M: BindingScope> KeyBindingBuilder<'a, M> {
    /// Binds `A` with its default params.
    pub fn action<A>(self) -> UnkeyedBinding<'a>
    where
        A: Action,
        A::Params: Default,
        A::Target: BindsIn<M, A>,
    {
        self.action_with::<A>(A::Params::default())
    }

    /// Binds `A` with `params`.
    pub fn action_with<A>(self, params: impl Into<A::Params>) -> UnkeyedBinding<'a>
    where
        A: Action,
        A::Target: BindsIn<M, A>,
    {
        self.invoking(BindingInvocation::Action(ActionInvocation::new(
            ActionId::of::<A>(),
            ParamsSource::static_value(params.into()),
            Some(WidgetDispatch::Focused),
        )))
    }

    /// Binds code. Give it a [`title`](UnkeyedBinding::title), as it has none of its own.
    pub fn func<F>(self, f: F) -> UnkeyedBinding<'a>
    where
        F: for<'c> Fn(&mut CtxMut<'c, InWindow>) -> anyhow::Result<()> + Send + Sync + 'static,
    {
        self.invoking(BindingInvocation::Inline(Arc::new(f)))
    }

    fn invoking(self, invocation: BindingInvocation) -> UnkeyedBinding<'a> {
        let binding = Binding::new(M::key_scope(), self.prefix, invocation);
        UnkeyedBinding { layer: self.layer, binding }
    }
}

/// What to run, still to be given its keys.
#[must_use = "nothing is bound until `keys`"]
pub struct UnkeyedBinding<'a> {
    layer: &'a mut KeymapLayer,
    /// Its sequence is the prefix of the group it is bound in, until `keys` completes it.
    binding: Binding,
}

impl UnkeyedBinding<'_> {
    /// Calls this binding `title` where bindings are listed, in place of its action's own title.
    pub fn title(mut self, title: impl Into<Tendril>) -> Self {
        self.binding.title = Some(title.into());
        self
    }

    /// Binds it to `sequence`, which goes after the group's prefix when bound in one.
    ///
    /// # Panics
    ///
    /// If a string is not a valid sequence, or is written in full, from `Leader`, in a group whose
    /// prefix starts with it.
    pub fn keys(mut self, sequence: impl Into<KeySequence>) {
        self.binding.sequence = self.binding.sequence.join(&sequence.into());
        self.layer.bindings.push(self.binding);
    }
}

/// An action target whose actions can be bound in scope `M`: a plugin action anywhere, a widget
/// action in a mode it is registered in, an attachment action on its attachment.
pub trait BindsIn<M: BindingScope, A: Action>: TargetSealed {}

impl<M, A, P> BindsIn<M, A> for PluginTarget<P>
where
    M: BindingScope,
    P: crate::plugin::Plugin,
    A: Action<Target = PluginTarget<P>>,
{
}

impl<M, A> BindsIn<M, A> for crate::action::WidgetTarget<M::Widget>
where
    M: Mode + BindingScope,
    A: Action<Target = crate::action::WidgetTarget<M::Widget>> + WidgetActionIn<M>,
{
}

impl<T, A> BindsIn<T, A> for AttachmentTarget<T>
where
    T: Attachment,
    A: Action<Target = AttachmentTarget<T>>,
{
}
