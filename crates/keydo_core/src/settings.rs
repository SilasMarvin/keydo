//! Changing the parts of [`GlobalConfig`] that can change while keydo runs, for the rest of the
//! session: each has a [`SettingAction`], and the runner applies the [`SettingChange`] it makes.

use std::fmt;
use std::sync::Arc;

use crate::action::ActionId;
use crate::action::KeydoAction;
use crate::config::GlobalConfig;

/// An action that changes one part of the config for the session.
pub trait SettingAction: KeydoAction {
    /// Applies `params` to `config`, returning whether that changed it.
    fn apply(params: &Self::Params, config: &mut GlobalConfig) -> bool;
}

/// A setting action and its params, on their way to the runner with
/// [`DispatchBus::configure`](crate::dispatch::DispatchBus::configure).
#[derive(Clone)]
pub struct SettingChange {
    action: ActionId,
    apply: Arc<dyn Fn(&mut GlobalConfig) -> bool + Send + Sync>,
}

impl SettingChange {
    pub fn new<A: SettingAction>(params: impl Into<A::Params>) -> Self {
        let params = params.into();
        Self {
            action: ActionId::new(A::ID),
            apply: Arc::new(move |config| A::apply(&params, config)),
        }
    }

    pub fn action(&self) -> ActionId {
        self.action
    }

    /// Applies the change to `config`, returning whether that changed it.
    pub fn apply(&self, config: &mut GlobalConfig) -> bool {
        (self.apply)(config)
    }
}

impl fmt::Debug for SettingChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SettingChange").field(&self.action).finish()
    }
}
