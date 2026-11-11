use std::any::TypeId;
use std::collections::HashSet;
use std::sync::Arc;

use ahash::AHashMap;
use shlex;
use snafu::Location;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;
use tracing::warn;

use crate::action::ActionParams;
use crate::action::ActionParamsDecoder;
use crate::action::ActionParamsHelp;
use crate::action::ActionParamsParser;
use crate::action::KeydoAction;
use crate::action::PluginTargetOf;
use crate::action::WidgetTargetOf;
use crate::action::decode_params_for_action;
use crate::action::metadata::ActionId;
use crate::action::metadata::ActionMetadata;
use crate::action::metadata::ActionParamsError;
use crate::action::metadata::decode_no_params;
use crate::action::metadata::parse_no_params;
use crate::action::metadata::parse_params_for_action;
use crate::action::search::ActionSearch;
use crate::action::search::ActionSearchError;
use crate::action::search::ActionSearchResult;
use crate::attachment::AttachmentActionHandler;
use crate::attachment::AttachmentId;
use crate::attachment::AttachmentTargetOf;

type WidgetActionFn = Arc<
    dyn Fn(
            &mut dyn crate::tui::widget::Focusable,
            crate::tui::widget::WidgetId,
            &(dyn std::any::Any + Send + Sync),
            &mut dyn crate::context::ExecutionContext,
        ) -> anyhow::Result<crate::action::ErasedWidgetActionOutcome>
        + Send
        + Sync,
>;
use crate::context::ExecutionContextInner;
use crate::keymap::InlineActionHandler;
use crate::keymap::KeyScope;
use crate::keymap::KeySequenceToken;
use crate::keymap::KeymapRegistry;
use crate::keymap::dangerous_chord_reason;
use crate::mode::ModeId;
use crate::window::FocusId;

#[derive(Snafu, Debug)]
#[snafu(visibility(pub))]
pub enum RegisterActionError {
    #[snafu(display("ActionId already exists: {action_id:?}"))]
    DuplicateActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Widget action registered without any bindings: {action_id:?}"))]
    MissingWidgetBindings {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Widget action has bindings with conflicting widget types: {action_id:?}"))]
    ConflictingWidgetType {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Duplicate widget binding for {action_id:?} in mode {mode:?}"))]
    DuplicateWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: Option<ModeId>,
    },
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub))]
pub enum ActionRegistryError {
    #[snafu(transparent)]
    Register { source: RegisterActionError },

    #[snafu(display("Invalid command line: {input}"))]
    InvalidCommandLine {
        #[snafu(implicit)]
        location: Location,
        input: String,
    },

    #[snafu(display("Unknown action: {action}"))]
    UnknownAction {
        #[snafu(implicit)]
        location: Location,
        action: String,
    },

    #[snafu(display("Action resolved to missing registration: {action:?}"))]
    MissingRegistration {
        #[snafu(implicit)]
        location: Location,
        action: ActionId,
    },

    #[snafu(display("Failed to parse action params: {source}"))]
    ParseParams {
        #[snafu(implicit)]
        location: Location,
        source: ActionParamsError,
    },

    #[snafu(display("Failed to build action search index: {source}"))]
    BuildSearch {
        #[snafu(implicit)]
        location: Location,
        source: ActionSearchError,
    },

    #[snafu(transparent)]
    Search { source: ActionSearchError },
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub))]
pub enum KeymapValidationError {
    #[snafu(display("Keybinding references unknown action: {action_id:?}"))]
    UnknownActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Action {action_id:?} bound in {scope:?} but not registered there"))]
    UnregisteredWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        scope: KeyScope,
    },
}

pub struct WidgetActionRegistration {
    pub register: fn(&mut ActionRegistryBuilder) -> Result<(), ActionRegistryError>,
}

inventory::collect!(WidgetActionRegistration);

#[derive(Clone)]
pub struct WidgetActionHandler(pub WidgetActionFn);

impl std::fmt::Debug for WidgetActionHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WidgetActionHandler(..)")
    }
}

impl std::ops::Deref for WidgetActionHandler {
    type Target = Arc<
        dyn Fn(
                &mut dyn crate::tui::widget::Focusable,
                crate::tui::widget::WidgetId,
                &(dyn std::any::Any + Send + Sync),
                &mut dyn crate::context::ExecutionContext,
            ) -> anyhow::Result<crate::action::ErasedWidgetActionOutcome>
            + Send
            + Sync,
    >;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub enum ActionKind {
    Plugin {
        owner: TypeId,
        owner_name: &'static str,
    },
    Widget {
        handler: WidgetActionHandler,
        bindings: Vec<WidgetActionBinding>,
    },
    Attachment {
        handler: AttachmentActionHandler,
        attachment_type: TypeId,
    },
    /// A closure a config registered; it runs against the window it is dispatched to.
    Inline {
        handler: InlineActionHandler,
    },
}

/// What a config calls a closure it registers as an action.
#[derive(Debug, Clone, Copy)]
pub struct InlineAction {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub category: &'static str,
}

/// A registered inline action, for `KeyBindingBuilder::inline_action` to bind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InlineActionId(ActionId);

impl InlineActionId {
    pub fn action_id(self) -> ActionId {
        self.0
    }
}

impl std::fmt::Debug for ActionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plugin { owner_name, .. } => f.debug_tuple("Plugin").field(owner_name).finish(),
            Self::Widget { handler, bindings } => f
                .debug_struct("Widget")
                .field("handler", handler)
                .field("bindings", bindings)
                .finish(),
            Self::Attachment { handler, .. } => {
                f.debug_struct("Attachment").field("handler", handler).finish()
            }
            Self::Inline { .. } => f.write_str("Inline(..)"),
        }
    }
}

impl ActionKind {
    pub fn is_plugin(&self) -> bool {
        matches!(self, Self::Plugin { .. })
    }

    /// Whether it runs on a widget, directly or through one of its attachments.
    pub fn is_widget(&self) -> bool {
        matches!(self, Self::Widget { .. } | Self::Attachment { .. })
    }
}

#[cfg(test)]
mod debug_tests {
    use super::*;

    #[test]
    fn plugin_debug_emits_owner_name() {
        let kind =
            ActionKind::Plugin { owner: TypeId::of::<()>(), owner_name: "my_crate::MyPlugin" };
        let dbg = format!("{kind:?}");
        assert!(dbg.contains("my_crate::MyPlugin"), "got {dbg}");
        assert!(dbg.contains("Plugin"), "got {dbg}");
    }
}

/// How a widget action selects its target widget.
#[derive(Debug, Clone, Copy)]
pub enum WidgetDispatch {
    /// Use the currently focused widget (default). Errors if none or context mismatch.
    Focused,
    /// Use the main/root widget.
    Main,
    /// Walk the focus stack from most-recent to oldest; pick the first that matches
    /// the registered widget type/mode. Errors if none match.
    FocusStackMostRecent,
    /// Use this widget. Errors if it is gone.
    Widget(FocusId),
    /// Use this attachment. Errors if it is gone.
    Attachment(AttachmentId),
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
    pub searchable: bool,
    // TODO: Move this / think through this? -- Should this be an optional argument in the register
    // wedget action path?
    //
    // For widget actions, dispatch is the method by which the widget that should handle the action
    // is found. When dispatching actions, we allow for optionally specifying the dispatch method
    // defaulting to this default
    pub dispatch: Option<WidgetDispatch>,
}

pub struct ActionRegistryBuilder {
    actions: AHashMap<ActionId, RegisteredAction>,
    pub default_widget_dispatch: WidgetDispatch,
    inventory_registered: bool,
}

impl Default for ActionRegistryBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionRegistryBuilder {
    pub fn new() -> Self {
        Self {
            actions: AHashMap::new(),
            default_widget_dispatch: WidgetDispatch::Focused,
            inventory_registered: false,
        }
    }

    pub fn register_plugin_action<A>(&mut self) -> Result<(), ActionRegistryError>
    where
        A: crate::action::KeydoAction,
        A::Target: PluginTargetOf,
    {
        let id = ActionId::new(A::ID);
        if self.actions.contains_key(&id) {
            return Err(ActionRegistryError::Register {
                source: RegisterActionError::DuplicateActionId {
                    location: location!(),
                    action_id: id,
                },
            });
        }

        let owner: TypeId = TypeId::of::<<A::Target as PluginTargetOf>::Plugin>();
        let owner_name: &'static str =
            std::any::type_name::<<A::Target as PluginTargetOf>::Plugin>();

        let action = RegisteredAction {
            id,
            metadata: ActionMetadata::from_action::<A>(),
            params_type: TypeId::of::<A::Params>(),
            parse_params: parse_params_for_action::<A>,
            decode_params: decode_params_for_action::<A>,
            args_help: <A::Params as ActionParams>::help(),
            kind: ActionKind::Plugin { owner, owner_name },
            searchable: A::SEARCHABLE,
            dispatch: None,
        };
        self.actions.insert(id, action);
        Ok(())
    }

    pub fn register_widget_action<A>(
        &mut self,
        handler: WidgetActionHandler,
        bindings: Vec<WidgetActionBinding>,
    ) -> Result<(), ActionRegistryError>
    where
        A: KeydoAction,
        A::Target: WidgetTargetOf,
    {
        let id = ActionId::new(A::ID);
        if self.actions.contains_key(&id) {
            return Err(ActionRegistryError::Register {
                source: RegisterActionError::DuplicateActionId {
                    location: location!(),
                    action_id: id,
                },
            });
        }
        if bindings.is_empty() {
            return Err(ActionRegistryError::Register {
                source: RegisterActionError::MissingWidgetBindings {
                    location: location!(),
                    action_id: id,
                },
            });
        }

        let widget_type = bindings[0].widget_type;
        for ctx in &bindings {
            if ctx.widget_type != widget_type {
                return Err(ActionRegistryError::Register {
                    source: RegisterActionError::ConflictingWidgetType {
                        location: location!(),
                        action_id: id,
                    },
                });
            }
        }

        let mut seen = HashSet::new();
        for ctx in &bindings {
            if !seen.insert((ctx.mode, ctx.widget_type)) {
                return Err(ActionRegistryError::Register {
                    source: RegisterActionError::DuplicateWidgetBinding {
                        location: location!(),
                        action_id: id,
                        mode: ctx.mode,
                    },
                });
            }
        }

        let action = RegisteredAction {
            id,
            metadata: ActionMetadata::from_action::<A>(),
            params_type: TypeId::of::<A::Params>(),
            parse_params: parse_params_for_action::<A>,
            decode_params: decode_params_for_action::<A>,
            args_help: <A::Params as ActionParams>::help(),
            kind: ActionKind::Widget { handler, bindings },
            searchable: A::SEARCHABLE,
            dispatch: Some(self.default_widget_dispatch),
        };

        self.actions.insert(id, action);
        Ok(())
    }

    pub fn register_attachment_action<A>(
        &mut self,
        handler: AttachmentActionHandler,
    ) -> Result<(), ActionRegistryError>
    where
        A: KeydoAction,
        A::Target: AttachmentTargetOf,
    {
        let id = ActionId::new(A::ID);
        if self.actions.contains_key(&id) {
            return Err(ActionRegistryError::Register {
                source: RegisterActionError::DuplicateActionId {
                    location: location!(),
                    action_id: id,
                },
            });
        }
        let attachment_type = TypeId::of::<<A::Target as AttachmentTargetOf>::Attachment>();
        let action = RegisteredAction {
            id,
            metadata: ActionMetadata::from_action::<A>(),
            params_type: TypeId::of::<A::Params>(),
            parse_params: parse_params_for_action::<A>,
            decode_params: decode_params_for_action::<A>,
            args_help: <A::Params as ActionParams>::help(),
            kind: ActionKind::Attachment { handler, attachment_type },
            searchable: A::SEARCHABLE,
            dispatch: Some(self.default_widget_dispatch),
        };
        self.actions.insert(id, action);
        Ok(())
    }

    /// Registers `handler` under `action`'s id, so it can be bound, searched for and run by name.
    pub fn register_inline_action<F>(
        &mut self,
        action: InlineAction,
        handler: F,
    ) -> Result<InlineActionId, ActionRegistryError>
    where
        F: for<'ctx> Fn(&mut ExecutionContextInner<'ctx>) -> anyhow::Result<()>
            + Send
            + Sync
            + 'static,
    {
        let id = ActionId::new(action.id);
        if self.actions.contains_key(&id) {
            return Err(ActionRegistryError::Register {
                source: RegisterActionError::DuplicateActionId {
                    location: location!(),
                    action_id: id,
                },
            });
        }

        let registered = RegisteredAction {
            id,
            metadata: ActionMetadata {
                title: action.title.trim().into(),
                description: action.description.trim().into(),
                category: action.category.trim().into(),
            },
            params_type: TypeId::of::<()>(),
            parse_params: parse_no_params,
            decode_params: decode_no_params,
            args_help: <() as ActionParams>::help(),
            kind: ActionKind::Inline { handler: Arc::new(handler) },
            searchable: true,
            dispatch: None,
        };
        self.actions.insert(id, registered);
        Ok(InlineActionId(id))
    }

    /// Registers all widget actions submitted via inventory. Safe to call multiple times.
    pub fn register_inventory_widget_actions(&mut self) -> Result<(), ActionRegistryError> {
        if self.inventory_registered {
            return Ok(());
        }
        for registration in crate::action::__inventory::iter::<WidgetActionRegistration> {
            (registration.register)(self)?;
        }
        self.inventory_registered = true;
        Ok(())
    }

    pub fn finish(self) -> Result<ActionRegistry, ActionRegistryError> {
        let search = ActionSearch::build(&self.actions).context(BuildSearchSnafu)?;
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

    pub fn actions(&self) -> impl Iterator<Item = &RegisteredAction> {
        self.actions.values()
    }

    pub fn searchable_actions(&self) -> impl Iterator<Item = &RegisteredAction> {
        self.actions.values().filter(|action| action.searchable)
    }

    pub fn find_id(&self, id: &str) -> Option<ActionId> {
        self.actions.get(id).map(|a| a.id)
    }

    pub fn search_actions<'a>(
        &'a self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<ActionSearchResult<'a>>, ActionRegistryError> {
        // TODO: add search options for dispatch relevance (focused-first, main-first,
        // focus-stack-most-recent) so discovery can surface the most likely-targetable
        // actions without hiding others.
        Ok(self.search.search_actions(&self.actions, query, limit)?)
    }

    pub fn parse_command_line(
        &self,
        input: &str,
    ) -> Result<Option<crate::action::ActionInvocation>, ActionRegistryError> {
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

        let argv = shlex::split(trimmed)
            .context(InvalidCommandLineSnafu { input: trimmed.to_string() })?;
        let Some((action_id, argv)) = argv.split_first() else {
            return Ok(None);
        };

        let Some(action_id) = self.find_id(action_id.as_str()) else {
            return UnknownActionSnafu { action: action_id.to_string() }.fail();
        };
        let Some(registered) = self.get(&action_id) else {
            return MissingRegistrationSnafu { action: action_id }.fail();
        };

        let params = (registered.parse_params)(argv).context(ParseParamsSnafu)?;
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
                        return UnknownActionIdSnafu { action_id: *action_id }.fail();
                    }

                    let found =
                        match (self.actions.get(action_id).map(|it| &it.kind), binding.scope) {
                            (
                                Some(ActionKind::Widget { bindings, .. }),
                                KeyScope::Mode { widget_type, mode },
                            ) => bindings.iter().any(|ctx| {
                                ctx.widget_type == widget_type
                                    && (ctx.mode.is_none() || ctx.mode == Some(mode))
                            }),
                            (
                                Some(ActionKind::Attachment { attachment_type, .. }),
                                KeyScope::Attachment { attachment_type: bound, .. },
                            ) => *attachment_type == bound,
                            (
                                Some(ActionKind::Plugin { .. } | ActionKind::Inline { .. }) | None,
                                _,
                            ) => true,
                            (
                                Some(ActionKind::Widget { .. } | ActionKind::Attachment { .. }),
                                _,
                            ) => false,
                        };
                    if !found {
                        return UnregisteredWidgetBindingSnafu {
                            action_id: *action_id,
                            scope: binding.scope,
                        }
                        .fail();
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

    use crate::action::ActionId;
    use crate::action::ActionKind;
    use crate::action::ActionRegistryBuilder;
    use crate::action::InlineAction;
    use crate::action::KeydoAction;
    use crate::action::PluginTarget;
    use crate::action::RegisterActionError;
    use crate::action::WidgetActionBinding;
    use crate::action::WidgetActionHandler;
    use crate::action::WidgetTarget;
    use crate::action::registry::ActionRegistryError;
    use crate::keymap::BindingInvocation;
    use crate::keymap::KeymapRegistry;
    use crate::keymap::LayerId;
    use crate::keymap::ParamsSource;
    use crate::mode::register_mode;
    use crate::plugin::Plugin;
    use crate::tui::widget::CurrentWidgetContext;
    use crate::tui::widget::Focusable;
    use crate::tui::widget::Renderable;
    use crate::tui::widget::ViewContext;

    #[derive(Default)]
    struct TestWidget;

    impl Renderable for TestWidget {
        fn render(
            &mut self,
            _area: ratatui::layout::Rect,
            _buf: &mut ratatui::buffer::Buffer,
            _ctx: &ViewContext,
            _current_widget_context: CurrentWidgetContext,
        ) {
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    impl Focusable for TestWidget {}

    struct TestMode;

    register_mode! {
        TestMode {
            const ID: &'static str = "test.mode";
            const TITLE: &'static str = "Test Mode";
            const DESCRIPTION: &'static str = "Test mode for any-mode bindings.";
            type Widget = TestWidget;
        }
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
        let handler = WidgetActionHandler(Arc::new(|_, _, _, _| {
            Ok(crate::action::ErasedWidgetActionOutcome::Done)
        }));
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

    struct PluginA;
    impl Plugin for PluginA {}

    struct PluginB;
    impl Plugin for PluginB {}

    struct PluginAAction;
    impl KeydoAction for PluginAAction {
        const ID: &'static str = "test.plugin_a.action";
        const TITLE: &'static str = "Plugin A Action";
        const DESCRIPTION: &'static str = "Owned by PluginA";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<PluginA>;
    }

    struct PluginBAction;
    impl KeydoAction for PluginBAction {
        const ID: &'static str = "test.plugin_b.action";
        const TITLE: &'static str = "Plugin B Action";
        const DESCRIPTION: &'static str = "Owned by PluginB";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<PluginB>;
    }

    #[test]
    fn register_plugin_action_stores_owner_type_id_and_name() {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_plugin_action::<PluginAAction>().unwrap();
        builder.register_plugin_action::<PluginBAction>().unwrap();
        let registry = builder.finish().unwrap();

        let a = registry.get(&ActionId::new("test.plugin_a.action")).unwrap();
        match &a.kind {
            ActionKind::Plugin { owner, owner_name } => {
                assert_eq!(*owner, TypeId::of::<PluginA>());
                assert!(owner_name.contains("PluginA"), "got {owner_name:?}");
            }
            other => panic!("expected Plugin, got {other:?}"),
        }

        let b = registry.get(&ActionId::new("test.plugin_b.action")).unwrap();
        match &b.kind {
            ActionKind::Plugin { owner, owner_name } => {
                assert_eq!(*owner, TypeId::of::<PluginB>());
                assert!(owner_name.contains("PluginB"), "got {owner_name:?}");
            }
            other => panic!("expected Plugin, got {other:?}"),
        }
    }

    const GREET: InlineAction = InlineAction {
        id: "test.greet",
        title: "Greet",
        description: "Says hello.",
        category: "test",
    };

    #[test]
    fn an_inline_action_is_found_by_search_and_run_by_name_with_no_arguments() {
        let mut builder = ActionRegistryBuilder::new();
        let greet = builder.register_inline_action(GREET, |_| Ok(())).unwrap();
        let registry = builder.finish().unwrap();

        let registered = registry.get(&greet.action_id()).expect("registered");
        assert!(matches!(registered.kind, ActionKind::Inline { .. }));
        assert_eq!(registered.metadata.title.as_str(), "Greet");
        let found = registry.search_actions("greet", 10).unwrap();
        assert!(found.iter().any(|result| result.action.id == greet.action_id()));

        let invocation = registry.parse_command_line("test.greet").unwrap().expect("an action");
        assert_eq!(invocation.action, greet.action_id());
        assert!(matches!(invocation.params, ParamsSource::Unit));
        assert!(registry.parse_command_line("test.greet loudly").is_err(), "it takes no arguments");
    }

    #[test]
    fn an_inline_action_cannot_take_an_id_that_is_registered() {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_plugin_action::<PluginAAction>().unwrap();
        builder.register_inline_action(GREET, |_| Ok(())).unwrap();

        let again = builder.register_inline_action(GREET, |_| Ok(()));
        let taken = builder
            .register_inline_action(InlineAction { id: PluginAAction::ID, ..GREET }, |_| Ok(()));

        for refused in [again, taken] {
            assert!(matches!(
                refused,
                Err(ActionRegistryError::Register {
                    source: RegisterActionError::DuplicateActionId { .. }
                })
            ));
        }
    }

    #[test]
    fn an_inline_action_binds_in_any_scope_as_an_action_with_its_id() {
        let mut builder = ActionRegistryBuilder::new();
        let greet = builder.register_inline_action(GREET, |_| Ok(())).unwrap();
        let registry = builder.finish().unwrap();

        let mut keymaps = KeymapRegistry::new();
        let layer = keymaps.push_layer(LayerId::new("test"), 0);
        layer.bind::<TestMode>().inline_action(greet).keys("g");

        let [binding] = layer.bindings.as_slice() else { panic!("one binding") };
        let BindingInvocation::Action(invocation) = &binding.invocation else {
            panic!("bound as an action, so its keys are listed with it");
        };
        assert_eq!(invocation.action, greet.action_id());
        registry.validate_keymaps(&keymaps).unwrap();
    }
}
