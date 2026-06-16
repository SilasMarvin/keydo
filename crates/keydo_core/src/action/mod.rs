pub use anyhow as __anyhow;
use clap::Parser;
pub use inventory as __inventory;
pub use invocation::ActionInvocation;
pub use metadata::ActionId;
pub use metadata::ActionMetadata;
pub use metadata::decode_params_for_action;
pub use metadata::parse_params_for_action;
pub use registry::ActionKind;
pub use registry::ActionRegistry;
pub use registry::ActionRegistryBuilder;
pub use registry::ActionRegistryError;
pub use registry::KeymapValidationError;
pub use registry::RegisteredAction;
pub use registry::WidgetActionBinding;
pub use registry::WidgetActionHandler;
pub use registry::WidgetActionRegistration;
pub use registry::WidgetDispatch;
pub use request::ActionRequest;
pub use request::ActionRequestError;
pub use search::ActionSearchResult;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;
use snafu::Location;
use snafu::OptionExt;
use snafu::Snafu;
use snafu::ensure;

use crate::Tendril;
use crate::keymap::ParamsSource;
use crate::mode::Mode;
pub use crate::register_action;
pub use crate::register_widget_action_in;
use crate::tui::widget::KeyClaim;

/// What a successful **widget** action handler tells the runner to do next.
///
/// Most actions just perform their effect and are finished — they return
/// [`WidgetActionOutcome::Done`]. A widget action can instead claim the
/// keystream so that subsequent keys are routed to its handler (`f`/`t`) before
/// the keymap sees them, by returning [`WidgetActionOutcome::ClaimKeys`]. The
/// runner installs the claim after the action's own effects are applied.
///
/// Claiming is sound because every effect derived from a key press — including
/// a keybind invoke that returns `ClaimKeys` — runs synchronously, in input
/// order, inside `handle_term`, so the claim lands before the next key is
/// interpreted against the keymap.
///
/// Plugin actions use a separate [`PluginActionOutcome`]: a [`KeyClaim`] is a
/// *widget* claim (it mutates the focused widget), so it is intentionally
/// inexpressible from the plugin path.
pub enum WidgetActionOutcome {
    /// The handler finished; nothing more to do.
    Done,
    /// Claim the keystream with this handler until it returns
    /// [`crate::tui::widget::Flow::Done`].
    ClaimKeys(KeyClaim),
}

/// Result of a widget action handler: a [`WidgetActionOutcome`] on success.
pub type WidgetActionResult = anyhow::Result<WidgetActionOutcome>;

/// What a successful **plugin** action handler tells the runner to do next.
///
/// Plugin actions have no widget to claim, so unlike [`WidgetActionOutcome`]
/// this carries no `ClaimKeys`. Today the only outcome is `Done`; new plugin
/// capabilities are added here as variants (a future plugin keystream claim
/// would be a `ClaimKeys` carrying a *plugin* claim, never the widget
/// [`KeyClaim`]).
pub enum PluginActionOutcome {
    /// The handler finished; nothing more to do.
    Done,
}

/// Result of a plugin action handler: a [`PluginActionOutcome`] on success.
/// Contrast [`crate::plugin::PluginResult`] (`Result<()>`), still used by event
/// handlers, which produce no outcome.
pub type PluginActionResult = anyhow::Result<PluginActionOutcome>;

mod invocation;
mod macros;
mod metadata;
mod registry;
mod request;
mod search;

#[derive(Debug, Clone)]
pub struct ActionParamsHelp {
    pub usage: Tendril,
    pub full: Option<Tendril>,
}

pub trait ActionParams: Sized + Send + Sync + 'static {
    fn parse(argv: &[String]) -> anyhow::Result<Self>;
    fn help() -> ActionParamsHelp;
}

impl ActionParams for () {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        if argv.is_empty() {
            Ok(())
        } else {
            Err(anyhow::anyhow!("This action takes no arguments"))
        }
    }

    fn help() -> ActionParamsHelp {
        ActionParamsHelp { usage: "()".into(), full: None }
    }
}

/// Parsed, strongly-typed parameters for an action (typically from clap).
#[derive(Debug, Serialize, Deserialize)]
#[serde(bound(serialize = "T: Serialize", deserialize = "T: DeserializeOwned"))]
pub struct ParsedActionParams<T: Parser + Send + Sync + 'static> {
    pub params: T,
}

impl<T: Parser + Send + Sync + 'static> ParsedActionParams<T> {
    pub fn new(params: T) -> Self {
        Self { params }
    }
}

impl<T: Parser + Send + Sync + 'static> From<T> for ParsedActionParams<T> {
    fn from(params: T) -> Self {
        Self { params }
    }
}

impl<T: Parser + Send + Sync + 'static> ActionParams for ParsedActionParams<T> {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        let with_bin = std::iter::once("action".to_string()).chain(argv.iter().cloned());
        match T::try_parse_from(with_bin) {
            Ok(parsed) => Ok(ParsedActionParams::new(parsed)),
            Err(first_err) => {
                // Allow params structs using `#[command(no_binary_name = true)]`.
                match T::try_parse_from(argv.iter().cloned()) {
                    Ok(parsed) => Ok(ParsedActionParams::new(parsed)),
                    Err(_) => Err(anyhow::anyhow!(first_err.to_string())),
                }
            }
        }
    }

    fn help() -> ActionParamsHelp {
        let mut command = T::command();
        command = command.disable_help_subcommand(true);
        let raw_usage = command.render_usage().to_string();
        let usage = raw_usage
            .trim()
            .strip_prefix("Usage:")
            .map(str::trim)
            .unwrap_or_else(|| raw_usage.as_str().trim())
            .to_string();
        let full = command.render_long_help().to_string();
        ActionParamsHelp { usage: usage.into(), full: Some(full.into()) }
    }
}

pub type ActionParamsParser =
    fn(&[String]) -> Result<ParamsSource, crate::action::metadata::ActionParamsError>;
pub type ActionParamsDecoder =
    fn(serde_json::Value) -> Result<ParamsSource, crate::action::metadata::ActionParamsError>;

// Metadata for actions is provided via associated constants to keep registration boilerplate small.
//
// TODO: Make everything here not-optional besides maybe payload?
pub trait KeydoAction: Send + Sync + 'static {
    const ID: &'static str;
    const TITLE: &'static str;
    const DESCRIPTION: &'static str;
    const CATEGORY: &'static str;
    const SEARCHABLE: bool = true;
    type Params: ActionParams + Serialize + DeserializeOwned + Send + Sync + 'static;
    type Target: Send + Sync + 'static;

    fn parse_args(argv: &[String]) -> anyhow::Result<Self::Params> {
        Self::Params::parse(argv)
    }
}

pub struct PluginTarget<P: crate::plugin::Plugin>(std::marker::PhantomData<P>);

impl<P: crate::plugin::Plugin> PluginTarget<P> {
    pub const fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}

pub struct WidgetTarget<W: crate::tui::widget::Focusable>(std::marker::PhantomData<W>);

impl<W: crate::tui::widget::Focusable> WidgetTarget<W> {
    pub const fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}

pub trait PluginTargetOf {
    type Plugin: crate::plugin::Plugin;
}

impl<P: crate::plugin::Plugin> PluginTargetOf for PluginTarget<P> {
    type Plugin = P;
}

pub trait WidgetTargetOf {
    type Widget: crate::tui::widget::Focusable;
}

impl<W: crate::tui::widget::Focusable> WidgetTargetOf for WidgetTarget<W> {
    type Widget = W;
}

pub trait WidgetActionIn<M: Mode>: KeydoAction {}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum ActionDispatchError {
    #[snafu(display("Dispatch override invalid for plugin action"))]
    InvalidPluginOverride {
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Missing default dispatch for widget action"))]
    MissingDefaultDispatch {
        #[snafu(implicit)]
        location: Location,
    },
}

// TODO: Inline this as its only unsed once and is not a general purpose function
pub fn resolve_dispatch(
    kind: &ActionKind,
    registered_default: Option<WidgetDispatch>,
    override_dispatch: Option<WidgetDispatch>,
) -> Result<Option<WidgetDispatch>, ActionDispatchError> {
    match kind {
        ActionKind::Plugin => {
            ensure!(override_dispatch.is_none(), InvalidPluginOverrideSnafu);
            Ok(None)
        }
        ActionKind::Widget { .. } => {
            let default_dispatch = registered_default.context(MissingDefaultDispatchSnafu)?;
            Ok(Some(override_dispatch.unwrap_or(default_dispatch)))
        }
    }
}
