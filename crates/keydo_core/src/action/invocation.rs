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
    #[doc(hidden)]
    pub fn new(action: ActionId, params: ParamsSource, dispatch: Option<WidgetDispatch>) -> Self {
        Self { action, params, dispatch }
    }

    pub fn action(&self) -> ActionId {
        self.action
    }

    pub fn params(&self) -> &ParamsSource {
        &self.params
    }

    #[doc(hidden)]
    pub fn dispatch(&self) -> Option<WidgetDispatch> {
        self.dispatch
    }

    pub(crate) fn set_dispatch(&mut self, dispatch: Option<WidgetDispatch>) {
        self.dispatch = dispatch;
    }
}
