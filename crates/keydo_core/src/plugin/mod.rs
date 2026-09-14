mod dispatcher;
mod handler;
mod registrar;
pub mod requires;
mod wrapper;

pub use dispatcher::MissingPluginOwner;
pub use dispatcher::PluginRegistry;
pub use registrar::EventBinder;
pub use registrar::PluginRegistrar;
pub use wrapper::PluginWrapper;
pub use wrapper::RunnablePlugin;

/// Re-exports of dependencies that must stay in sync
pub mod deps {
    pub use anyhow;
    pub use clap;
    pub use crossterm;
    pub use ratatui;
    pub use serde;
    pub use tracing;
}

use std::any::Any;
use std::any::TypeId;

use snafu::Location;
use snafu::Snafu;

use crate::action::ActionId;
use crate::action::ActionRegistryError;
use crate::action::PluginActionOutcome;
use crate::context::ExecutionContext;
use crate::context::KeydoContext;

// Type aliases for complex callback types used in plugin event/action handlers
pub type EventListenerFn<P> = Box<
    dyn Fn(
            &mut P,
            &(dyn Any + Send + Sync),
            &mut dyn KeydoContext,
        ) -> Result<(), PluginDispatchError>
        + Send
        + Sync,
>;
pub type WindowEventListenerFn<P> = Box<
    dyn Fn(
            &mut P,
            &(dyn Any + Send + Sync),
            &mut dyn ExecutionContext,
        ) -> Result<(), PluginDispatchError>
        + Send
        + Sync,
>;
pub type ActionHandlerFn<P> = Box<
    dyn Fn(
            &mut P,
            &(dyn Any + Send + Sync),
            &mut dyn ExecutionContext,
        ) -> Result<PluginActionOutcome, PluginDispatchError>
        + Send
        + Sync,
>;

/// Submitted by `register_action!` invocations across the workspace; the
/// `PluginRegistrar` walks this collector at startup to wire in handler
/// trampolines for the matching plugin type.
pub struct PluginActionRegistration {
    pub plugin: TypeId,
    pub register: fn(*mut ()) -> PluginResult,
}

inventory::collect!(PluginActionRegistration);
pub use inventory as __inventory;

pub type PluginResult = anyhow::Result<()>;

/// Reasons a `PluginWrapper`'s dispatch trampoline might fail.
#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum PluginDispatchError {
    #[snafu(display("Failed to register plugin action"))]
    ActionRegistry {
        #[snafu(implicit)]
        location: Location,
        source: ActionRegistryError,
    },

    #[snafu(display("Duplicate action handler for {action_id:?}"))]
    DuplicateActionHandler {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },

    #[snafu(display(
        "Action payload type mismatch for {action_id:?}: expected {expected:?}, got {actual:?}"
    ))]
    ActionPayloadMismatch {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        expected: TypeId,
        actual: TypeId,
    },

    #[snafu(display("Plugin event handler failed for event {event_type:?}"))]
    EventHandlerFailed {
        #[snafu(implicit)]
        location: Location,
        event_type: TypeId,
        source: anyhow::Error,
    },

    #[snafu(display("Plugin action handler failed for action {action_id:?}"))]
    ActionHandlerFailed {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        source: anyhow::Error,
    },
}

/// The core trait that all Plugins must implement.
pub trait Plugin: Sized + Send + Sync + 'static {
    /// The plugins this one cannot work without — written with
    /// [`requires!`](crate::requires), as `requires![]` or `requires![Other]`.
    type Requires;

    /// Called when the plugin is being initialized.
    /// Use the registrar to subscribe to events, etc...
    fn setup(&mut self, _registrar: &mut registrar::PluginRegistrar<'_, Self>) -> PluginResult {
        Ok(())
    }
}
