//! Type erasure for plugins: [`RunnablePlugin`] is the trait-object-safe
//! interface the runner holds; [`PluginWrapper<P>`] adapts the concrete typed
//! plugin (`P: Plugin`) into that interface.

use std::any::Any;
use std::any::TypeId;

use ahash::HashMap;

use crate::action::ActionId;
use crate::action::PluginActionOutcome;
use crate::context::ExecutionContext;
use crate::context::KeydoContext;
use crate::plugin::ActionHandlerFn;
use crate::plugin::EventListenerFn;
use crate::plugin::PluginDispatchError;
use crate::plugin::WindowEventListenerFn;

/// A trait-object-safe interface for the engine to hold plugins.
pub trait RunnablePlugin: Send + Sync + 'static {
    /// Returns `TypeId::of::<P>()` for the wrapped plugin type `P`.
    fn type_id(&self) -> TypeId;

    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut dyn KeydoContext,
    ) -> Result<(), PluginDispatchError>;

    /// The same, for a [`WindowEvent`](crate::event::WindowEvent).
    fn handle_window_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut dyn ExecutionContext,
    ) -> Result<(), PluginDispatchError>;

    /// The runner only ever calls this with an action id the wrapper owns.
    fn handle_action(
        &mut self,
        action_id: &ActionId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut dyn ExecutionContext,
    ) -> Result<PluginActionOutcome, PluginDispatchError>;
}

/// Wraps a concrete plugin instance and its listeners/action handlers.
/// Bridges the typed world (`P`) and the type-erased world (`RunnablePlugin`).
pub struct PluginWrapper<P: crate::plugin::Plugin> {
    pub instance: P,
    pub listeners: HashMap<TypeId, Vec<EventListenerFn<P>>>,
    pub window_listeners: HashMap<TypeId, Vec<WindowEventListenerFn<P>>>,
    pub action_handlers: HashMap<ActionId, (std::any::TypeId, ActionHandlerFn<P>)>,
}

impl<P: crate::plugin::Plugin> RunnablePlugin for PluginWrapper<P> {
    fn type_id(&self) -> TypeId {
        TypeId::of::<P>()
    }

    fn handle_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut dyn KeydoContext,
    ) -> Result<(), PluginDispatchError> {
        if let Some(listeners) = self.listeners.get(&event_type) {
            for listener in listeners {
                (listener)(&mut self.instance, payload, ctx)?;
            }
        }
        Ok(())
    }

    fn handle_window_event(
        &mut self,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut dyn ExecutionContext,
    ) -> Result<(), PluginDispatchError> {
        if let Some(listeners) = self.window_listeners.get(&event_type) {
            for listener in listeners {
                (listener)(&mut self.instance, payload, ctx)?;
            }
        }
        Ok(())
    }

    fn handle_action(
        &mut self,
        action_id: &ActionId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut dyn ExecutionContext,
    ) -> Result<PluginActionOutcome, PluginDispatchError> {
        let (_payload_type, handler) = self.action_handlers.get(action_id).unwrap_or_else(|| {
            unreachable!(
                "handle_action called for an action this plugin does not own: {action_id:?}; \
                 this is a KeydoBuilder::build invariant violation"
            )
        });
        (handler)(&mut self.instance, payload, ctx)
    }
}
