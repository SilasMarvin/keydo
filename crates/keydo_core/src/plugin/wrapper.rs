//! Type erasure for plugins: [`RunnablePlugin`] is the trait-object-safe
//! interface the runner holds; [`PluginWrapper<P>`] adapts the concrete typed
//! plugin (`P: Plugin`) into that interface.

use std::any::Any;
use std::any::TypeId;

use ahash::HashMap;

use crate::action::ActionId;
use crate::context::CtxMut;
use crate::context::EventCtx;
use crate::context::Global;
use crate::context::InWindow;
use crate::plugin::EventListenerFn;
use crate::plugin::PluginDispatchError;
use crate::plugin::RequestFn;
use crate::plugin::registrar::PluginHandlers;
use crate::plugin::registrar::PluginRegistrar;
use crate::provider::AnyRequest;

/// A trait-object-safe interface for the engine to hold plugins.
#[doc(hidden)]
pub trait RunnablePlugin: Send + Sync + 'static {
    /// Returns `TypeId::of::<P>()` for the wrapped plugin type `P`.
    fn type_id(&self) -> TypeId;

    /// `ctx` is the event's scope: windowless for a global event, its window for one in a
    /// window.
    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: EventCtx<'_, '_>,
    ) -> Result<(), PluginDispatchError>;

    /// The runner only ever calls this with an action id the wrapper owns.
    fn handle_action(
        &mut self,
        action_id: &ActionId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> Result<(), PluginDispatchError>;

    /// Hands `request` to the handler serving its kind.
    fn handle_request(&mut self, request: AnyRequest, ctx: &mut CtxMut<'_, Global>);
}

/// Wraps a concrete plugin instance and its listeners/action handlers.
/// Bridges the typed world (`P`) and the type-erased world (`RunnablePlugin`).
#[doc(hidden)]
pub struct PluginWrapper<P: crate::plugin::Plugin> {
    pub(crate) instance: P,
    listeners: HashMap<TypeId, Vec<EventListenerFn<P>>>,
    action_handlers: PluginHandlers<P>,
    requests: HashMap<TypeId, RequestFn<P>>,
}

impl<P: crate::plugin::Plugin> PluginWrapper<P> {
    /// `plugin` set up through `registrar`, its inventory actions registered before its setup.
    /// Fails on an entry registered under a name already taken.
    pub fn set_up(mut plugin: P, mut registrar: PluginRegistrar<'_, P>) -> anyhow::Result<Self> {
        registrar.register_linked_actions()?;
        plugin.setup(&mut registrar)?;
        let PluginRegistrar { listeners, action_handlers, requests, error, .. } = registrar;
        if let Some(error) = error {
            return Err(error.into());
        }
        Ok(Self { instance: plugin, listeners, action_handlers, requests })
    }
}

impl<P: crate::plugin::Plugin> RunnablePlugin for PluginWrapper<P> {
    fn type_id(&self) -> TypeId {
        TypeId::of::<P>()
    }

    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        mut ctx: EventCtx<'_, '_>,
    ) -> Result<(), PluginDispatchError> {
        if let Some(listeners) = self.listeners.get(&event_type) {
            for listener in listeners {
                (listener)(&mut self.instance, payload, ctx.reborrow())?;
            }
        }
        Ok(())
    }

    fn handle_action(
        &mut self,
        action_id: &ActionId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> Result<(), PluginDispatchError> {
        let handler = self.action_handlers.get(action_id).unwrap_or_else(|| {
            unreachable!(
                "handle_action called for an action this plugin does not own: {action_id:?}; \
                 this is a KeydoBuilder::build invariant violation"
            )
        });
        (handler)(&mut self.instance, payload, ctx)
    }

    fn handle_request(&mut self, request: AnyRequest, ctx: &mut CtxMut<'_, Global>) {
        if let Some(handler) = self.requests.get(&request.kind) {
            handler(&mut self.instance, request.payload, ctx);
        }
    }
}
