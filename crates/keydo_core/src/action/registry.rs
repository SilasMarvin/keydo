use std::any::TypeId;
use std::collections::HashSet;
use std::sync::Arc;

use ahash::AHashMap;
use serde::Deserialize;
use serde::Serialize;
use shlex;
use snafu::ensure;
use tracing::warn;

use crate::action::ActionParams;
use crate::action::ActionParamsDecoder;
use crate::action::ActionParamsHelp;
use crate::action::ActionParamsParser;
use crate::action::KeydoAction;
use crate::action::PluginTargetOf;
use crate::action::WidgetTargetOf;
use crate::action::decode_params_for_action;
use crate::action::errors::ConflictingWidgetTypeSnafu;
use crate::action::errors::DuplicateActionIdSnafu;
use crate::action::errors::DuplicateWidgetBindingSnafu;
use crate::action::errors::KeymapValidationError;
use crate::action::errors::MissingWidgetBindingsSnafu;
use crate::action::errors::RegisterActionError;
use crate::action::errors::UnknownActionSnafu;
use crate::action::errors::UnregisteredWidgetBindingSnafu;
use crate::action::metadata::ActionId;
use crate::action::metadata::ActionMetadata;
use crate::action::metadata::parse_params_for_action;
use crate::action::search::ActionSearch;
use crate::action::search::ActionSearchResult;
use crate::keymap::KeySequenceToken;
use crate::keymap::KeymapRegistry;
use crate::keymap::dangerous_chord_reason;
use crate::mode::ModeId;

pub struct WidgetActionRegistration {
    pub register: fn(&mut ActionRegistryBuilder) -> anyhow::Result<()>,
}

inventory::collect!(WidgetActionRegistration);

#[derive(Clone)]
pub struct WidgetActionHandler(
    pub  Arc<
        dyn Fn(
                &mut dyn crate::tui::widget::FocusWidget,
                crate::tui::widget::WidgetId,
                &(dyn std::any::Any + Send + Sync),
                &mut crate::tui::widget::InputContext<'_>,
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
                &mut dyn crate::tui::widget::FocusWidget,
                crate::tui::widget::WidgetId,
                &(dyn std::any::Any + Send + Sync),
                &mut crate::tui::widget::InputContext<'_>,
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
    Widget { handler: WidgetActionHandler, bindings: Vec<WidgetActionBinding> },
}

/// How a widget action selects its target widget.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum WidgetDispatch {
    /// Use the currently focused widget (default). Errors if none or context mismatch.
    Focused,
    /// Use the main/root widget.
    Main,
    /// Walk the focus stack from most-recent to oldest; pick the first that matches
    /// the registered widget type/mode. Errors if none match.
    FocusStackMostRecent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WidgetActionBinding {
    pub widget_type: TypeId,
    pub mode: Option<ModeId>,
}

#[derive(Debug)]
pub struct RegisteredAction {
    pub id: ActionId,
    pub metadata: ActionMetadata,
    pub params_type: TypeId,
    pub parse_params: ActionParamsParser,
    pub decode_params: ActionParamsDecoder,
    pub args_help: ActionParamsHelp,
    pub kind: ActionKind,
    // TODO: Move this / think through this? -- Should this be an optional argument in the register
    // wedget action path?
    //
    // For widget actions, dispatch is the method by which the widget that should handle the action
    // is found. When dispatching actions, we allow for optionally specifying the dispatch method
    // defaulting to this default
    pub dispatch: Option<WidgetDispatch>,
}

impl RegisteredAction {
    pub fn kind(&self) -> &ActionKind {
        &self.kind
    }
}

pub struct ActionRegistryBuilder {
    actions: AHashMap<ActionId, RegisteredAction>,
    pub default_widget_dispatch: WidgetDispatch,
    inventory_registered: bool,
}

impl ActionRegistryBuilder {
    pub fn new() -> Self {
        Self {
            actions: AHashMap::new(),
            default_widget_dispatch: WidgetDispatch::Focused,
            inventory_registered: false,
        }
    }

    pub fn register_plugin_action<A>(&mut self) -> Result<(), RegisterActionError>
    where
        A: crate::action::KeydoAction,
        A::Target: PluginTargetOf,
    {
        let id = ActionId::new(A::ID);
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });

        let action = RegisteredAction {
            id,
            metadata: ActionMetadata::from_action::<A>(),
            params_type: TypeId::of::<A::Params>(),
            parse_params: parse_params_for_action::<A>,
            decode_params: decode_params_for_action::<A>,
            args_help: <A::Params as ActionParams>::help(),
            kind: ActionKind::Plugin,
            dispatch: None,
        };
        self.actions.insert(id, action);
        Ok(())
    }

    pub fn register_widget_action<A>(
        &mut self,
        handler: WidgetActionHandler,
        bindings: Vec<WidgetActionBinding>,
    ) -> Result<(), RegisterActionError>
    where
        A: KeydoAction,
        A::Target: WidgetTargetOf,
    {
        let id = ActionId::new(A::ID);
        ensure!(!self.actions.contains_key(&id), DuplicateActionIdSnafu { action_id: id });
        ensure!(!bindings.is_empty(), MissingWidgetBindingsSnafu { action_id: id });

        let widget_type = bindings[0].widget_type;
        for ctx in &bindings {
            ensure!(ctx.widget_type == widget_type, ConflictingWidgetTypeSnafu { action_id: id });
        }

        let mut seen = HashSet::new();
        for ctx in &bindings {
            ensure!(
                seen.insert((ctx.mode, ctx.widget_type)),
                DuplicateWidgetBindingSnafu { action_id: id, mode: ctx.mode }
            );
        }

        let action = RegisteredAction {
            id,
            metadata: ActionMetadata::from_action::<A>(),
            params_type: TypeId::of::<A::Params>(),
            parse_params: parse_params_for_action::<A>,
            decode_params: decode_params_for_action::<A>,
            args_help: <A::Params as ActionParams>::help(),
            kind: ActionKind::Widget { handler, bindings },
            dispatch: Some(self.default_widget_dispatch),
        };

        self.actions.insert(id, action);
        Ok(())
    }

    /// Registers all widget actions submitted via inventory. Safe to call multiple times.
    pub fn register_inventory_widget_actions(&mut self) -> anyhow::Result<()> {
        if self.inventory_registered {
            return Ok(());
        }
        for registration in crate::action::__inventory::iter::<WidgetActionRegistration> {
            (registration.register)(self)?;
        }
        self.inventory_registered = true;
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
        // TODO: add search options for dispatch relevance (focused-first, main-first,
        // focus-stack-most-recent) so discovery can surface the most likely-targetable
        // actions without hiding others.
        self.search.search_actions(&self.actions, query, limit)
    }

    pub fn parse_command_line(
        &self,
        input: &str,
    ) -> anyhow::Result<Option<crate::action::ActionInvocation>> {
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

        let params = (registered.parse_params)(argv)?;
        Ok(Some(crate::action::ActionInvocation {
            action: action_id,
            params,
            dispatch: registered.dispatch,
        }))
    }

    pub fn args_help(&self, id: &ActionId) -> Option<&ActionParamsHelp> {
        self.get(id).map(|a| &a.args_help)
    }

    pub fn validate_keymaps(&self, keymaps: &KeymapRegistry) -> Result<(), KeymapValidationError> {
        // Validation surfaces two common mistakes:
        // 1) A keybinding references an action ID that was never registered.
        // 2) A widget action is bound for a (mode, widget) pair that was never registered via the
        //    inventory-driven registration macro, even if `WidgetActionIn<Mode>` is implemented.
        for layer in keymaps.layers() {
            for binding in &layer.bindings {
                for token in &binding.sequence.0 {
                    let KeySequenceToken::Chord(chord) = token else {
                        continue;
                    };
                    if let Some(reason) = dangerous_chord_reason(chord) {
                        match &binding.invocation {
                            crate::keymap::BindingInvocation::Action(invocation) => {
                                warn!(
                                    layer = ?layer.id,
                                    action = ?invocation.action,
                                    chord = ?chord,
                                    "{reason}"
                                );
                            }
                            crate::keymap::BindingInvocation::Inline(_) => {
                                warn!(
                                    layer = ?layer.id,
                                    action = "inline",
                                    chord = ?chord,
                                    "{reason}"
                                );
                            }
                        }
                    }
                }

                if let crate::keymap::BindingInvocation::Action(invocation) = &binding.invocation {
                    let action_id = &invocation.action;
                    if !self.actions.contains_key(action_id) {
                        return UnknownActionSnafu { action_id: *action_id }.fail();
                    }

                    if let Some(registered) = self.actions.get(action_id) {
                        if let ActionKind::Widget { bindings, .. } = &registered.kind {
                            let widget_type = binding.widget_type;
                            let mode = binding.mode;
                            let found = bindings.iter().any(|ctx| {
                                ctx.widget_type == widget_type
                                    && (ctx.mode.is_none() || ctx.mode == Some(mode))
                            });
                            if !found {
                                return UnregisteredWidgetBindingSnafu {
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
        }

        Ok(())
    }
}

// Some control-key chords are collapsed by terminals into non-modified key codes, which makes
// them effectively unbindable (or indistinguishable from another key). Keep this list small and
// warn early so users are not surprised when a binding never fires.

// TODO: Add a few more sanity tests here
#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Arc;

    use crate::action::ActionRegistryBuilder;
    use crate::action::KeydoAction;
    use crate::action::WidgetActionBinding;
    use crate::action::WidgetActionHandler;
    use crate::action::WidgetTarget;
    use crate::keymap::KeymapRegistry;
    use crate::keymap::LayerId;
    use crate::mode::Mode;
    use crate::tui::widget::FocusRenderContext;
    use crate::tui::widget::FocusWidget;

    struct TestWidget;

    impl FocusWidget for TestWidget {
        fn render(
            &mut self,
            _area: ratatui::layout::Rect,
            _buf: &mut ratatui::buffer::Buffer,
            _ctx: &FocusRenderContext,
        ) {
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    struct TestMode;

    impl Mode for TestMode {
        const ID: &'static str = "test.mode";
        const TITLE: &'static str = "Test Mode";
        const DESCRIPTION: &'static str = "Test mode for any-mode bindings.";
        type Widget = TestWidget;
    }

    struct TestAction;

    impl KeydoAction for TestAction {
        const ID: &'static str = "test.action";
        const TITLE: &'static str = "Test Action";
        const DESCRIPTION: &'static str = "Test action for any-mode bindings.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = WidgetTarget<TestWidget>;
    }

    impl crate::action::WidgetActionIn<TestMode> for TestAction {}

    #[test]
    fn any_mode_binding_allows_keymap_validation() {
        let handler = WidgetActionHandler(Arc::new(|_, _, _, _| Ok(())));
        let mut builder = ActionRegistryBuilder::new();
        builder
            .register_widget_action::<TestAction>(
                handler,
                vec![WidgetActionBinding { widget_type: TypeId::of::<TestWidget>(), mode: None }],
            )
            .unwrap();
        let registry = builder.finish().unwrap();

        let mut keymaps = KeymapRegistry::new();
        keymaps
            .push_layer(LayerId::new("test"), 0)
            .bind::<TestMode>()
            .action::<TestAction>()
            .keys("a");

        registry.validate_keymaps(&keymaps).unwrap();
    }
}
