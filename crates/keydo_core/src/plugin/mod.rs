pub mod dispatcher;
pub mod registrar;
pub mod requires;
pub mod wrapper;

/// Dependencies whose types appear in keydo's API, so a plugin uses keydo's copy.
pub mod deps {
    pub use ratatui;
}

use std::any::Any;
use std::any::TypeId;

use snafu::Location;
use snafu::Snafu;

use crate::action::ActionId;
use crate::action::registry::ActionRegistryError;
use crate::context::CtxMut;
use crate::context::EventCtx;
use crate::context::Global;
use crate::context::InWindow;

// Type aliases for complex callback types used in plugin event/action handlers
pub type EventListenerFn<P> = Box<
    dyn Fn(&mut P, &(dyn Any + Send + Sync), EventCtx<'_, '_>) -> Result<(), PluginDispatchError>
        + Send
        + Sync,
>;

pub type ActionHandlerFn<P> = Box<
    dyn Fn(
            &mut P,
            &(dyn Any + Send + Sync),
            &mut CtxMut<'_, InWindow>,
        ) -> Result<(), PluginDispatchError>
        + Send
        + Sync,
>;

pub(crate) type RequestFn<P> =
    Box<dyn Fn(&mut P, Box<dyn Any + Send>, &mut CtxMut<'_, Global>) + Send + Sync>;

/// Reasons a `PluginWrapper` might fail to set up or dispatch.
#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum PluginDispatchError {
    #[snafu(display("Failed to register plugin action"))]
    #[non_exhaustive]
    ActionRegistry {
        #[snafu(implicit)]
        location: Location,
        source: ActionRegistryError,
    },

    #[snafu(display("Duplicate action handler for {action_id:?}"))]
    #[non_exhaustive]
    DuplicateActionHandler {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },

    #[snafu(display(
        "Action payload type mismatch for {action_id:?}: expected {expected:?}, got {actual:?}"
    ))]
    #[non_exhaustive]
    ActionPayloadMismatch {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        expected: TypeId,
        actual: TypeId,
    },

    #[snafu(display("Plugin event handler failed for event {event_type:?}"))]
    #[non_exhaustive]
    EventHandlerFailed {
        #[snafu(implicit)]
        location: Location,
        event_type: TypeId,
        source: anyhow::Error,
    },

    #[snafu(display("Plugin action handler failed for action {action_id:?}"))]
    #[non_exhaustive]
    ActionHandlerFailed {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        source: anyhow::Error,
    },

    #[snafu(display(
        "{kind} name '{name}' is not lowercase words of a-z, 0-9 and _ joined by dots"
    ))]
    #[non_exhaustive]
    InvalidName {
        #[snafu(implicit)]
        location: Location,
        kind: &'static str,
        name: &'static str,
    },

    #[snafu(display("{kind} '{name}' is registered {}", match first == owner {
        true => format!("twice by {owner}"),
        false => format!("by both {first} and {owner}"),
    }))]
    #[non_exhaustive]
    DuplicateName {
        #[snafu(implicit)]
        location: Location,
        kind: &'static str,
        name: &'static str,
        /// The plugin that registered the name first.
        first: &'static str,
        /// The plugin that registered it again.
        owner: &'static str,
    },
}

/// The core trait that all Plugins must implement.
pub trait Plugin: Sized + Send + Sync + 'static {
    /// The plugins this one needs added beside it, as a tuple: `()` for none, `(LspPlugin,)` for
    /// one; `KeydoBuilder::build` does not compile while any is missing.
    type Requires: requires::PluginSet;

    /// Called when the plugin is being initialized.
    /// Use the registrar to subscribe to events, etc...
    fn setup(
        &mut self,
        _registrar: &mut registrar::PluginRegistrar<'_, Self>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}
