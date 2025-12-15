use std::any::TypeId;
use std::sync::Arc;

use snafu::Location;
use snafu::Snafu;
use snafu::ensure;

use crate::Tendril;
use crate::event::KeydoEvent;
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

// TODO: Should title and category be static constants as well?
pub trait KeydoAction: Send + Sync + 'static {
    const ID: &'static str;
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
    Widget { widget_type: TypeId, mode: ModeId, handler: WidgetActionHandler },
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

    pub fn register_plugin_action<A: PluginAction>(
        &mut self,
        metadata: ActionMetadata,
    ) -> Result<(), RegisterActionError> {
        let id = ActionId::new(A::ID);
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });

        let action = RegisteredAction {
            id,
            metadata,
            payload_type: TypeId::of::<A::Payload>(),
            parse_payload: parse_payload_for_action::<A>,
            args_help: <A::Payload as ActionArgs>::help(),
            kind: ActionKind::Plugin,
        };
        self.actions.insert(id, action);
        Ok(())
    }

    pub fn register_widget_action<A, M>(
        &mut self,
        metadata: ActionMetadata,
        handler: WidgetActionHandler,
    ) -> Result<(), RegisterActionError>
    where
        A: KeydoAction,
        A: WidgetActionIn<M>,
        A::Target: WidgetTargetOf,
        M: Mode,
    {
        let id = ActionId::new(A::ID);
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });
        let mode_id = ModeId::new(M::ID);

        let action = RegisteredAction {
            id,
            metadata,
            payload_type: TypeId::of::<A::Payload>(),
            parse_payload: parse_payload_for_action::<A>,
            args_help: <A::Payload as ActionArgs>::help(),
            kind: ActionKind::Widget {
                widget_type: TypeId::of::<<A::Target as WidgetTargetOf>::Widget>(),
                mode: mode_id,
                handler,
            },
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
}
