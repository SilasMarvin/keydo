//! Handler trait ladder: normalizes user-supplied closures of four shapes into
//! a single `call` signature. Used by both event registration and action
//! registration (the trampolines live in `super::registrar`).

use crate::action::KeydoAction;
use crate::action::PluginActionResult;
use crate::context::CtxMut;
use crate::context::InWindow;
use crate::event::KeydoEvent;
use crate::plugin::PluginResult;

// --- Event handlers ---

// Marker types to disambiguate trait implementations.
pub struct Stateless;
pub struct Stateful;
pub struct StatelessWithContext;
pub struct StatefulWithContext;

/// Normalizes handler closures of four shapes into one `call` signature.
pub trait EventHandler<P, E: KeydoEvent, M>: Send + Sync {
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut CtxMut<'_, E::Scope>,
    ) -> PluginResult;
}

impl<P, E, F> EventHandler<P, E, Stateless> for F
where
    E: KeydoEvent,
    F: Fn(&E::Payload) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &E::Payload,
        _ctx: &mut CtxMut<'_, E::Scope>,
    ) -> PluginResult {
        (self)(payload)
    }
}

impl<P, E, F> EventHandler<P, E, Stateful> for F
where
    E: KeydoEvent,
    F: Fn(&mut P, &E::Payload) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        _ctx: &mut CtxMut<'_, E::Scope>,
    ) -> PluginResult {
        (self)(plugin, payload)
    }
}

impl<P, E, F> EventHandler<P, E, StatelessWithContext> for F
where
    E: KeydoEvent,
    F: Fn(&E::Payload, &mut CtxMut<'_, E::Scope>) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut CtxMut<'_, E::Scope>,
    ) -> PluginResult {
        (self)(payload, ctx)
    }
}

impl<P, E, F> EventHandler<P, E, StatefulWithContext> for F
where
    E: KeydoEvent,
    F: Fn(&mut P, &E::Payload, &mut CtxMut<'_, E::Scope>) -> PluginResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut CtxMut<'_, E::Scope>,
    ) -> PluginResult {
        (self)(plugin, payload, ctx)
    }
}

// --- Action handlers ---

/// Normalizes plugin-action handler closures of four shapes into a single
/// `call` signature.
pub trait ActionHandler<P, A: KeydoAction, M>: Send + Sync {
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut CtxMut<'_, InWindow>,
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
        _ctx: &mut CtxMut<'_, InWindow>,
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
        _ctx: &mut CtxMut<'_, InWindow>,
    ) -> PluginActionResult {
        (self)(plugin, payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatelessActionWithContext> for F
where
    A: KeydoAction,
    F: Fn(&A::Params, &mut CtxMut<'_, InWindow>) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> PluginActionResult {
        (self)(payload, ctx)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulActionWithContext> for F
where
    A: KeydoAction,
    F: Fn(&mut P, &A::Params, &mut CtxMut<'_, InWindow>) -> PluginActionResult + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> PluginActionResult {
        (self)(plugin, payload, ctx)
    }
}
