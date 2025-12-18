use crate::action::ActionDispatch;
use crate::action::ActionId;

/// A concrete request to run an action with parameters and a dispatch strategy.
#[derive(Debug, Clone)]
pub struct ActionInvocation {
    pub action: ActionId,
    pub params: crate::keymap::ParamsSource,
    pub dispatch: ActionDispatch,
}
