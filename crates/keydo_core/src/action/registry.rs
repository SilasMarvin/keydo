use std::any::Any;
use std::any::TypeId;
use std::sync::Arc;

use ahash::AHashMap;
use shlex;
use snafu::Location;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use tracing::warn;

use crate::action::Action;
use crate::action::ActionId;
use crate::action::ActionParams;
use crate::action::ActionParamsDecoder;
use crate::action::ActionParamsHelp;
use crate::action::ActionParamsParser;
use crate::action::KeyClaim;
use crate::action::PluginTargetOf;
use crate::action::WidgetActionOutcome;
use crate::action::WidgetTargetOf;
use crate::action::alias::Alias;
use crate::action::alias::AliasError;
use crate::action::alias::HiddenActionSnafu;
use crate::action::alias::IsActionIdSnafu;
use crate::action::alias::UnknownAliasedSnafu;
use crate::action::invocation::ActionInvocation;
use crate::action::metadata::ActionMetadata;
use crate::action::metadata::ActionParamsError;
use crate::action::metadata::decode_params_for_action;
use crate::action::metadata::parse_params_for_action;
use crate::action::registration::WidgetOf;
use crate::action::registration::register_linked;
use crate::action::search::ActionSearch;
use crate::action::search::ActionSearchError;
use crate::action::search::ActionSearchResult;
use crate::attachment::Attachment;
use crate::attachment::AttachmentActionHandler;
use crate::attachment::AttachmentFlow;
use crate::attachment::AttachmentId;
use crate::attachment::AttachmentTargetOf;
use crate::catalog::Catalog;
use crate::catalog::Entry;
use crate::context::CtxMut;
use crate::context::Of;
use crate::context::Target;

type AttachmentOf<A> = <<A as Action>::Target as AttachmentTargetOf>::Attachment;

type WidgetActionFn = Arc<
    dyn for<'t> Fn(Target<'t, Focus>, &(dyn Any + Send + Sync)) -> anyhow::Result<Option<KeyClaim>>
        + Send
        + Sync,
>;
use crate::keymap::KeyScope;
use crate::keymap::KeySequenceToken;
use crate::keymap::KeymapRegistry;
use crate::keymap::dangerous_chord_reason;
use crate::mode::ModeId;
use crate::tui::widget::Focus;
use crate::window::FocusId;

#[derive(Snafu, Debug)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum RegisterActionError {
    #[snafu(display("ActionId already exists: {action_id:?}"))]
    #[non_exhaustive]
    DuplicateActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Duplicate widget binding for {action_id:?} in mode {mode:?}"))]
    #[non_exhaustive]
    DuplicateWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: Option<ModeId>,
    },
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum ActionRegistryError {
    #[snafu(transparent)]
    #[non_exhaustive]
    Register { source: RegisterActionError },

    #[snafu(display("Invalid command line: {input}"))]
    #[non_exhaustive]
    InvalidCommandLine {
        #[snafu(implicit)]
        location: Location,
        input: String,
    },

    #[snafu(display("Unknown action: {action}"))]
    #[non_exhaustive]
    UnknownAction {
        #[snafu(implicit)]
        location: Location,
        action: String,
    },

    #[snafu(display("Action resolved to missing registration: {action:?}"))]
    #[non_exhaustive]
    MissingRegistration {
        #[snafu(implicit)]
        location: Location,
        action: ActionId,
    },

    #[snafu(transparent)]
    #[non_exhaustive]
    ParseParams { source: ActionParamsError },

    #[snafu(display("Failed to build action search index: {source}"))]
    #[non_exhaustive]
    BuildSearch {
        #[snafu(implicit)]
        location: Location,
        source: ActionSearchError,
    },

    #[snafu(transparent)]
    #[non_exhaustive]
    Search { source: ActionSearchError },
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum KeymapValidationError {
    #[snafu(display("Keybinding references unknown action: {action_id:?}"))]
    #[non_exhaustive]
    UnknownActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Action {action_id:?} bound in {scope:?} but not registered there"))]
    #[non_exhaustive]
    UnregisteredWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        scope: KeyScope,
    },
}

/// A widget action's handler with its types erased.
#[doc(hidden)]
#[derive(Clone)]
pub struct WidgetActionHandler(WidgetActionFn);

impl std::fmt::Debug for WidgetActionHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WidgetActionHandler(..)")
    }
}

impl WidgetActionHandler {
    /// Runs the handler on `widget`.
    pub fn call(
        &self,
        widget: Target<'_, Focus>,
        params: &(dyn Any + Send + Sync),
    ) -> anyhow::Result<Option<KeyClaim>> {
        (self.0)(widget, params)
    }
}

/// A widget action's handlers: one for each mode it is registered in, or one for every mode.
#[derive(Debug)]
pub struct WidgetHandlers {
    widget_type: TypeId,
    by_mode: Vec<(Option<ModeId>, WidgetActionHandler)>,
}

impl WidgetHandlers {
    /// The type of widget it runs on.
    pub fn widget_type(&self) -> TypeId {
        self.widget_type
    }

    /// Whether it runs on a widget of `widget_type` in `mode`.
    pub fn runs_in(&self, widget_type: TypeId, mode: ModeId) -> bool {
        self.handler(widget_type, mode).is_some()
    }

    /// The handler for a widget of `widget_type` in `mode`: the one registered for `mode`, else the
    /// one for every mode.
    #[doc(hidden)]
    pub fn handler(&self, widget_type: TypeId, mode: ModeId) -> Option<&WidgetActionHandler> {
        if widget_type != self.widget_type {
            return None;
        }
        let for_mode = |wanted: Option<ModeId>| {
            self.by_mode.iter().find(|(registered, _)| *registered == wanted)
        };
        for_mode(Some(mode)).or_else(|| for_mode(None)).map(|(_, handler)| handler)
    }
}

#[non_exhaustive]
pub enum ActionKind {
    Plugin { owner: TypeId, owner_name: &'static str },
    Widget(WidgetHandlers),
    Attachment { handler: AttachmentActionHandler, attachment_type: TypeId },
}

impl std::fmt::Debug for ActionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plugin { owner_name, .. } => f.debug_tuple("Plugin").field(owner_name).finish(),
            Self::Widget(handlers) => f.debug_tuple("Widget").field(handlers).finish(),
            Self::Attachment { handler, .. } => {
                f.debug_struct("Attachment").field("handler", handler).finish()
            }
        }
    }
}

impl ActionKind {
    pub fn is_plugin(&self) -> bool {
        matches!(self, Self::Plugin { .. })
    }

    /// Whether it runs on a widget, directly or through one of its attachments.
    pub fn is_widget(&self) -> bool {
        matches!(self, Self::Widget(_) | Self::Attachment { .. })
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

#[derive(Debug)]
#[non_exhaustive]
pub struct RegisteredAction {
    action_type: TypeId,
    pub id: ActionId,
    pub metadata: ActionMetadata,
    pub(crate) params_type: TypeId,
    pub(crate) parse_params: ActionParamsParser,
    pub(crate) decode_params: ActionParamsDecoder,
    pub args_help: ActionParamsHelp,
    pub kind: ActionKind,
    pub(crate) searchable: bool,
    /// How a widget action finds its widget when its invocation does not say.
    pub(crate) dispatch: Option<WidgetDispatch>,
}

impl RegisteredAction {
    #[doc(hidden)]
    pub fn params_type(&self) -> TypeId {
        self.params_type
    }

    #[doc(hidden)]
    pub fn default_dispatch(&self) -> Option<WidgetDispatch> {
        self.dispatch
    }
}

pub struct ActionRegistryBuilder {
    actions: AHashMap<ActionId, RegisteredAction>,
}

impl Default for ActionRegistryBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionRegistryBuilder {
    pub fn new() -> Self {
        Self { actions: AHashMap::new() }
    }

    /// `A` registered as `kind`.
    fn registered<A: Action>(&self, kind: ActionKind) -> RegisteredAction {
        let widget = kind.is_widget();
        RegisteredAction {
            action_type: TypeId::of::<A>(),
            id: ActionId::of::<A>(),
            metadata: ActionMetadata::from_action::<A>(),
            params_type: TypeId::of::<A::Params>(),
            parse_params: parse_params_for_action::<A>,
            decode_params: decode_params_for_action::<A>,
            args_help: <A::Params as ActionParams>::help(),
            kind,
            searchable: A::SEARCHABLE,
            dispatch: widget.then_some(WidgetDispatch::Focused),
        }
    }

    fn insert_new(&mut self, action: RegisteredAction) -> Result<(), ActionRegistryError> {
        if self.actions.contains_key(&action.id) {
            return DuplicateActionIdSnafu { action_id: action.id }
                .fail()
                .map_err(|source| ActionRegistryError::Register { source });
        }
        self.actions.insert(action.id, action);
        Ok(())
    }

    #[doc(hidden)]
    pub fn register_plugin_action<A>(&mut self) -> Result<(), ActionRegistryError>
    where
        A: Action,
        A::Target: PluginTargetOf,
    {
        type Owner<A> = <<A as Action>::Target as PluginTargetOf>::Plugin;
        let owner = TypeId::of::<Owner<A>>();
        let owner_name = std::any::type_name::<Owner<A>>();
        self.insert_new(self.registered::<A>(ActionKind::Plugin { owner, owner_name }))
    }

    /// Registers `handler` for `A` in `mode`, or in every mode for `None`. An action registered in
    /// several modes has a handler for each.
    #[doc(hidden)]
    pub fn register_widget_action<A>(
        &mut self,
        mode: Option<ModeId>,
        handler: impl Fn(
            &mut WidgetOf<A>,
            &A::Params,
            &mut CtxMut<'_, Of<WidgetOf<A>>>,
        ) -> anyhow::Result<WidgetActionOutcome<WidgetOf<A>>>
        + Send
        + Sync
        + 'static,
    ) -> Result<(), ActionRegistryError>
    where
        A: Action,
        A::Target: WidgetTargetOf,
    {
        let erased = WidgetActionHandler(Arc::new(move |widget, params| {
            let params = params
                .downcast_ref::<A::Params>()
                .ok_or_else(|| anyhow::anyhow!("Action payload type mismatch for {}", A::ID))?;
            let outcome = widget
                .run::<WidgetOf<A>, _>(|widget, ctx| handler(widget, params, ctx))
                .ok_or_else(|| anyhow::anyhow!("Widget type mismatch for {}", A::ID))?;
            Ok(outcome?.into_claim())
        }));
        let id = ActionId::of::<A>();
        let widget_type = TypeId::of::<WidgetOf<A>>();
        let Some(existing) = self.actions.get_mut(&id) else {
            let handlers = WidgetHandlers { widget_type, by_mode: vec![(mode, erased)] };
            return self.insert_new(self.registered::<A>(ActionKind::Widget(handlers)));
        };
        let error = match &mut existing.kind {
            ActionKind::Widget(handlers) if existing.action_type == TypeId::of::<A>() => {
                // An any-mode handler overlaps every mode.
                let overlaps = |registered: &Option<ModeId>| {
                    registered.is_none() || mode.is_none() || *registered == mode
                };
                if handlers.by_mode.iter().any(|(registered, _)| overlaps(registered)) {
                    DuplicateWidgetBindingSnafu { action_id: id, mode }.build()
                } else {
                    handlers.by_mode.push((mode, erased));
                    return Ok(());
                }
            }
            _ => DuplicateActionIdSnafu { action_id: id }.build(),
        };
        Err(ActionRegistryError::Register { source: error })
    }

    #[doc(hidden)]
    pub fn register_attachment_action<A>(
        &mut self,
        handler: impl Fn(
            &mut AttachmentOf<A>,
            &mut <AttachmentOf<A> as Attachment>::Widget,
            &A::Params,
            &mut CtxMut<'_, Of<<AttachmentOf<A> as Attachment>::Widget>>,
        ) -> anyhow::Result<AttachmentFlow>
        + Send
        + Sync
        + 'static,
    ) -> Result<(), ActionRegistryError>
    where
        A: Action,
        A::Target: AttachmentTargetOf,
    {
        type Host<A> = <AttachmentOf<A> as Attachment>::Widget;
        let erased = AttachmentActionHandler::new(move |attachment, widget, params| {
            let params = params
                .downcast_ref::<A::Params>()
                .ok_or_else(|| anyhow::anyhow!("Action payload type mismatch for {}", A::ID))?;
            let attachment = attachment
                .downcast_mut::<AttachmentOf<A>>()
                .ok_or_else(|| anyhow::anyhow!("Attachment type mismatch for {}", A::ID))?;
            widget
                .run::<Host<A>, _>(|widget, ctx| handler(attachment, widget, params, ctx))
                .ok_or_else(|| anyhow::anyhow!("Widget type mismatch for {}", A::ID))?
        });
        let attachment_type = TypeId::of::<AttachmentOf<A>>();
        let kind = ActionKind::Attachment { handler: erased, attachment_type };
        self.insert_new(self.registered::<A>(kind))
    }

    /// Registers every widget and attachment action linked into the binary.
    #[doc(hidden)]
    pub fn register_linked(&mut self) -> anyhow::Result<()> {
        register_linked(self)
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
        Ok(self.search.search_actions(&self.actions, query, limit)?)
    }

    pub fn parse_command_line(
        &self,
        input: &str,
    ) -> Result<Option<ActionInvocation>, ActionRegistryError> {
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

        let params = (registered.parse_params)(argv)?;
        Ok(Some(ActionInvocation::new(action_id, params, registered.dispatch)))
    }

    pub fn args_help(&self, id: &ActionId) -> Option<&ActionParamsHelp> {
        self.get(id).map(|a| &a.args_help)
    }

    /// Checks that each alias runs an action the command palette lists.
    pub fn validate_aliases(&self, aliases: &Catalog<Alias>) -> Result<(), AliasError> {
        for alias in aliases.iter() {
            let (name, action) = (alias.name(), alias.action());
            let Some(registered) = self.get(&action) else {
                return UnknownAliasedSnafu { name, action }.fail();
            };
            ensure!(registered.searchable, HiddenActionSnafu { name, action });
            ensure!(self.find_id(name).is_none(), IsActionIdSnafu { name, action });
        }
        Ok(())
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
                                    action = ?invocation.action(),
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
                    let action_id = invocation.action();
                    if !self.actions.contains_key(&action_id) {
                        return UnknownActionIdSnafu { action_id }.fail();
                    }

                    let found =
                        match (self.actions.get(&action_id).map(|it| &it.kind), binding.scope) {
                            (
                                Some(ActionKind::Widget(handlers)),
                                KeyScope::Mode { widget_type, mode },
                            ) => handlers.runs_in(widget_type, mode),
                            (
                                Some(ActionKind::Attachment { attachment_type, .. }),
                                KeyScope::Attachment { attachment_type: bound, .. },
                            ) => *attachment_type == bound,
                            (Some(ActionKind::Plugin { .. }) | None, _) => true,
                            (Some(ActionKind::Widget(_) | ActionKind::Attachment { .. }), _) => {
                                false
                            }
                        };
                    if !found {
                        return UnregisteredWidgetBindingSnafu { action_id, scope: binding.scope }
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

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    use crate::action::Action;
    use crate::action::ActionId;
    use crate::action::PluginTarget;
    use crate::action::WidgetActionOutcome;
    use crate::action::WidgetTarget;
    use crate::action::registry::ActionKind;
    use crate::action::registry::ActionRegistry;
    use crate::action::registry::ActionRegistryBuilder;
    use crate::action::registry::ActionRegistryError;
    use crate::action::registry::RegisterActionError;
    use crate::action::registry::WidgetHandlers;
    use crate::context::Ctx;
    use crate::context::CtxMut;
    use crate::context::Of;
    use crate::keymap::KeymapRegistry;
    use crate::keymap::LayerId;
    use crate::mode::Mode;
    use crate::mode::ModeId;
    use crate::plugin::Plugin;
    use crate::register_mode;
    use crate::tui::widget::Focus;
    use crate::tui::widget::Focusable;
    use crate::tui::widget::Renderable;

    #[derive(Default)]
    struct TestWidget;

    impl Renderable for TestWidget {
        type Mount = Focus;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    }

    impl Focusable for TestWidget {}

    struct TestMode;

    impl Mode for TestMode {
        const ID: &'static str = "test.mode";
        const TITLE: &'static str = "Test Mode";
        const DESCRIPTION: &'static str = "Test mode for any-mode bindings.";
        type Widget = TestWidget;
    }

    register_mode!(TestMode);

    struct TestAction;

    impl Action for TestAction {
        const ID: &'static str = "test.action";
        const TITLE: &'static str = "Test Action";
        const DESCRIPTION: &'static str = "Test action for any-mode bindings.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = WidgetTarget<TestWidget>;
    }

    struct OtherMode;

    impl Mode for OtherMode {
        const ID: &'static str = "test.other_mode";
        const TITLE: &'static str = "Other Test Mode";
        const DESCRIPTION: &'static str = "A second mode of the test widget.";
        type Widget = TestWidget;
    }

    register_mode!(OtherMode);

    struct ThirdMode;

    impl Mode for ThirdMode {
        const ID: &'static str = "test.third_mode";
        const TITLE: &'static str = "Third Test Mode";
        const DESCRIPTION: &'static str = "A mode the test action is not registered in.";
        type Widget = TestWidget;
    }

    register_mode!(ThirdMode);

    impl crate::action::WidgetActionIn<TestMode> for TestAction {}

    type Outcome = anyhow::Result<WidgetActionOutcome<TestWidget>>;

    fn done(_: &mut TestWidget, _: &(), _: &mut CtxMut<'_, Of<TestWidget>>) -> Outcome {
        Ok(WidgetActionOutcome::done())
    }

    fn widget_handlers(registry: &ActionRegistry) -> &WidgetHandlers {
        match &registry.get(&ActionId::of::<TestAction>()).expect("registered").kind {
            ActionKind::Widget(handlers) => handlers,
            other => panic!("expected a widget action, got {other:?}"),
        }
    }

    #[test]
    fn any_mode_binding_allows_keymap_validation() {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_widget_action::<TestAction>(None, done).unwrap();
        let registry = builder.finish().unwrap();

        let mut keymaps = KeymapRegistry::new();
        keymaps
            .push_layer(LayerId::new("test"), 0)
            .bind::<TestMode>()
            .action::<TestAction>()
            .keys("a");

        registry.validate_keymaps(&keymaps).unwrap();
    }

    #[test]
    fn an_action_registered_in_two_modes_runs_in_both_and_no_other() {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_widget_action::<TestAction>(Some(ModeId::of::<TestMode>()), done).unwrap();
        builder
            .register_widget_action::<TestAction>(Some(ModeId::of::<OtherMode>()), done)
            .unwrap();
        let registry = builder.finish().unwrap();

        let handlers = widget_handlers(&registry);
        let widget = TypeId::of::<TestWidget>();
        assert!(handlers.runs_in(widget, ModeId::of::<TestMode>()));
        assert!(handlers.runs_in(widget, ModeId::of::<OtherMode>()));
        assert!(!handlers.runs_in(widget, ModeId::of::<ThirdMode>()));
    }

    #[test]
    fn an_action_registered_twice_in_one_mode_is_refused() {
        let mut builder = ActionRegistryBuilder::new();
        let mode = Some(ModeId::of::<TestMode>());
        builder.register_widget_action::<TestAction>(mode, done).unwrap();

        let again = builder.register_widget_action::<TestAction>(mode, done);

        assert!(
            matches!(
                again,
                Err(ActionRegistryError::Register {
                    source: RegisterActionError::DuplicateWidgetBinding { .. },
                })
            ),
            "got {again:?}"
        );
    }

    #[test]
    fn an_action_cannot_run_in_any_mode_and_in_one_mode_too() {
        let one_mode = Some(ModeId::of::<TestMode>());
        let mut any_first = ActionRegistryBuilder::new();
        any_first.register_widget_action::<TestAction>(None, done).unwrap();
        let mut one_first = ActionRegistryBuilder::new();
        one_first.register_widget_action::<TestAction>(one_mode, done).unwrap();

        let refusals = [
            any_first.register_widget_action::<TestAction>(one_mode, done),
            one_first.register_widget_action::<TestAction>(None, done),
        ];

        for refused in refusals {
            assert!(
                matches!(
                    refused,
                    Err(ActionRegistryError::Register {
                        source: RegisterActionError::DuplicateWidgetBinding { .. },
                    })
                ),
                "got {refused:?}"
            );
        }
    }

    struct PluginA;
    impl Plugin for PluginA {
        type Requires = ();
    }

    struct PluginB;
    impl Plugin for PluginB {
        type Requires = ();
    }

    struct PluginAAction;
    impl Action for PluginAAction {
        const ID: &'static str = "test.plugin_a.action";
        const TITLE: &'static str = "Plugin A Action";
        const DESCRIPTION: &'static str = "Owned by PluginA";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<PluginA>;
    }

    struct PluginBAction;
    impl Action for PluginBAction {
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
}
