use std::any::TypeId;
use std::collections::HashSet;
use std::sync::Arc;

use ahash::AHashMap;
use shlex;
use snafu::ensure;

use crate::action::ActionArgsHelp;
use crate::action::ActionArgsTrait;
use crate::action::ActionPayloadParser;
use crate::action::KeydoAction;
use crate::action::WidgetTargetOf;
use crate::action::errors::ConflictingWidgetTypeSnafu;
use crate::action::errors::DuplicateActionIdSnafu;
use crate::action::errors::DuplicateWidgetContextSnafu;
use crate::action::errors::KeymapValidationError;
use crate::action::errors::MissingWidgetContextsSnafu;
use crate::action::errors::RegisterActionError;
use crate::action::errors::UnknownActionSnafu;
use crate::action::errors::UnregisteredWidgetContextSnafu;
use crate::action::metadata::ActionId;
use crate::action::metadata::ActionMetadata;
use crate::action::metadata::parse_payload_for_action;
use crate::action::search::ActionSearch;
use crate::action::search::ActionSearchResult;
use crate::keymap::KeymapRegistry;
use crate::mode::ModeId;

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

pub struct ActionRegistryBuilder {
    actions: AHashMap<ActionId, RegisteredAction>,
}

impl ActionRegistryBuilder {
    pub fn new() -> Self {
        Self { actions: AHashMap::new() }
    }

    pub fn register_plugin_action<A: crate::action::PluginAction>(
        &mut self,
    ) -> Result<(), RegisterActionError> {
        let id = ActionId::new(A::ID);
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });

        let action = RegisteredAction {
            id,
            metadata: ActionMetadata::from_action::<A>(),
            payload_type: TypeId::of::<A::Payload>(),
            parse_payload: parse_payload_for_action::<A>,
            args_help: <A::Payload as ActionArgsTrait>::help(),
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
            args_help: <A::Payload as ActionArgsTrait>::help(),
            kind: ActionKind::Widget { handler, contexts },
        };

        self.actions.insert(id, action);
        Ok(())
    }

    pub fn finish(self) -> anyhow::Result<ActionRegistry> {
        let search = ActionSearch::build(&self.actions)?;
        Ok(ActionRegistry { actions: self.actions, search })
    }
}

pub struct ActionRegistry {
    actions: AHashMap<ActionId, RegisteredAction>,
    search: ActionSearch,
}

impl ActionRegistry {
    pub fn get(&self, id: &ActionId) -> Option<&RegisteredAction> {
        self.actions.get(id)
    }

    pub fn find_id(&self, id: &str) -> Option<ActionId> {
        self.actions.get(id).map(|a| a.id)
    }

    pub fn search_actions<'a>(
        &'a self,
        query: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<ActionSearchResult<'a>>> {
        self.search.search_actions(&self.actions, query, limit)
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
        //    so we have to validate ourselves.
        for layer in keymaps.layers() {
            for binding in &layer.bindings {
                let action_id = &binding.invocation.action;
                if !self.actions.contains_key(action_id) {
                    return UnknownActionSnafu { action_id: *action_id }.fail();
                }

                if let Some(registered) = self.actions.get(action_id) {
                    if let ActionKind::Widget { contexts, .. } = &registered.kind {
                        let widget_type = binding.widget_type;
                        let mode = binding.mode;
                        let found = contexts
                            .iter()
                            .any(|ctx| ctx.widget_type == widget_type && ctx.mode == mode);
                        if !found {
                            return UnregisteredWidgetContextSnafu {
                                action_id: *action_id,
                                mode,
                                widget_type,
                            }
                            .fail();
                        }
                    }
                }
            }
        }

        Ok(())
    }
}
