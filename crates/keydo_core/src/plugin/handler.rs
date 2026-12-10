//! Normalizes plugin-action handlers of four shapes into one `call` signature.

use crate::action::Action;
use crate::context::CtxMut;
use crate::context::InWindow;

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
