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
pub use registry::InlineAction;
pub use registry::InlineActionId;
pub use registry::KeymapValidationError;
pub use registry::RegisterActionError;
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
use crate::context::ExecutionContextInner;
use crate::keymap::KeyChord;
use crate::keymap::ParamsSource;
use crate::mode::Mode;
pub use crate::register_action;
pub use crate::register_widget_action_in;
use crate::tui::widget::Flow;
use crate::tui::widget::Focusable;
use crate::tui::widget::KeyClaim;
use crate::tui::widget::widget_claim;

type KeyClaimHandler<W> =
    Box<dyn for<'a> FnMut(&mut W, &mut ExecutionContextInner<'a>, KeyChord) -> Flow + Send>;

/// What a successful **widget** action handler tells the runner to do next.
pub enum WidgetActionOutcome<W: Focusable> {
    /// The handler finished; nothing more to do.
    Done,
    /// Claim the keystream: the closure is handed each subsequent key (with the
    /// focused `&mut W`) until it returns [`Flow::Done`]. Build it with
    /// [`claim`](Self::claim).
    ClaimKeys(KeyClaimHandler<W>),
}

impl<W: Focusable> WidgetActionOutcome<W> {
    /// Claim the keystream with a closure operating on the focused `&mut W`.
    /// Releases automatically (with [`Flow::Done`]) if focus moves to a
    /// different widget type before the next key.
    pub fn claim(
        f: impl for<'a> FnMut(&mut W, &mut ExecutionContextInner<'a>, KeyChord) -> Flow + Send + 'static,
    ) -> Self {
        Self::ClaimKeys(Box::new(f))
    }

    /// Erase the widget type for the runner. The downcast that the developer
    pub fn erase(self) -> ErasedWidgetActionOutcome {
        match self {
            Self::Done => ErasedWidgetActionOutcome::Done,
            Self::ClaimKeys(f) => ErasedWidgetActionOutcome::ClaimKeys(widget_claim::<W>(f)),
        }
    }
}

/// Type-erased [`WidgetActionOutcome`] as stored and applied by the runner,
/// which is agnostic to the concrete widget type.
pub enum ErasedWidgetActionOutcome {
    /// The handler finished; nothing more to do.
    Done,
    /// Claim the keystream with this handler until it returns [`Flow::Done`].
    ClaimKeys(KeyClaim),
}

/// Result of a widget action handler: a [`WidgetActionOutcome`] on success.
pub type WidgetActionResult<W> = anyhow::Result<WidgetActionOutcome<W>>;

/// What a successful **plugin** action handler tells the runner to do next.
pub enum PluginActionOutcome {
    /// The handler finished; nothing more to do.
    Done,
}

/// Result of a plugin action handler: a [`PluginActionOutcome`] on success.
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

impl ActionParams for u16 {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        match argv {
            [number] => number.parse().map_err(|_| {
                anyhow::anyhow!("Expected a whole number from 0 to 65535, not `{number}`")
            }),
            _ => Err(anyhow::anyhow!("Expected one whole number")),
        }
    }

    fn help() -> ActionParamsHelp {
        let full = "Usage: <NUMBER>\n\nA whole number from 0 to 65535.";
        ActionParamsHelp { usage: "<NUMBER>".into(), full: Some(full.into()) }
    }
}

impl ActionParams for String {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        match argv {
            [text] => Ok(text.clone()),
            _ => Err(anyhow::anyhow!("Expected one piece of text; quote it if it has spaces")),
        }
    }

    fn help() -> ActionParamsHelp {
        let full = "Usage: <TEXT>\n\nQuote text that has spaces.";
        ActionParamsHelp { usage: "<TEXT>".into(), full: Some(full.into()) }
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

impl<P: crate::plugin::Plugin> Default for PluginTarget<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: crate::plugin::Plugin> PluginTarget<P> {
    pub const fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}

pub struct WidgetTarget<W: crate::tui::widget::Focusable>(std::marker::PhantomData<W>);

impl<W: crate::tui::widget::Focusable> Default for WidgetTarget<W> {
    fn default() -> Self {
        Self::new()
    }
}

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
    #[snafu(display("Dispatch override invalid for an action that targets no widget"))]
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
        ActionKind::Plugin { .. } | ActionKind::Inline { .. } => {
            ensure!(override_dispatch.is_none(), InvalidPluginOverrideSnafu);
            Ok(None)
        }
        ActionKind::Widget { .. } | ActionKind::Attachment { .. } => {
            let default_dispatch = registered_default.context(MissingDefaultDispatchSnafu)?;
            Ok(Some(override_dispatch.unwrap_or(default_dispatch)))
        }
    }
}
