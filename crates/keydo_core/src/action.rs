use snafu::{Location, Snafu, ensure};

use crate::Tendril;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ActionId(Tendril);

impl ActionId {
    pub fn new(id: impl Into<Tendril>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ActionMetadata {
    pub title: Option<Tendril>,
    pub description: Option<Tendril>,
    pub category: Option<Tendril>,
}

pub type ActionHandler = Box<dyn Fn(&mut crate::event::EventContext) + Send + Sync + 'static>;

pub struct RegisteredAction {
    pub id: ActionId,
    pub metadata: ActionMetadata,
    pub(crate) handler: ActionHandler,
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

#[derive(Default)]
pub struct ActionRegistry {
    actions: ahash::AHashMap<ActionId, RegisteredAction>,
}

impl ActionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &mut self,
        id: ActionId,
        metadata: ActionMetadata,
        handler: impl Fn(&mut crate::event::EventContext) + Send + Sync + 'static,
    ) -> Result<(), RegisterActionError> {
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });

        let action = RegisteredAction { id: id.clone(), metadata, handler: Box::new(handler) };
        self.actions.insert(id, action);
        Ok(())
    }

    pub fn get(&self, id: &ActionId) -> Option<&RegisteredAction> {
        self.actions.get(id)
    }

    pub fn invoke(&self, id: &ActionId, ctx: &mut crate::event::EventContext) -> bool {
        let Some(action) = self.actions.get(id) else {
            return false;
        };
        (action.handler)(ctx);
        true
    }
}
