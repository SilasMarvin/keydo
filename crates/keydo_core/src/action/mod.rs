use clap::Parser;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Tendril;
use crate::attachment::Attachment;
use crate::attachment::AttachmentTarget;
use crate::context::CtxMut;
use crate::context::Of;
use crate::keymap::KeyChord;
use crate::keymap::ParamsSource;
use crate::mode::Mode;
use crate::plugin::Plugin;
use crate::tui::widget::Focusable;
use crate::tui::widget::KeyClaim;
use crate::tui::widget::widget_claim;

/// An action's id, its [`Action::ID`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActionId(&'static str);

impl ActionId {
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }

    pub const fn of<A: Action>() -> Self {
        Self(A::ID)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl std::borrow::Borrow<str> for ActionId {
    fn borrow(&self) -> &str {
        self.0
    }
}

type KeyClaimHandler<W> =
    Box<dyn FnMut(&mut W, KeyChord, &mut CtxMut<'_, Of<W>>) -> ClaimFlow + Send>;

/// Whether a key claim keeps the keystream after the key it was handed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClaimFlow {
    /// Hand it the next key too.
    Continue,
    /// Give the keystream back to the keymap.
    Release,
}

/// What a widget action's handler asks for once it has run.
pub struct WidgetActionOutcome<W: Focusable>(Outcome<W>);

enum Outcome<W: Focusable> {
    Done,
    Claim(KeyClaimHandler<W>),
}

impl<W: Focusable> WidgetActionOutcome<W> {
    /// Nothing more.
    pub fn done() -> Self {
        Self(Outcome::Done)
    }

    /// Hand `f` each key that follows, with the widget, until it returns [`ClaimFlow::Release`].
    /// The claim releases on its own if focus moves to a widget that is not a `W`.
    pub fn claim(
        f: impl FnMut(&mut W, KeyChord, &mut CtxMut<'_, Of<W>>) -> ClaimFlow + Send + 'static,
    ) -> Self {
        Self(Outcome::Claim(Box::new(f)))
    }

    pub(crate) fn erase(self) -> ErasedWidgetActionOutcome {
        match self.0 {
            Outcome::Done => ErasedWidgetActionOutcome::Done,
            Outcome::Claim(f) => ErasedWidgetActionOutcome::ClaimKeys(widget_claim::<W>(f)),
        }
    }
}

/// A [`WidgetActionOutcome`] with its widget type erased, as the runner applies it.
#[doc(hidden)]
pub enum ErasedWidgetActionOutcome {
    Done,
    ClaimKeys(KeyClaim),
}

pub mod invocation;
mod macros;
pub mod metadata;
pub(crate) mod registration;
pub mod registry;
pub mod request;
pub mod search;

#[derive(Debug, Clone)]
pub struct ActionParamsHelp {
    pub usage: Tendril,
    pub full: Option<Tendril>,
}

pub trait ActionParams: Sized + Send + Sync + 'static {
    /// Reads params from a command line; the default refuses one, for params only plugins send.
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        let _ = argv;
        Err(anyhow::anyhow!("This action takes no command line; plugins send it by type"))
    }

    fn help() -> ActionParamsHelp {
        ActionParamsHelp { usage: "(sent by plugins)".into(), full: None }
    }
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

/// Params parsed by clap from an action's command line. Derefs to `T`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
#[serde(bound(serialize = "T: Serialize", deserialize = "T: DeserializeOwned"))]
pub struct ClapParams<T: Parser + Send + Sync + 'static>(T);

impl<T: Parser + Send + Sync + 'static> ClapParams<T> {
    pub fn new(params: T) -> Self {
        Self(params)
    }

    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T: Parser + Send + Sync + 'static> std::ops::Deref for ClapParams<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Parser + Send + Sync + 'static> From<T> for ClapParams<T> {
    fn from(params: T) -> Self {
        Self(params)
    }
}

impl<T: Parser + Send + Sync + 'static> ActionParams for ClapParams<T> {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        let with_bin = std::iter::once("action".to_string()).chain(argv.iter().cloned());
        match T::try_parse_from(with_bin) {
            Ok(parsed) => Ok(ClapParams(parsed)),
            Err(first_err) => {
                // Allow params structs using `#[command(no_binary_name = true)]`.
                match T::try_parse_from(argv.iter().cloned()) {
                    Ok(parsed) => Ok(ClapParams(parsed)),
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

pub(crate) type ActionParamsParser =
    fn(&[String]) -> Result<ParamsSource, crate::action::metadata::ActionParamsError>;
pub(crate) type ActionParamsDecoder =
    fn(serde_json::Value) -> Result<ParamsSource, crate::action::metadata::ActionParamsError>;

// Metadata for actions is provided via associated constants to keep registration boilerplate small.
pub trait Action: Send + Sync + 'static {
    const ID: &'static str;
    const TITLE: &'static str;
    const DESCRIPTION: &'static str;
    const CATEGORY: &'static str;
    const SEARCHABLE: bool = true;
    type Params: ActionParams + Serialize + DeserializeOwned + Send + Sync + 'static;
    type Target: Send + Sync + 'static;
}

/// An action run by plugin `P`.
pub struct PluginTarget<P: crate::plugin::Plugin>(std::marker::PhantomData<P>);

/// An action run on a widget of type `W`, in the modes it is registered for.
pub struct WidgetTarget<W: crate::tui::widget::Focusable>(std::marker::PhantomData<W>);

pub(crate) mod sealed {
    /// Implemented by the three action targets only.
    pub trait TargetSealed {}
}

impl<P: Plugin> sealed::TargetSealed for PluginTarget<P> {}
impl<W: Focusable> sealed::TargetSealed for WidgetTarget<W> {}
impl<A: Attachment> sealed::TargetSealed for AttachmentTarget<A> {}

#[doc(hidden)]
pub trait PluginTargetOf: sealed::TargetSealed {
    type Plugin: crate::plugin::Plugin;
}

impl<P: crate::plugin::Plugin> PluginTargetOf for PluginTarget<P> {
    type Plugin = P;
}

#[doc(hidden)]
pub trait WidgetTargetOf: sealed::TargetSealed {
    type Widget: crate::tui::widget::Focusable;
}

impl<W: crate::tui::widget::Focusable> WidgetTargetOf for WidgetTarget<W> {
    type Widget = W;
}

pub trait WidgetActionIn<M: Mode>: Action {}
