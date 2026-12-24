use std::marker::PhantomData;

use clap::Parser;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Tendril;
use crate::attachment::Attachment;
use crate::attachment::AttachmentTarget;
use crate::context::CtxMut;
use crate::context::Of;
use crate::keymap::ParamsSource;
use crate::mode::Mode;
use crate::plugin::Plugin;
use crate::tui::widget::Focusable;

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

/// What a widget action asks for once it has run, or once it has run with a key it waited for.
pub struct WidgetActionOutcome<W: Focusable> {
    claim: Option<KeyClaim>,
    widget: PhantomData<fn(&mut W)>,
}

impl<W: Focusable> WidgetActionOutcome<W> {
    /// Nothing more.
    pub fn done() -> Self {
        Self { claim: None, widget: PhantomData }
    }

    /// Waits for the next key and runs `f` with the character it types. No menu shows.
    ///
    /// Any other key, such as `Esc`, is taken and ends the wait: `f` is dropped, with what it
    /// holds. The wait outlasts a move of focus to another widget, but not a key typed there. Until
    /// `f` returns, [`Ctx::pending_keys`](crate::context::Ctx::pending_keys) has the action's count
    /// and keys, with this one last.
    pub fn read_char(
        f: impl FnOnce(&mut W, char, &mut CtxMut<'_, Of<W>>) -> anyhow::Result<Self> + Send + 'static,
    ) -> Self {
        Self { claim: Some(KeyClaim::of_char(f)), widget: PhantomData }
    }

    /// [`Self::read_char`], for a key that is one of `choices`: a menu can list them, and `f` gets
    /// what the key stands for.
    pub fn choose_key<T: Send + 'static>(
        choices: KeyChoices<T>,
        f: impl FnOnce(&mut W, T, &mut CtxMut<'_, Of<W>>) -> anyhow::Result<Self> + Send + 'static,
    ) -> Self {
        Self { claim: Some(KeyClaim::of_choice(choices, f)), widget: PhantomData }
    }

    /// The claim on the next key, if there is one.
    pub(crate) fn into_claim(self) -> Option<KeyClaim> {
        self.claim
    }
}

pub mod alias;
mod claim;
pub mod invocation;
mod key_choices;
mod macros;
pub mod metadata;
pub(crate) mod registration;
pub mod registry;
pub mod request;
mod switch;

pub(crate) use claim::KeyClaim;
pub use key_choices::KeyChoices;
pub use switch::Switch;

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
    /// Fails with the [`clap::Error`], which renders what is wrong with its usage and tips, or
    /// for `--help` and `--version` the text asked for.
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        let parsed = T::command()
            .no_binary_name(true)
            .try_get_matches_from(argv)
            .and_then(|mut matches| T::from_arg_matches_mut(&mut matches));
        parsed.map(Self).map_err(anyhow::Error::from)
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
    /// The action's id, which key bindings and command lines name. Ids ignore ASCII case:
    /// registering an action whose id differs from a registered one only in case fails.
    const ID: &'static str;
    const TITLE: &'static str;
    const DESCRIPTION: &'static str;
    const CATEGORY: &'static str;
    const SEARCHABLE: bool = true;
    type Params: ActionParams + Serialize + DeserializeOwned + Send + Sync + 'static;
    type Target: Send + Sync + 'static;
}

/// An action run by plugin `P`.
pub struct PluginTarget<P: crate::plugin::Plugin>(PhantomData<P>);

/// An action run on a widget of type `W`, in the modes it is registered for.
pub struct WidgetTarget<W: crate::tui::widget::Focusable>(PhantomData<W>);

/// Public so they can bound public items, and unnameable outside this crate.
pub(crate) mod sealed {
    use crate::attachment::Attachment;
    use crate::plugin::Plugin;
    use crate::tui::widget::Focusable;

    /// Implemented by the three action targets only.
    pub trait TargetSealed {}

    /// The plugin a [`PluginTarget`](super::PluginTarget) action runs on.
    pub trait PluginTargetOf: TargetSealed {
        type Plugin: Plugin;
    }

    /// The widget a [`WidgetTarget`](super::WidgetTarget) action runs on.
    pub trait WidgetTargetOf: TargetSealed {
        type Widget: Focusable;
    }

    /// The attachment an [`AttachmentTarget`](crate::attachment::AttachmentTarget) action runs
    /// on.
    pub trait AttachmentTargetOf: TargetSealed {
        type Attachment: Attachment;
    }
}

pub(crate) use sealed::AttachmentTargetOf;
pub(crate) use sealed::PluginTargetOf;
pub(crate) use sealed::WidgetTargetOf;

impl<P: Plugin> sealed::TargetSealed for PluginTarget<P> {}
impl<W: Focusable> sealed::TargetSealed for WidgetTarget<W> {}
impl<A: Attachment> sealed::TargetSealed for AttachmentTarget<A> {}

impl<P: crate::plugin::Plugin> PluginTargetOf for PluginTarget<P> {
    type Plugin = P;
}

impl<W: crate::tui::widget::Focusable> WidgetTargetOf for WidgetTarget<W> {
    type Widget = W;
}

pub trait WidgetActionIn<M: Mode>: Action {}
