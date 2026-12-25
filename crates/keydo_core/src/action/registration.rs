//! What [`register_action!`](crate::register_action) expands to: one [`Registration`] per action,
//! collected at link time and run when the editor is built.

use std::any::Any;
use std::any::TypeId;

use crate::action::Action;
use crate::action::PluginTarget;
use crate::action::WidgetActionIn;
use crate::action::WidgetActionOutcome;
use crate::action::WidgetTargetOf;
use crate::action::registry::ActionRegistryBuilder;
use crate::attachment::Attachment;
use crate::attachment::AttachmentFlow;
use crate::attachment::AttachmentTarget;
use crate::context::CtxMut;
use crate::context::InWindow;
use crate::context::Of;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::plugin::Plugin;
use crate::plugin::registrar::PluginHandlers;

type RegisterFn = fn(&mut ActionRegistryBuilder, &mut dyn Any) -> anyhow::Result<()>;

/// One action's registration. A plugin action's runs with its plugin's handler table as the
/// `dyn Any`; every other's, once, with nothing.
pub struct Registration {
    plugin: Option<fn() -> TypeId>,
    register: RegisterFn,
}

inventory::collect!(Registration);

impl Registration {
    /// An action whose target is a plugin or an attachment.
    pub const fn direct<T: DirectTarget>(register: RegisterFn) -> Self {
        Registration { plugin: T::PLUGIN, register }
    }

    /// A widget action.
    pub const fn widget(register: RegisterFn) -> Self {
        Registration { plugin: None, register }
    }
}

/// Registers every widget and attachment action linked in.
pub(crate) fn register_linked(actions: &mut ActionRegistryBuilder) -> anyhow::Result<()> {
    for registration in inventory::iter::<Registration> {
        if registration.plugin.is_none() {
            (registration.register)(actions, &mut ())?;
        }
    }
    Ok(())
}

/// Registers every action of `P` linked in, its handlers into `handlers`.
pub(crate) fn register_plugin<P: Plugin>(
    actions: &mut ActionRegistryBuilder,
    handlers: &mut PluginHandlers<P>,
) -> anyhow::Result<()> {
    for registration in inventory::iter::<Registration> {
        if registration.plugin.is_some_and(|plugin| plugin() == TypeId::of::<P>()) {
            (registration.register)(actions, handlers)?;
        }
    }
    Ok(())
}

/// A target registered without a mode: a plugin or an attachment. A widget action is not one,
/// so `register_action!(A, handler)` for one does not compile.
pub trait DirectTarget: Sized + sealed::Sealed {
    /// The plugin an action of this target belongs to, if it belongs to one.
    const PLUGIN: Option<fn() -> TypeId>;

    /// The handler an action of this target is registered with.
    type Handler<Params: 'static>;

    /// Registers `A` with `handler`, and its plugin's handler table `handlers` when it has one.
    fn register<A: Action<Target = Self>>(
        actions: &mut ActionRegistryBuilder,
        handlers: &mut dyn Any,
        handler: Self::Handler<A::Params>,
    ) -> anyhow::Result<()>;
}

impl<P: Plugin> DirectTarget for PluginTarget<P> {
    const PLUGIN: Option<fn() -> TypeId> = Some(TypeId::of::<P>);

    type Handler<Params: 'static> =
        fn(&mut P, &Params, &mut CtxMut<'_, InWindow>) -> anyhow::Result<()>;

    fn register<A: Action<Target = Self>>(
        actions: &mut ActionRegistryBuilder,
        handlers: &mut dyn Any,
        handler: Self::Handler<A::Params>,
    ) -> anyhow::Result<()> {
        let handlers = handlers
            .downcast_mut::<PluginHandlers<P>>()
            .ok_or_else(|| anyhow::anyhow!("{} registered outside its plugin", A::ID))?;
        actions.register_plugin_action::<A>()?;
        handlers.insert::<A>(handler)?;
        Ok(())
    }
}

impl<T: Attachment> DirectTarget for AttachmentTarget<T> {
    const PLUGIN: Option<fn() -> TypeId> = None;

    type Handler<Params: 'static> = fn(
        &mut T,
        &mut T::Widget,
        &Params,
        &mut CtxMut<'_, Of<T::Widget>>,
    ) -> anyhow::Result<AttachmentFlow>;

    fn register<A: Action<Target = Self>>(
        actions: &mut ActionRegistryBuilder,
        _: &mut dyn Any,
        handler: Self::Handler<A::Params>,
    ) -> anyhow::Result<()> {
        actions.register_attachment_action::<A>(handler)?;
        Ok(())
    }
}

mod sealed {
    pub trait Sealed {}

    impl<P: crate::plugin::Plugin> Sealed for crate::action::PluginTarget<P> {}

    impl<T: crate::attachment::Attachment> Sealed for crate::attachment::AttachmentTarget<T> {}
}

/// The widget an action of a widget target runs on.
pub type WidgetOf<A> = <<A as Action>::Target as WidgetTargetOf>::Widget;

/// The handler a widget action is registered with.
pub type WidgetHandler<A> = fn(
    &mut WidgetOf<A>,
    &<A as Action>::Params,
    &mut CtxMut<'_, Of<WidgetOf<A>>>,
) -> anyhow::Result<WidgetActionOutcome<WidgetOf<A>>>;

/// Registers a plugin or attachment action.
pub fn register<A>(
    actions: &mut ActionRegistryBuilder,
    handlers: &mut dyn Any,
    handler: <A::Target as DirectTarget>::Handler<A::Params>,
) -> anyhow::Result<()>
where
    A: Action,
    A::Target: DirectTarget,
{
    <A::Target as DirectTarget>::register::<A>(actions, handlers, handler)
}

/// Registers a widget action for mode `M`.
pub fn register_in<A, M>(
    actions: &mut ActionRegistryBuilder,
    handler: WidgetHandler<A>,
) -> anyhow::Result<()>
where
    A: WidgetActionIn<M>,
    A::Target: WidgetTargetOf,
    M: Mode<Widget = WidgetOf<A>>,
{
    actions.register_widget_action::<A>(Some(ModeId::of::<M>()), handler)?;
    Ok(())
}

/// Registers a widget action for every mode of its widget.
pub fn register_any_mode<A>(
    actions: &mut ActionRegistryBuilder,
    handler: WidgetHandler<A>,
) -> anyhow::Result<()>
where
    A: Action,
    A::Target: WidgetTargetOf,
{
    actions.register_widget_action::<A>(None, handler)?;
    Ok(())
}
