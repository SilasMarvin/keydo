use std::any::TypeId;
use std::collections::HashSet;
use std::sync::Arc;

use ahash::AHashMap;
use serde::Deserialize;
use serde::Serialize;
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
use crate::action::metadata::parse_params_for_action;
use crate::action::search::ActionSearch;
use crate::action::search::ActionSearchError;
use crate::action::search::ActionSearchResult;
use crate::keymap::KeySequenceToken;
use crate::keymap::KeymapRegistry;
use crate::keymap::dangerous_chord_reason;
use crate::mode::ModeId;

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
    #[snafu(display(
        "Widget action {:?} bound for mode {:?} and widget {:?} but not registered for that binding",
        action_id,
        mode,
        widget_type,
    ))]
    UnregisteredWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: ModeId,
        widget_type: TypeId,
    },
}

pub struct WidgetActionRegistration {
    pub register: fn(&mut ActionRegistryBuilder) -> Result<(), ActionRegistryError>,
}

inventory::collect!(WidgetActionRegistration);

#[derive(Clone)]
pub struct WidgetActionHandler(
    pub  Arc<
        dyn Fn(
                &mut dyn crate::tui::widget::Focusable,
                crate::tui::widget::WidgetId,
                &(dyn std::any::Any + Send + Sync),
                &mut crate::tui::widget::InputContext<'_>,
            ) -> anyhow::Result<crate::action::ErasedWidgetActionOutcome>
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
                &mut dyn crate::tui::widget::Focusable,
                crate::tui::widget::WidgetId,
                &(dyn std::any::Any + Send + Sync),
                &mut crate::tui::widget::InputContext<'_>,
            ) -> anyhow::Result<crate::action::ErasedWidgetActionOutcome>
            + Send
            + Sync,
    >;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Discriminates how an action is dispatched at runtime.
///
/// `Plugin` actions are owned by a single [`Plugin`](crate::plugin::Plugin)
/// instance — see [`crate::plugin::PluginActionRegistration`]. The owner is
/// identified by its [`TypeId`] and a human-readable name captured at
/// registration time so debug logs do not have to render a raw address.
///
/// **Invariant** for the `Plugin` variant: `owner_name` must be
/// `std::any::type_name::<T>()` for the concrete plugin type `T` whose
/// [`TypeId`] equals `owner`. Constructing this variant directly (bypassing
/// [`ActionRegistryBuilder::register_plugin_action`]) violates that invariant;
/// production code paths flow the owner `TypeId` and the type name together
/// from [`crate::plugin::PluginRegistrar::register_typed_action`].
///
/// `Widget` actions are scoped to one or more `(widget_type, mode)` bindings
/// and are dispatched against the focused widget.
pub enum ActionKind {
    Plugin { owner: TypeId, owner_name: &'static str },
    Widget { handler: WidgetActionHandler, bindings: Vec<WidgetActionBinding> },
}

impl std::fmt::Debug for ActionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Only the human-readable name is emitted: the `owner` TypeId is
            // a stable runtime identity used for dispatch, not for log
            // readability, and its printed address is noise.
            Self::Plugin { owner_name, .. } => f.debug_tuple("Plugin").field(owner_name).finish(),
            Self::Widget { handler, bindings } => f
                .debug_struct("Widget")
                .field("handler", handler)
                .field("bindings", bindings)
                .finish(),
        }
    }
}

impl ActionKind {
    /// Returns `true` for plugin actions, `false` for widget actions.
    ///
    /// This is a discriminator for sites that only need to know "is this a
    /// plugin action?" without caring about the owner `TypeId` or `&'static
    /// str`. Centralized here so the match sites don't have to spell out the
    /// field pattern, which keeps them tight as new variants are added.
    pub fn is_plugin(&self) -> bool {
        matches!(self, Self::Plugin { .. })
    }
}

#[cfg(test)]
mod debug_tests {
    //! Unit tests for the [`ActionKind`] [`Debug`](std::fmt::Debug) impl.
    //! The hand-rolled formatter emits the plugin owner's `type_name` rather
    //! than the raw `TypeId` address to keep tracing logs readable.

    use super::*;

    #[test]
    fn plugin_debug_emits_owner_name() {
        // The Debug output for `ActionKind::Plugin { owner, owner_name }`
        // should include the registered owner plugin's `type_name`. We
        // assert positively on what the output contains rather than
        // negatively on what it doesn't -- a future change that adds
        // "TypeId" to a different field's Debug output would otherwise
        // silently weaken the assertion.
        let kind =
            ActionKind::Plugin { owner: TypeId::of::<()>(), owner_name: "my_crate::MyPlugin" };
        let dbg = format!("{kind:?}");
        assert!(dbg.contains("my_crate::MyPlugin"), "got {dbg}");
        assert!(dbg.contains("Plugin"), "got {dbg}");
    }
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
    pub searchable: bool,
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

    /// Register an action owned by a [`Plugin`](crate::plugin::Plugin) of type `P`.
    ///
    /// `owner` and `owner_name` identify the plugin type. They flow from
    /// [`crate::plugin::PluginRegistrar::register_typed_action`], which knows
    /// the plugin type statically via its generic parameter `P`. The runner
    /// uses these to build a direct `ActionId -> plugin` dispatch index
    /// without iterating every loaded plugin at runtime.
    ///
    /// # Panics-free guarantee
    ///
    /// Action IDs are globally unique (this method rejects duplicates with
    /// [`RegisterActionError::DuplicateActionId`]), so the owning plugin for
    /// any registered plugin action can be looked up unambiguously.
    pub fn register_plugin_action<A>(
        &mut self,
        owner: TypeId,
        owner_name: &'static str,
    ) -> Result<(), ActionRegistryError>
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
    use crate::mode::register_mode;
    use crate::tui::widget::Focusable;
    use crate::tui::widget::RenderContext;
    use crate::tui::widget::Renderable;

    #[derive(Default)]
    struct TestWidget;

    impl Renderable for TestWidget {
        fn render(
            &mut self,
            _area: ratatui::layout::Rect,
            _buf: &mut ratatui::buffer::Buffer,
            _ctx: &RenderContext,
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

    // --- ActionKind::Plugin owner tracking (TODO #6 dispatch index) ---

    use crate::action::ActionId;
    use crate::action::ActionKind;
    use crate::action::PluginTarget;
    use crate::plugin::Plugin;

    /// A fake plugin used to exercise the owner TypeId plumbing on
    /// `ActionKind::Plugin`. Distinct `TypeId`s let us confirm that the
    /// registry stores the owner we passed in (not some default).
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
        builder
            .register_plugin_action::<PluginAAction>(
                TypeId::of::<PluginA>(),
                std::any::type_name::<PluginA>(),
            )
            .unwrap();
        builder
            .register_plugin_action::<PluginBAction>(
                TypeId::of::<PluginB>(),
                std::any::type_name::<PluginB>(),
            )
            .unwrap();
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

    // Note: the dispatch index's "widget actions don't carry an owner and
    // therefore don't appear in the plugin dispatch index" contract is
    // covered end-to-end by
    // `crates/keydo/src/server/runner.rs::tests::build_plugin_action_index_skips_widget_actions`,
    // and the `ActionKind` Debug output format is covered by `debug_tests` above.
}
