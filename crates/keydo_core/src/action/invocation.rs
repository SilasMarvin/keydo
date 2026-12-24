use std::sync::Arc;

use crate::action::Action;
use crate::action::ActionId;
use crate::action::registry::WidgetDispatch;
use crate::keymap::ParamsSource;

/// A resolved request to run an action: its id, its params, and the widget it targets.
#[derive(Debug, Clone)]
pub struct ActionInvocation {
    action: ActionId,
    params: ParamsSource,
    dispatch: Option<WidgetDispatch>,
}

impl ActionInvocation {
    pub(crate) fn new(
        action: ActionId,
        params: ParamsSource,
        dispatch: Option<WidgetDispatch>,
    ) -> Self {
        Self { action, params, dispatch }
    }

    /// `A` with `params`, aimed where its registration says.
    pub fn of<A: Action>(params: impl Into<A::Params>) -> Self {
        Self::new(ActionId::of::<A>(), ParamsSource::static_value(params.into()), None)
    }

    pub fn action(&self) -> ActionId {
        self.action
    }

    pub fn params(&self) -> &ParamsSource {
        &self.params
    }

    /// Its params, when this runs `A`.
    pub fn params_of<A: Action>(&self) -> Option<Arc<A::Params>> {
        if self.action != ActionId::of::<A>() {
            return None;
        }
        self.params.evaluate().downcast().ok()
    }

    pub(crate) fn dispatch(&self) -> Option<WidgetDispatch> {
        self.dispatch
    }

    pub(crate) fn set_dispatch(&mut self, dispatch: Option<WidgetDispatch>) {
        self.dispatch = dispatch;
    }
}
