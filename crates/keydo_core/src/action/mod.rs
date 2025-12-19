pub use anyhow as __anyhow;
use clap::Parser;
pub use errors::KeymapValidationError;
pub use errors::RegisterActionError;
pub use inventory as __inventory;
pub use invocation::ActionInvocation;
pub use metadata::ActionId;
pub use metadata::ActionMetadata;
pub use metadata::parse_params_for_action;
pub use queue::ActionQueue;
pub use registry::ActionDispatch;
pub use registry::ActionKind;
pub use registry::ActionRegistry;
pub use registry::ActionRegistryBuilder;
pub use registry::RegisteredAction;
pub use registry::WidgetActionBinding;
pub use registry::WidgetActionHandler;
pub use registry::WidgetActionRegistration;
pub use search::ActionSearchResult;

use crate::Tendril;
use crate::keymap::ParamsSource;
use crate::mode::Mode;

mod errors;
mod invocation;
mod metadata;
mod queue;
mod registry;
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
        T::try_parse_from(argv.iter())
            .map(ParsedActionParams::new)
            .map_err(|e| anyhow::anyhow!(e.to_string()))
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
        let full = command.render_help().to_string();
        ActionParamsHelp { usage: usage.into(), full: Some(full.into()) }
    }
}

pub type ActionParamsParser = fn(&[String]) -> anyhow::Result<ParamsSource>;

// Metadata for actions is provided via associated constants to keep registration boilerplate small.
//
// TODO: Make everything here not-optional besides maybe payload?
pub trait KeydoAction: Send + Sync + 'static {
    const ID: &'static str;
    const TITLE: &'static str;
    const DESCRIPTION: &'static str;
    const CATEGORY: &'static str;
    type Params: ActionParams + Send + Sync + 'static;
    type Target: Send + Sync + 'static;

    fn parse_args(argv: &[String]) -> anyhow::Result<Self::Params> {
        Self::Params::parse(argv)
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

/// Macro helper to register a widget action for a specific mode at link time.
/// This both implements `WidgetActionIn<Mode>` and submits a binding to the inventory
/// so the registrar can discover it without manual `.in_mode` calls.
#[macro_export]
macro_rules! register_widget_action_in {
    ($action:ty, $mode:ty, $handler:path) => {
        #[allow(non_upper_case_globals)]
        const _: () = {
            // Compile-time guardrails: ensure the action, mode, and widget target types match.
            fn _asserts()
            where
                $action: $crate::action::KeydoAction,
                $action: $crate::action::WidgetActionIn<$mode>,
                <$action as $crate::action::KeydoAction>::Target: $crate::action::WidgetTargetOf,
                $mode: $crate::mode::Mode<
                    Widget = <<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget,
                >,
            {
            }
            let _ = _asserts;

            impl $crate::action::WidgetActionIn<$mode> for $action {}

            $crate::action::__inventory::submit! {
                $crate::action::WidgetActionRegistration {
                    register: |builder: &mut $crate::action::ActionRegistryBuilder| {
                        let trampoline = $crate::action::WidgetActionHandler(::std::sync::Arc::new(
                            move |widget: &mut dyn $crate::tui::widget::KeydoWidget,
                                  widget_id: $crate::tui::widget::WidgetId,
                                  payload: &(dyn ::std::any::Any + Send + Sync),
                                  ctx: &mut $crate::tui::widget::WidgetInputContext<'_>| {
                                let Some(payload) = payload.downcast_ref::<<$action as $crate::action::KeydoAction>::Params>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Action payload type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                let widget_any = widget as &mut dyn ::std::any::Any;
                                let Some(widget) = widget_any.downcast_mut::<<<$action as $crate::action::KeydoAction>::Target as $crate::action::WidgetTargetOf>::Widget>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Widget type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                $handler(widget, widget_id, payload, ctx)
                            },
                        ));

                        builder
                            .register_widget_action::<$action>(
                                trampoline,
                                vec![$crate::action::WidgetActionBinding {
                                    mode: $crate::mode::ModeId::new(<$mode as $crate::mode::Mode>::ID),
                                    widget_type: ::std::any::TypeId::of::<<$mode as $crate::mode::Mode>::Widget>(),
                                }],
                            )
                            .map_err($crate::action::__anyhow::Error::new)
                    },
                }
            }
        };
    };
}

/// Macro to register a plugin action via inventory. This mirrors `register_widget_action_in!` and
/// keeps handler registration out of `PluginRegistrar::setup`.
#[macro_export]
macro_rules! register_action {
    ($plugin:ty, $action:ty, $handler:path) => {
        #[allow(non_upper_case_globals)]
        const _: () = {
            fn _asserts()
            where
                $plugin: $crate::plugin::Plugin,
                $action: $crate::action::PluginAction,
            {
            }
            let _ = _asserts;

            $crate::plugin::__inventory::submit! {
                $crate::plugin::PluginActionRegistration {
                    plugin: ::std::any::TypeId::of::<$plugin>(),
                    register: |registrar_ptr: *mut ()| {
                        // SAFETY: inventory filters by plugin TypeId before invoking the register fn.
                        let registrar = unsafe {
                            &mut *(registrar_ptr as *mut $crate::plugin::PluginRegistrar<'_, $plugin>)
                        };
                        registrar.register_typed_action::<$action, _, $crate::plugin::StatefulActionWithContext>(
                            $handler,
                        )
                    },
                }
            }
        };
    };
}

// Action requests are now queued directly via EventQueue; no event indirection.
