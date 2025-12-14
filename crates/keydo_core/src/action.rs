use std::any::TypeId;
use std::sync::Arc;

use snafu::Location;
use snafu::Snafu;
use snafu::ensure;

use crate::Tendril;
use crate::event::KeydoEvent;
use crate::keymap::PayloadSource;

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

pub trait FromCommandArgs: Sized {
    fn from_command_args(args: &[&str]) -> anyhow::Result<Self>;
}

impl FromCommandArgs for () {
    fn from_command_args(args: &[&str]) -> anyhow::Result<Self> {
        if args.is_empty() {
            Ok(())
        } else {
            Err(anyhow::anyhow!("This action takes no arguments"))
        }
    }
}

impl FromCommandArgs for String {
    fn from_command_args(args: &[&str]) -> anyhow::Result<Self> {
        Ok(args.join(" "))
    }
}

macro_rules! impl_from_command_args_for_int {
    ($($t:ty),* $(,)?) => {
        $(
            impl FromCommandArgs for $t {
                fn from_command_args(args: &[&str]) -> anyhow::Result<Self> {
                    let [value] = args else {
                        return Err(anyhow::anyhow!("Expected exactly one argument"));
                    };
                    value.parse::<Self>().map_err(|e| anyhow::anyhow!("{e}"))
                }
            }
        )*
    };
}

impl_from_command_args_for_int!(u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize);

pub type ActionPayloadParser = fn(&[&str]) -> anyhow::Result<PayloadSource>;

fn parse_payload_for_action<A: KeydoAction>(args: &[&str]) -> anyhow::Result<PayloadSource> {
    if TypeId::of::<A::Payload>() == TypeId::of::<()>() {
        let _ = A::parse_args(args)?;
        return Ok(PayloadSource::Unit);
    }

    let payload = A::parse_args(args)?;
    Ok(PayloadSource::Static(Arc::new(payload)))
}

// TODO: Should title and category be static constants as well?
pub trait KeydoAction: Send + Sync + 'static {
    const ID: &'static str;
    type Payload: FromCommandArgs + Send + Sync + 'static;
    type Target: Send + Sync + 'static;

    fn parse_args(args: &[&str]) -> anyhow::Result<Self::Payload> {
        Self::Payload::from_command_args(args)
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

pub trait WidgetActionIn<M: crate::mode::ScopedMode>: KeydoAction {}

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
    Widget { widget_type: TypeId, handler: WidgetActionHandler },
}

#[derive(Debug)]
pub struct RegisteredAction {
    pub id: ActionId,
    pub metadata: ActionMetadata,
    pub payload_type: TypeId,
    pub parse_payload: ActionPayloadParser,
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
            kind: ActionKind::Plugin,
        };
        self.actions.insert(id, action);
        Ok(())
    }

    pub fn register_widget_action<A>(
        &mut self,
        metadata: ActionMetadata,
        handler: WidgetActionHandler,
    ) -> Result<(), RegisterActionError>
    where
        A: KeydoAction,
        A::Target: WidgetTargetOf,
    {
        let id = ActionId::new(A::ID);
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });

        let action = RegisteredAction {
            id,
            metadata,
            payload_type: TypeId::of::<A::Payload>(),
            parse_payload: parse_payload_for_action::<A>,
            kind: ActionKind::Widget {
                widget_type: TypeId::of::<<A::Target as WidgetTargetOf>::Widget>(),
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

        let mut parts = trimmed.split_whitespace();
        let Some(action_id) = parts.next() else {
            return Ok(None);
        };
        let args: Vec<&str> = parts.collect();

        let Some(action_id) = self.find_id(action_id) else {
            return Err(anyhow::anyhow!("Unknown action: {action_id}"));
        };
        let Some(registered) = self.get(&action_id) else {
            return Err(anyhow::anyhow!("Action resolved to missing registration: {action_id:?}"));
        };

        let payload = (registered.parse_payload)(&args)?;
        Ok(Some(crate::keymap::ActionInvocation { action: action_id, payload }))
    }
}
