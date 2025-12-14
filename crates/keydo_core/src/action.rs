use std::any::TypeId;

use snafu::Location;
use snafu::Snafu;
use snafu::ensure;

use crate::Tendril;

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

#[derive(Debug, Clone, Default)]
pub struct ActionMetadata {
    pub title: Option<Tendril>,
    pub description: Option<Tendril>,
    pub category: Option<Tendril>,
}

// TODO: Should title and category be static constants as well?
pub trait KeydoAction: Send + Sync + 'static {
    const ID: &'static str;
    type Payload: Send + Sync + 'static;
    type Target: Send + Sync + 'static;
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

#[derive(Snafu, Debug)]
pub enum RegisterActionError {
    #[snafu(display("ActionId already exists: {action_id:?}"))]
    DuplicateActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
}

pub type WidgetActionHandler = std::sync::Arc<
    dyn Fn(
            &mut dyn crate::tui::widget::KeydoWidget,
            crate::tui::widget::WidgetId,
            &(dyn std::any::Any + Send + Sync),
            &mut crate::tui::widget::WidgetEventContext<'_>,
        ) -> anyhow::Result<()>
        + Send
        + Sync,
>;

pub enum ActionKind {
    Plugin,
    Widget { widget_type: TypeId, handler: WidgetActionHandler },
}

impl std::fmt::Debug for ActionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plugin => f.write_str("ActionKind::Plugin"),
            Self::Widget { widget_type, .. } => f
                .debug_struct("ActionKind::Widget")
                .field("widget_type", widget_type)
                .finish_non_exhaustive(),
        }
    }
}

#[derive(Debug)]
pub struct RegisteredAction {
    pub id: ActionId,
    pub metadata: ActionMetadata,
    pub payload_type: TypeId,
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
            id: id.clone(),
            metadata,
            payload_type: TypeId::of::<A::Payload>(),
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
            id: id.clone(),
            metadata,
            payload_type: TypeId::of::<A::Payload>(),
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
}
