use clap::Parser;
pub use errors::KeymapValidationError;
pub use errors::RegisterActionError;
pub use metadata::ActionId;
pub use metadata::ActionMetadata;
pub use metadata::parse_payload_for_action;
pub use registry::ActionKind;
pub use registry::ActionRegistry;
pub use registry::ActionRegistryBuilder;
pub use registry::RegisteredAction;
pub use registry::WidgetActionContext;
pub use registry::WidgetActionHandler;
pub use search::ActionSearchResult;

use crate::Tendril;
use crate::event::KeydoEvent;
use crate::keymap::PayloadSource;
use crate::mode::Mode;

mod errors;
mod metadata;
mod registry;
mod search;

#[derive(Debug, Clone)]
pub struct ActionArgsHelp {
    pub usage: Tendril,
    pub full: Option<Tendril>,
}

pub trait ActionArgsTrait: Sized + Send + Sync + 'static {
    fn parse(argv: &[String]) -> anyhow::Result<Self>;
    fn help() -> ActionArgsHelp;
}

impl ActionArgsTrait for () {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        if argv.is_empty() {
            Ok(())
        } else {
            Err(anyhow::anyhow!("This action takes no arguments"))
        }
    }

    fn help() -> ActionArgsHelp {
        ActionArgsHelp { usage: "()".into(), full: None }
    }
}

pub struct ActionArgs<T: Parser + Send + Sync + 'static> {
    pub args: T,
}

impl<T: Parser + Send + Sync + 'static> ActionArgs<T> {
    pub fn new(args: T) -> Self {
        Self { args }
    }
}

impl<T: Parser + Send + Sync + 'static> From<T> for ActionArgs<T> {
    fn from(args: T) -> Self {
        Self { args }
    }
}

impl<T: Parser + Send + Sync + 'static> ActionArgsTrait for ActionArgs<T> {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        T::try_parse_from(argv.iter())
            .map(ActionArgs::new)
            .map_err(|e| anyhow::anyhow!(e.to_string()))
    }

    fn help() -> ActionArgsHelp {
        let mut command = T::command();
        command = command.disable_help_subcommand(true);
        let raw_usage = command.render_usage().to_string();
        let usage = raw_usage
            .trim()
            .strip_prefix("Usage:")
            .map(str::trim)
            .unwrap_or_else(|| raw_usage.as_str().trim())
            .to_string();
        let full = command.render_help().to_string();
        ActionArgsHelp { usage: usage.into(), full: Some(full.into()) }
    }
}

#[macro_export]
macro_rules! impl_action_args_clap {
    ($t:ty) => {
        impl $crate::action::ActionArgs for $t {
            fn parse(argv: &[String]) -> anyhow::Result<Self> {
                $crate::action::parse_clap_args::<Self>(argv)
            }

            fn help() -> $crate::action::ActionArgsHelp {
                $crate::action::clap_args_help::<Self>()
            }
        }
    };
}

pub type ActionPayloadParser = fn(&[String]) -> anyhow::Result<PayloadSource>;

// Metadata for actions is provided via associated constants to keep registration boilerplate small.
//
// TODO: Make everything here not-optional besides maybe payload?
pub trait KeydoAction: Send + Sync + 'static {
    const ID: &'static str;
    const TITLE: &'static str;
    const DESCRIPTION: &'static str;
    const CATEGORY: &'static str;
    type Payload: ActionArgsTrait + Send + Sync + 'static;
    type Target: Send + Sync + 'static;

    fn parse_args(argv: &[String]) -> anyhow::Result<Self::Payload> {
        Self::Payload::parse(argv)
    }
}

pub struct PluginTarget;

pub struct WidgetTarget<W: crate::tui::widget::KeydoWidget>(std::marker::PhantomData<W>);

impl<W: crate::tui::widget::KeydoWidget> WidgetTarget<W> {
    pub const fn new() -> Self {
        Self(std::marker::PhantomData)
    }
}

pub trait PluginAction: KeydoAction<Target = PluginTarget> {}

impl<T> PluginAction for T where T: KeydoAction<Target = PluginTarget> {}

pub trait WidgetTargetOf {
    type Widget: crate::tui::widget::KeydoWidget;
}

impl<W: crate::tui::widget::KeydoWidget> WidgetTargetOf for WidgetTarget<W> {
    type Widget = W;
}

pub trait WidgetActionIn<M: Mode>: KeydoAction {}

pub struct InvokeAction;

impl KeydoEvent for InvokeAction {
    type Payload = crate::keymap::ActionInvocation;
}

pub struct InvokeActionByName;

impl KeydoEvent for InvokeActionByName {
    type Payload = String;
}

pub struct InvokeCommandLine;

impl KeydoEvent for InvokeCommandLine {
    type Payload = String;
}
