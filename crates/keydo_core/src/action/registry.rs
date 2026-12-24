use std::any::Any;
use std::any::TypeId;
use std::any::type_name;
use std::sync::Arc;

use ahash::AHashMap;
use shlex;
use snafu::Location;
use snafu::OptionExt;
use snafu::Snafu;
use snafu::ensure;

use crate::action::Action;
use crate::action::ActionId;
use crate::action::ActionParams;
use crate::action::ActionParamsDecoder;
use crate::action::ActionParamsHelp;
use crate::action::ActionParamsParser;
use crate::action::AttachmentTargetOf;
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
use crate::attachment::Attachment;
use crate::attachment::AttachmentActionHandler;
use crate::attachment::AttachmentFlow;
use crate::attachment::AttachmentId;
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
use crate::keymap::KeymapRegistry;
use crate::mode::ModeId;
use crate::tui::widget::Focus;
use crate::window::FocusId;

#[derive(Snafu, Debug)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum RegisterActionError {
    #[snafu(display("{}", duplicate(*action_id, *registered)))]
    #[non_exhaustive]
    DuplicateActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        /// The registered id equal to `action_id` but for ASCII case.
        registered: ActionId,
    },
    #[snafu(display(
        "The action `{}` is bound twice {}",
        action_id.as_str(),
        in_mode(*mode)
    ))]
    #[non_exhaustive]
    DuplicateWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: Option<ModeId>,
    },
}

fn in_mode(mode: Option<ModeId>) -> String {
    match mode {
        Some(mode) => format!("in the mode `{}`", mode.as_str()),
        None => "in every mode".to_owned(),
    }
}

fn in_scope(scope: &KeyScope) -> String {
    match scope {
        KeyScope::Mode { mode, .. } => format!("the mode `{}`", mode.as_str()),
        KeyScope::Attachment { title, .. } => format!("the {title} attachment"),
    }
}

/// What [`RegisterActionError::DuplicateActionId`] says: an exact duplicate is already registered,
/// while an id that differs only in case clashes with the registered one. The operation is left
/// to the wrapper, which says what was being registered.
fn duplicate(action_id: ActionId, registered: ActionId) -> String {
    let id = action_id.as_str();
    if action_id == registered {
        format!("The action `{id}` is already registered")
    } else {
        format!("The action `{id}` clashes with the registered `{}`", registered.as_str())
    }
}

/// What a handler was handed in place of what its action names, which dispatch rules out; the
/// action's `Could not run` names the action.
#[derive(Snafu, Debug)]
enum HandlerMismatch {
    #[snafu(display("The payload is not a {expected}"))]
    Payload { expected: &'static str },

    #[snafu(display("The widget is not a {expected}"))]
    Widget { expected: &'static str },

    #[snafu(display("The attachment is not a {expected}"))]
    Attachment { expected: &'static str },
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum ActionRegistryError {
    #[snafu(transparent)]
    #[non_exhaustive]
    Register { source: RegisterActionError },

    #[snafu(display("The command line {input:?} has an unclosed quote or a trailing backslash"))]
    #[non_exhaustive]
    InvalidCommandLine {
        #[snafu(implicit)]
        location: Location,
        input: String,
    },

    #[snafu(display("Could not find the action `{action}`"))]
    #[non_exhaustive]
    UnknownAction {
        #[snafu(implicit)]
        location: Location,
        action: String,
    },

    #[snafu(transparent)]
    #[non_exhaustive]
    ParseParams { source: ActionParamsError },
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum KeymapValidationError {
    #[snafu(display("Could not find the action `{}` a key binding names", action_id.as_str()))]
    #[non_exhaustive]
    UnknownActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display(
        "Could not bind `{}` in {}, where it is not registered",
        action_id.as_str(),
        in_scope(scope)
    ))]
    #[non_exhaustive]
    UnregisteredWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        scope: KeyScope,
    },
}

/// A widget action's handler with its types erased, given the widget it runs on.
#[derive(Clone)]
pub(crate) struct WidgetActionHandler(WidgetActionFn);

impl std::fmt::Debug for WidgetActionHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WidgetActionHandler(..)")
    }
}

impl WidgetActionHandler {
    /// Runs the handler on `widget`.
    pub(crate) fn call(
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
    pub(crate) fn handler(
        &self,
        widget_type: TypeId,
        mode: ModeId,
    ) -> Option<&WidgetActionHandler> {
        if widget_type != self.widget_type {
            return None;
        }
        let for_mode = |wanted: Option<ModeId>| {
            self.by_mode.iter().find(|(registered, _)| *registered == wanted)
        };
        for_mode(Some(mode)).or_else(|| for_mode(None)).map(|(_, handler)| handler)
    }
}

/// An attachment action's handler, for the one type of attachment it runs on.
pub struct AttachmentHandlers {
    attachment_type: TypeId,
    handler: AttachmentActionHandler,
}

impl AttachmentHandlers {
    /// The type of attachment it runs on.
    pub fn attachment_type(&self) -> TypeId {
        self.attachment_type
    }

    pub(crate) fn handler(&self) -> &AttachmentActionHandler {
        &self.handler
    }
}

impl std::fmt::Debug for AttachmentHandlers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachmentHandlers").finish_non_exhaustive()
    }
}

#[non_exhaustive]
pub enum ActionKind {
    Plugin { owner: TypeId, owner_name: &'static str },
    Widget(WidgetHandlers),
    Attachment(AttachmentHandlers),
}

impl std::fmt::Debug for ActionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plugin { owner_name, .. } => f.debug_tuple("Plugin").field(owner_name).finish(),
            Self::Widget(handlers) => f.debug_tuple("Widget").field(handlers).finish(),
            Self::Attachment(handlers) => f.debug_tuple("Attachment").field(handlers).finish(),
        }
    }
}

impl ActionKind {
    pub fn is_plugin(&self) -> bool {
        matches!(self, Self::Plugin { .. })
    }

    /// Whether it runs on a widget, directly or through one of its attachments.
    pub fn is_widget(&self) -> bool {
        matches!(self, Self::Widget(_) | Self::Attachment(_))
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
pub(crate) enum WidgetDispatch {
    /// Use the currently focused widget (default). Errors if none or context mismatch.
    Focused,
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
    /// The parameter type's name, for a message about a payload of another type.
    pub(crate) params_name: &'static str,
    pub(crate) parse_params: ActionParamsParser,
    pub(crate) decode_params: ActionParamsDecoder,
    pub args_help: ActionParamsHelp,
    pub kind: ActionKind,
    pub(crate) searchable: bool,
    /// How a widget action finds its widget when its invocation does not say.
    pub(crate) dispatch: Option<WidgetDispatch>,
}

impl RegisteredAction {
    pub(crate) fn params_type(&self) -> TypeId {
        self.params_type
    }

    pub(crate) fn default_dispatch(&self) -> Option<WidgetDispatch> {
        self.dispatch
    }
}

/// Public so the registration functions macros expand to can name it, and unnameable outside this
/// crate.
pub(crate) mod building {
    use ahash::AHashMap;

    use super::RegisteredAction;
    use crate::action::ActionId;

    /// The actions registered so far; `finish` freezes them into an `ActionRegistry`.
    pub struct ActionRegistryBuilder {
        pub(super) actions: AHashMap<ActionId, RegisteredAction>,
        /// Each id by its ASCII lowercase, which no two ids share.
        pub(super) by_lowercase: AHashMap<String, ActionId>,
    }
}

pub(crate) use building::ActionRegistryBuilder;

impl ActionRegistryBuilder {
    pub(crate) fn new() -> Self {
        Self { actions: AHashMap::new(), by_lowercase: AHashMap::new() }
    }

    /// `A` registered as `kind`.
    fn registered<A: Action>(&self, kind: ActionKind) -> RegisteredAction {
        let widget = kind.is_widget();
        RegisteredAction {
            action_type: TypeId::of::<A>(),
            id: ActionId::of::<A>(),
            metadata: ActionMetadata::from_action::<A>(),
            params_type: TypeId::of::<A::Params>(),
            params_name: std::any::type_name::<A::Params>(),
            parse_params: parse_params_for_action::<A>,
            decode_params: decode_params_for_action::<A>,
            args_help: <A::Params as ActionParams>::help(),
            kind,
            searchable: A::SEARCHABLE,
            dispatch: widget.then_some(WidgetDispatch::Focused),
        }
    }

    /// Adds `action`, unless an id equal to its id but for ASCII case is already registered, so a
    /// command line names one action whatever case it is typed in.
    fn insert_new(&mut self, action: RegisteredAction) -> Result<(), ActionRegistryError> {
        let lowercase = action.id.as_str().to_ascii_lowercase();
        if let Some(&registered) = self.by_lowercase.get(&lowercase) {
            return DuplicateActionIdSnafu { action_id: action.id, registered }
                .fail()
                .map_err(|source| ActionRegistryError::Register { source });
        }
        self.by_lowercase.insert(lowercase, action.id);
        self.actions.insert(action.id, action);
        Ok(())
    }

    pub(crate) fn register_plugin_action<A>(&mut self) -> Result<(), ActionRegistryError>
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
    pub(crate) fn register_widget_action<A>(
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
                .context(PayloadSnafu { expected: type_name::<A::Params>() })?;
            let outcome = widget
                .run::<WidgetOf<A>, _>(|widget, ctx| handler(widget, params, ctx))
                .context(WidgetSnafu { expected: type_name::<WidgetOf<A>>() })?;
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
            _ => DuplicateActionIdSnafu { action_id: id, registered: id }.build(),
        };
        Err(ActionRegistryError::Register { source: error })
    }

    pub(crate) fn register_attachment_action<A>(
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
                .context(PayloadSnafu { expected: type_name::<A::Params>() })?;
            let attachment = attachment
                .downcast_mut::<AttachmentOf<A>>()
                .context(AttachmentSnafu { expected: type_name::<AttachmentOf<A>>() })?;
            widget
                .run::<Host<A>, _>(|widget, ctx| handler(attachment, widget, params, ctx))
                .context(WidgetSnafu { expected: type_name::<Host<A>>() })?
        });
        let attachment_type = TypeId::of::<AttachmentOf<A>>();
        let kind = ActionKind::Attachment(AttachmentHandlers { attachment_type, handler: erased });
        self.insert_new(self.registered::<A>(kind))
    }

    /// Registers every widget and attachment action linked into the binary.
    pub(crate) fn register_linked(&mut self) -> anyhow::Result<()> {
        register_linked(self)
    }

    pub(crate) fn finish(self) -> ActionRegistry {
        ActionRegistry { actions: self.actions, by_lowercase: self.by_lowercase }
    }
}

pub struct ActionRegistry {
    actions: AHashMap<ActionId, RegisteredAction>,
    /// Each id by its ASCII lowercase, which no two ids share.
    by_lowercase: AHashMap<String, ActionId>,
}

impl ActionRegistry {
    /// The action registered under exactly `id`, ASCII case included.
    pub fn get(&self, id: &ActionId) -> Option<&RegisteredAction> {
        self.actions.get(id)
    }

    pub fn actions(&self) -> impl Iterator<Item = &RegisteredAction> {
        self.actions.values()
    }

    /// The actions to offer in a command palette, leaving out those registered unsearchable.
    pub fn searchable_actions(&self) -> impl Iterator<Item = &RegisteredAction> {
        self.actions.values().filter(|action| action.searchable)
    }

    /// The registered id equal to `id` but for ASCII case.
    pub(crate) fn find_id(&self, id: &str) -> Option<ActionId> {
        self.by_lowercase.get(&id.to_ascii_lowercase()).copied()
    }

    /// The action registered under `id`, ignoring ASCII case.
    pub(crate) fn find(&self, id: &str) -> Option<&RegisteredAction> {
        self.find_id(id).and_then(|id| self.actions.get(&id))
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

        let Some(registered) = self.find(action_id.as_str()) else {
            return UnknownActionSnafu { action: action_id.to_string() }.fail();
        };

        let params = (registered.parse_params)(argv)?;
        Ok(Some(ActionInvocation::new(registered.id, params, registered.dispatch)))
    }

    pub fn args_help(&self, id: &ActionId) -> Option<&ActionParamsHelp> {
        self.get(id).map(|a| &a.args_help)
    }

    /// Checks that each alias runs an action the command palette lists.
    pub(crate) fn validate_aliases(&self, aliases: &Catalog<Alias>) -> Result<(), AliasError> {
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

    pub(crate) fn validate_keymaps(
        &self,
        keymaps: &KeymapRegistry,
    ) -> Result<(), KeymapValidationError> {
        // Validation surfaces two common mistakes:
        // 1) A keybinding references an action ID that was never registered.
        // 2) A widget action is bound for a (mode, widget) pair that was never registered via the
        //    inventory-driven registration macro, even if `WidgetActionIn<Mode>` is implemented.
        for layer in keymaps.layers() {
            for binding in &layer.bindings {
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
                                Some(ActionKind::Attachment(handlers)),
                                KeyScope::Attachment { attachment_type: bound, .. },
                            ) => handlers.attachment_type() == bound,
                            (Some(ActionKind::Plugin { .. }) | None, _) => true,
                            (Some(ActionKind::Widget(_) | ActionKind::Attachment(_)), _) => false,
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
        let registry = builder.finish();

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
        let registry = builder.finish();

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

    struct ShoutedPluginAAction;
    impl Action for ShoutedPluginAAction {
        const ID: &'static str = "test.Plugin_A.action";
        const TITLE: &'static str = "Plugin A Action, shouted";
        const DESCRIPTION: &'static str = "PluginA's action under the same id in other case";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<PluginA>;
    }

    #[test]
    fn a_command_line_names_an_action_in_any_case() {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_plugin_action::<PluginAAction>().unwrap();
        let registry = builder.finish();

        let invocation = registry.parse_command_line(":Test.Plugin_A.Action").unwrap();

        let invocation = invocation.expect("an invocation");
        assert_eq!(invocation.action(), ActionId::of::<PluginAAction>());
    }

    #[test]
    fn an_id_differing_only_in_case_from_one_registered_is_refused() {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_plugin_action::<PluginAAction>().unwrap();

        let refused = builder.register_plugin_action::<ShoutedPluginAAction>();

        assert!(
            matches!(
                refused,
                Err(ActionRegistryError::Register {
                    source: RegisterActionError::DuplicateActionId { .. }
                })
            ),
            "got {refused:?}"
        );
        let message = refused.expect_err("refused").to_string();
        assert!(message.contains("test.Plugin_A.action"), "names the new id: {message}");
        assert!(message.contains("test.plugin_a.action"), "and the registered one: {message}");
    }

    #[test]
    fn register_plugin_action_stores_owner_type_id_and_name() {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_plugin_action::<PluginAAction>().unwrap();
        builder.register_plugin_action::<PluginBAction>().unwrap();
        let registry = builder.finish();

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
