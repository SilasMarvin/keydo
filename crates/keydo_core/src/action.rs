use std::any::TypeId;
use std::collections::HashSet;
use std::sync::Arc;

use snafu::Location;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;

use crate::Tendril;
use crate::event::KeydoEvent;
use crate::keymap::KeymapLayer;
use crate::keymap::KeymapRegistry;
use crate::keymap::PayloadSource;
use crate::mode::Mode;
use crate::mode::ModeId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActionId(pub &'static str);

impl ActionId {
    pub const fn new(id: &'static str) -> Self {
        Self(id)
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

#[derive(Debug, Clone, Default)]
pub struct ActionMetadata {
    pub title: Option<Tendril>,
    pub description: Option<Tendril>,
    pub category: Option<Tendril>,
}

impl ActionMetadata {
    pub fn from_action<A: KeydoAction>() -> Self {
        Self {
            title: A::TITLE.map(Into::into),
            description: A::DESCRIPTION.map(Into::into),
            category: A::CATEGORY.map(Into::into),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ActionArgsHelp {
    pub usage: Tendril,
    pub full: Option<Tendril>,
}

pub trait ActionArgs: Sized + Send + Sync + 'static {
    fn parse(argv: &[String]) -> anyhow::Result<Self>;
    fn help() -> ActionArgsHelp;
}

impl ActionArgs for () {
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

// TODO: We need to finalize this clap interface.
pub fn parse_clap_args<T>(argv: &[String]) -> anyhow::Result<T>
where
    T: clap::Parser,
{
    // Payload types should generally set `#[command(no_binary_name = true)]` so argv doesn't
    // need a fake binary name.
    T::try_parse_from(argv.iter()).map_err(|e| anyhow::anyhow!(e.to_string()))
}

pub fn clap_args_help<T>() -> ActionArgsHelp
where
    T: clap::CommandFactory,
{
    let mut command = T::command();
    command = command.disable_help_subcommand(true);
    let full = command.render_help().to_string();
    ActionArgsHelp { usage: "<args>".into(), full: Some(full.into()) }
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

fn parse_payload_for_action<A: KeydoAction>(argv: &[String]) -> anyhow::Result<PayloadSource> {
    if TypeId::of::<A::Payload>() == TypeId::of::<()>() {
        let _ = A::parse_args(&argv)?;
        return Ok(PayloadSource::Unit);
    }

    let payload = A::parse_args(&argv)?;
    Ok(PayloadSource::Static(Arc::new(payload)))
}

// Metadata for actions is provided via associated constants to keep registration boilerplate small.
pub trait KeydoAction: Send + Sync + 'static {
    const ID: &'static str;
    const TITLE: Option<&'static str> = None;
    const DESCRIPTION: Option<&'static str> = None;
    const CATEGORY: Option<&'static str> = None;
    type Payload: ActionArgs + Send + Sync + 'static;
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

#[derive(Snafu, Debug)]
pub enum RegisterActionError {
    #[snafu(display("ActionId already exists: {action_id:?}"))]
    DuplicateActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Widget action registered without any contexts: {action_id:?}"))]
    MissingWidgetContexts {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Widget action has contexts with conflicting widget types: {action_id:?}"))]
    ConflictingWidgetType {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Duplicate widget context for {action_id:?} in mode {mode:?}"))]
    DuplicateWidgetContext {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: ModeId,
    },
}

#[derive(Snafu, Debug)]
pub enum KeymapValidationError {
    #[snafu(display("Keybinding references unknown action: {action_id:?}"))]
    UnknownAction {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display(
        "Widget action {:?} bound for mode {:?} and widget {:?} but not registered for that context",
        action_id,
        mode,
        widget_type,
    ))]
    UnregisteredWidgetContext {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: ModeId,
        widget_type: TypeId,
    },
}

#[derive(Clone)]
pub struct WidgetActionHandler(
    pub  Arc<
        dyn Fn(
                &mut dyn crate::tui::widget::KeydoWidget,
                crate::tui::widget::WidgetId,
                &(dyn std::any::Any + Send + Sync),
                &mut crate::tui::widget::WidgetEventContext<'_>,
            ) -> anyhow::Result<()>
            + Send
            + Sync,
    >,
);

impl std::fmt::Debug for WidgetActionHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WidgetActionHandler(..)")
    }
}

impl std::ops::Deref for WidgetActionHandler {
    type Target = Arc<
        dyn Fn(
                &mut dyn crate::tui::widget::KeydoWidget,
                crate::tui::widget::WidgetId,
                &(dyn std::any::Any + Send + Sync),
                &mut crate::tui::widget::WidgetEventContext<'_>,
            ) -> anyhow::Result<()>
            + Send
            + Sync,
    >;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Debug)]
pub enum ActionKind {
    Plugin,
    Widget { handler: WidgetActionHandler, contexts: Vec<WidgetActionContext> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WidgetActionContext {
    pub widget_type: TypeId,
    pub mode: ModeId,
}

#[derive(Debug)]
pub struct RegisteredAction {
    pub id: ActionId,
    pub metadata: ActionMetadata,
    pub payload_type: TypeId,
    pub parse_payload: ActionPayloadParser,
    pub args_help: ActionArgsHelp,
    pub kind: ActionKind,
}

#[derive(Debug, Default)]
pub struct ActionRegistry {
    actions: ahash::AHashMap<ActionId, RegisteredAction>,
}

impl ActionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_plugin_action<A: PluginAction>(&mut self) -> Result<(), RegisterActionError> {
        let id = ActionId::new(A::ID);
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });

        let action = RegisteredAction {
            id,
            metadata: ActionMetadata::from_action::<A>(),
            payload_type: TypeId::of::<A::Payload>(),
            parse_payload: parse_payload_for_action::<A>,
            args_help: <A::Payload as ActionArgs>::help(),
            kind: ActionKind::Plugin,
        };
        self.actions.insert(id, action);
        Ok(())
    }

    pub fn register_widget_action<A>(
        &mut self,
        handler: WidgetActionHandler,
        contexts: Vec<WidgetActionContext>,
    ) -> Result<(), RegisterActionError>
    where
        A: KeydoAction,
        A::Target: WidgetTargetOf,
    {
        let id = ActionId::new(A::ID);
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });
        ensure!(!contexts.is_empty(), MissingWidgetContextsSnafu { action_id: id });

        let widget_type = contexts[0].widget_type;
        for ctx in &contexts {
            ensure!(ctx.widget_type == widget_type, ConflictingWidgetTypeSnafu { action_id: id });
        }

        let mut seen = HashSet::new();
        for ctx in &contexts {
            ensure!(
                seen.insert((ctx.mode, ctx.widget_type)),
                DuplicateWidgetContextSnafu { action_id: id, mode: ctx.mode }
            );
        }

        let action = RegisteredAction {
            id,
            metadata: ActionMetadata::from_action::<A>(),
            payload_type: TypeId::of::<A::Payload>(),
            parse_payload: parse_payload_for_action::<A>,
            args_help: <A::Payload as ActionArgs>::help(),
            kind: ActionKind::Widget { handler, contexts },
        };

        self.actions.insert(id, action);
        Ok(())
    }

    pub fn get(&self, id: &ActionId) -> Option<&RegisteredAction> {
        self.actions.get(id)
    }

    pub fn find_id(&self, id: &str) -> Option<ActionId> {
        self.actions.get(id).map(|a| a.id)
    }

    pub fn parse_command_line(
        &self,
        input: &str,
    ) -> anyhow::Result<Option<crate::keymap::ActionInvocation>> {
        let mut trimmed = input.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        if let Some(rest) = trimmed.strip_prefix(':') {
            trimmed = rest.trim_start();
        }
        if trimmed.is_empty() {
            return Ok(None);
        }

        let argv = shlex::split(trimmed).ok_or_else(|| anyhow::anyhow!("Invalid command line"))?;
        let Some((action_id, argv)) = argv.split_first() else {
            return Ok(None);
        };

        let Some(action_id) = self.find_id(action_id.as_str()) else {
            return Err(anyhow::anyhow!("Unknown action: {action_id}"));
        };
        let Some(registered) = self.get(&action_id) else {
            return Err(anyhow::anyhow!("Action resolved to missing registration: {action_id:?}"));
        };

        let payload = (registered.parse_payload)(argv)?;
        Ok(Some(crate::keymap::ActionInvocation { action: action_id, payload }))
    }

    pub fn args_help(&self, id: &ActionId) -> Option<&ActionArgsHelp> {
        self.get(id).map(|a| &a.args_help)
    }

    pub fn validate_keymaps(&self, keymaps: &KeymapRegistry) -> Result<(), KeymapValidationError> {
        // Validation surfaces two common mistakes:
        // 1) A keybinding references an action ID that was never registered.
        // 2) A widget action is bound for a (mode, widget) pair that was never registered via
        //    `.in_mode`, even if `WidgetActionIn<Mode>` is implemented. Rust can't list trait impls
        //    at runtime, so we need this check to catch “implemented the trait but forgot to call
        //    `.in_mode::<Mode>()` during registration”.
        // Plugin actions are unaffected because they have no mode/widget scope.
        for layer in keymaps.layers() {
            self.validate_layer(layer)?;
        }
        Ok(())
    }

    fn validate_layer(&self, layer: &KeymapLayer) -> Result<(), KeymapValidationError> {
        for binding in &layer.bindings {
            let Some(registered) = self.get(&binding.invocation.action) else {
                return Err(KeymapValidationError::UnknownAction {
                    action_id: binding.invocation.action,
                    location: location!(),
                });
            };

            let ActionKind::Widget { contexts, .. } = &registered.kind else {
                continue;
            };

            let found = contexts
                .iter()
                .any(|ctx| ctx.mode == binding.mode && ctx.widget_type == binding.widget_type);
            if !found {
                return Err(KeymapValidationError::UnregisteredWidgetContext {
                    action_id: binding.invocation.action,
                    mode: binding.mode,
                    widget_type: binding.widget_type,
                    location: location!(),
                });
            }
        }
        Ok(())
    }
}
