//! Handler trait ladder: normalizes user-supplied closures of four shapes into
//! a single `call` signature. Used by both event registration and action
//! registration (the trampolines live in `super::registrar`).

use crate::action::KeydoAction;
use crate::action::PluginActionResult;
use crate::context::ExecutionContext;
use crate::context::KeydoContext;
use crate::event::KeydoEvent;
use crate::plugin::PluginResult;

// --- Event handlers ---

// Marker types to disambiguate trait implementations.
pub struct Stateless;
pub struct Stateful;
pub struct StatelessWithContext;
pub struct StatefulWithContext;

/// Defines a handler ladder: normalizes closures of four shapes (stateless / stateful, with or
/// without context) into one `call` signature over a given context.
///
/// There are two of these because the context a handler receives is decided by the event, and
/// `&mut dyn Trait` is invariant in the trait object's lifetime — one ladder generic over the
/// context cannot be written without pinning that lifetime to `'static`.
macro_rules! event_handler_ladder {
    ($handler:ident, $ctx:path) => {
        pub trait $handler<P, E: KeydoEvent, M>: Send + Sync {
            fn call(
                &self,
                plugin: &mut P,
                payload: &E::Payload,
                ctx: &mut dyn $ctx,
            ) -> PluginResult;
        }

        impl<P, E, F> $handler<P, E, Stateless> for F
        where
            E: KeydoEvent,
            F: Fn(&E::Payload) -> PluginResult + Send + Sync,
        {
            fn call(
                &self,
                _plugin: &mut P,
                payload: &E::Payload,
                _ctx: &mut dyn $ctx,
            ) -> PluginResult {
                (self)(payload)
            }
        }

        impl<P, E, F> $handler<P, E, Stateful> for F
        where
            E: KeydoEvent,
            F: Fn(&mut P, &E::Payload) -> PluginResult + Send + Sync,
        {
            fn call(
                &self,
                plugin: &mut P,
                payload: &E::Payload,
                _ctx: &mut dyn $ctx,
            ) -> PluginResult {
                (self)(plugin, payload)
            }
        }

        impl<P, E, F> $handler<P, E, StatelessWithContext> for F
        where
            E: KeydoEvent,
            F: Fn(&E::Payload, &mut dyn $ctx) -> PluginResult + Send + Sync,
        {
            fn call(
                &self,
                _plugin: &mut P,
                payload: &E::Payload,
                ctx: &mut dyn $ctx,
            ) -> PluginResult {
                (self)(payload, ctx)
            }
        }

        impl<P, E, F> $handler<P, E, StatefulWithContext> for F
        where
            E: KeydoEvent,
            F: Fn(&mut P, &E::Payload, &mut dyn $ctx) -> PluginResult + Send + Sync,
        {
            fn call(
                &self,
                plugin: &mut P,
                payload: &E::Payload,
                ctx: &mut dyn $ctx,
            ) -> PluginResult {
                (self)(plugin, payload, ctx)
            }
        }
    };
}

// For events that are not about a window: no window in the context.
event_handler_ladder!(EventHandler, KeydoContext);
// For window events: the full context, window included.
event_handler_ladder!(WindowEventHandler, ExecutionContext);

// --- Action handlers ---

/// Normalizes plugin-action handler closures of four shapes into a single
/// `call` signature.
pub trait ActionHandler<P, A: KeydoAction, M>: Send + Sync {
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult;
}

pub struct StatelessAction;
pub struct StatefulAction;
pub struct StatelessActionWithContext;
pub struct StatefulActionWithContext;

impl<P, A, F> ActionHandler<P, A, StatelessAction> for F
where
    A: KeydoAction,
    F: Fn(&A::Params) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        _ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        (self)(payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulAction> for F
where
    A: KeydoAction,
    F: Fn(&mut P, &A::Params) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        _ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        (self)(plugin, payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatelessActionWithContext> for F
where
    A: KeydoAction,
    F: Fn(&A::Params, &mut dyn ExecutionContext) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        (self)(payload, ctx)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulActionWithContext> for F
where
    A: KeydoAction,
    F: Fn(&mut P, &A::Params, &mut dyn ExecutionContext) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        (self)(plugin, payload, ctx)
    }
}
