//! Handler trait ladder: normalizes user-supplied closures of four shapes into
//! a single `call` signature. Used by both event registration and action
//! registration (the trampolines live in `super::registrar`).

use crate::action::Action;
use crate::context::CtxMut;
use crate::context::InWindow;
use crate::event::Event;

// --- Event handlers ---

// Marker types to disambiguate trait implementations.
pub struct Stateless;
pub struct Stateful;
pub struct StatelessWithContext;
pub struct StatefulWithContext;

/// Normalizes handler closures of four shapes into one `call` signature.
pub trait EventHandler<P, E: Event, M>: Send + Sync {
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut CtxMut<'_, E::Scope>,
    ) -> anyhow::Result<()>;
}

impl<P, E, F> EventHandler<P, E, Stateless> for F
where
    E: Event,
    F: Fn(&E::Payload) -> anyhow::Result<()> + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &E::Payload,
        _ctx: &mut CtxMut<'_, E::Scope>,
    ) -> anyhow::Result<()> {
        (self)(payload)
    }
}

impl<P, E, F> EventHandler<P, E, Stateful> for F
where
    E: Event,
    F: Fn(&mut P, &E::Payload) -> anyhow::Result<()> + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        _ctx: &mut CtxMut<'_, E::Scope>,
    ) -> anyhow::Result<()> {
        (self)(plugin, payload)
    }
}

impl<P, E, F> EventHandler<P, E, StatelessWithContext> for F
where
    E: Event,
    F: Fn(&E::Payload, &mut CtxMut<'_, E::Scope>) -> anyhow::Result<()> + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut CtxMut<'_, E::Scope>,
    ) -> anyhow::Result<()> {
        (self)(payload, ctx)
    }
}

impl<P, E, F> EventHandler<P, E, StatefulWithContext> for F
where
    E: Event,
    F: Fn(&mut P, &E::Payload, &mut CtxMut<'_, E::Scope>) -> anyhow::Result<()> + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &E::Payload,
        ctx: &mut CtxMut<'_, E::Scope>,
    ) -> anyhow::Result<()> {
        (self)(plugin, payload, ctx)
    }
}

// --- Action handlers ---

/// Normalizes plugin-action handler closures of four shapes into a single
/// `call` signature.
pub trait ActionHandler<P, A: Action, M>: Send + Sync {
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()>;
}

pub struct StatelessAction;
pub struct StatefulAction;
pub struct StatelessActionWithContext;
pub struct StatefulActionWithContext;

impl<P, A, F> ActionHandler<P, A, StatelessAction> for F
where
    A: Action,
    F: Fn(&A::Params) -> anyhow::Result<()> + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        _ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        (self)(payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulAction> for F
where
    A: Action,
    F: Fn(&mut P, &A::Params) -> anyhow::Result<()> + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        _ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        (self)(plugin, payload)
    }
}

impl<P, A, F> ActionHandler<P, A, StatelessActionWithContext> for F
where
    A: Action,
    F: Fn(&A::Params, &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> + Send + Sync,
{
    fn call(
        &self,
        _plugin: &mut P,
        payload: &A::Params,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        (self)(payload, ctx)
    }
}

impl<P, A, F> ActionHandler<P, A, StatefulActionWithContext> for F
where
    A: Action,
    F: Fn(&mut P, &A::Params, &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> + Send + Sync,
{
    fn call(
        &self,
        plugin: &mut P,
        payload: &A::Params,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        (self)(plugin, payload, ctx)
    }
}
