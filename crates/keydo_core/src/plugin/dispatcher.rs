//! Plugin dispatch registry: pairs the loaded plugins with an
//! `ActionId -> plugin slot` table. Built once at startup by
//! [`PluginRegistry::new`]; traversed O(1) per dispatch by the runner.

use std::any::TypeId;

use ahash::HashMap;
use ahash::HashMapExt;

use crate::action::ActionId;
use crate::action::ActionKind;
use crate::action::ActionRegistry;
use crate::plugin::wrapper::RunnablePlugin;

/// One offending entry returned by [`PluginRegistry::new`] when a registered
/// `ActionKind::Plugin` action's owner plugin isn't in the loaded set.
#[derive(Debug, Clone)]
pub struct MissingPluginOwner {
    pub action_id: ActionId,
    pub type_id: TypeId,
    pub owner_name: &'static str,
}

/// The set of loaded plugins paired with a dispatch table that resolves every
/// registered `ActionKind::Plugin` action to its owner plugin slot.
///
/// # Invariants
///
/// - For every [`ActionId`] returned by [`PluginRegistry::dispatch`], `plugins()[idx].type_id()`
///   matches the registered [`ActionKind::Plugin::owner`] for that action.
/// - There is no entry in `dispatch` whose `ActionId` resolves to a `ActionKind::Widget` action;
///   widget actions are routed through `ActionRegistry`, not through this table.
///
/// The invariant is established by [`PluginRegistry::new`], which is the
/// only public constructor. Once constructed, dispatching a
/// `ActionKind::Plugin` action is infallible: callers that have pattern-matched
/// on [`ActionKind::Plugin`] for the registered action may safely
/// `.unwrap()` the result of [`PluginRegistry::dispatch`].
///
/// [`ActionKind::Plugin`]: crate::action::ActionKind::Plugin
/// [`ActionKind::Plugin::owner`]: crate::action::ActionKind::Plugin::owner
pub struct PluginRegistry {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    action_to_plugin: HashMap<ActionId, usize>,
}

impl PluginRegistry {
    /// Validate that every registered `ActionKind::Plugin` action's owner
    /// plugin is present in `plugins` and build the dispatch table in a single
    /// pass.
    ///
    /// # Errors
    ///
    /// Returns one [`MissingPluginOwner`] per offending action, in the order
    /// returned by [`ActionRegistry::actions`]. The list is non-empty exactly
    /// when at least one plugin action's owner plugin is missing.
    pub fn new(
        plugins: Vec<Box<dyn RunnablePlugin>>,
        actions: &ActionRegistry,
    ) -> Result<Self, Vec<MissingPluginOwner>> {
        // Build a TypeId -> slot map. Duplicate TypeIds are rejected upstream
        // by `KeydoBuilder::add_plugin`, so collapsing via `insert` is safe.
        let mut type_id_to_index: HashMap<TypeId, usize> = HashMap::with_capacity(plugins.len());
        for (idx, plugin) in plugins.iter().enumerate() {
            // Disambiguate among trait methods via UFCS: `<Box<_>>::type_id`
            // is not a real method, but writing `RunnablePlugin::type_id(...)`
            // is the canonical way to call the trait method on a box.
            type_id_to_index.insert(RunnablePlugin::type_id(&**plugin), idx);
        }

        let mut action_to_plugin: HashMap<ActionId, usize> = HashMap::new();
        let mut missing: Vec<MissingPluginOwner> = Vec::new();

        for registered in actions.actions() {
            let ActionKind::Plugin { owner, owner_name } = &registered.kind else { continue };
            match type_id_to_index.get(owner).copied() {
                Some(idx) => {
                    action_to_plugin.insert(registered.id, idx);
                }
                None => missing.push(MissingPluginOwner {
                    action_id: registered.id,
                    type_id: *owner,
                    owner_name,
                }),
            }
        }

        if missing.is_empty() { Ok(Self { plugins, action_to_plugin }) } else { Err(missing) }
    }

    /// Borrow the loaded plugins.
    pub fn plugins(&self) -> &[Box<dyn RunnablePlugin>] {
        &self.plugins
    }

    /// Mutably borrow the loaded plugins. Mutating `plugins` does not update
    /// the dispatch table; consumers that mutate the slice are responsible
    /// for keeping `dispatch` consistent. The intended use is shared
    /// `&mut`-style dispatch by index, not reorder/insert.
    pub fn plugins_mut(&mut self) -> &mut [Box<dyn RunnablePlugin>] {
        &mut self.plugins
    }

    /// Returns the index of the plugin that owns `action`, or `None` if
    /// `action` is not registered as `ActionKind::Plugin`.
    ///
    /// When the caller has already matched the registered action's
    /// [`ActionKind::Plugin`] variant, the result is `Some(_)` by the
    /// [`PluginRegistry`] invariant; `.unwrap()` is then safe.
    ///
    /// [`ActionKind::Plugin`]: crate::action::ActionKind::Plugin
    pub fn dispatch(&self, action: ActionId) -> Option<usize> {
        self.action_to_plugin.get(&action).copied()
    }

    /// Number of loaded plugins.
    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    /// True if no plugins are loaded.
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::any::Any;
    use std::any::TypeId;
    use std::sync::Arc;

    use crate::action::ActionId;
    use crate::action::ActionRegistry;
    use crate::action::ActionRegistryBuilder;
    use crate::action::KeydoAction;
    use crate::action::PluginActionOutcome;
    use crate::action::PluginTarget;
    use crate::action::WidgetActionBinding;
    use crate::action::WidgetActionHandler;
    use crate::plugin::context::PluginExecutionContext;
    use crate::plugin::wrapper::RunnablePlugin;
    use crate::plugin::Plugin;
    use crate::plugin::PluginDispatchError;
    use crate::plugin::PluginRegistry;
    use crate::tui::widget;

    /// Only `type_id()` and basic dispatch shapes are exercised by these
    /// tests; `handle_event`/`handle_action` always succeed.
    struct FakePlugin;

    impl Plugin for FakePlugin {}

    impl RunnablePlugin for FakePlugin {
        fn type_id(&self) -> TypeId {
            TypeId::of::<FakePlugin>()
        }

        fn handle_event(
            &mut self,
            _event_type: TypeId,
            _payload: &(dyn Any + Send + Sync),
            _ctx: &mut PluginExecutionContext,
        ) -> Result<(), PluginDispatchError> {
            Ok(())
        }

        fn handle_action(
            &mut self,
            _action_id: &ActionId,
            _payload: &(dyn Any + Send + Sync),
            _ctx: &mut PluginExecutionContext,
        ) -> Result<PluginActionOutcome, PluginDispatchError> {
            Ok(PluginActionOutcome::Done)
        }
    }

    /// Second mock plugin, used to verify routing respects slot order.
    struct OtherFakePlugin;

    impl Plugin for OtherFakePlugin {}

    impl RunnablePlugin for OtherFakePlugin {
        fn type_id(&self) -> TypeId {
            TypeId::of::<OtherFakePlugin>()
        }

        fn handle_event(
            &mut self,
            _event_type: TypeId,
            _payload: &(dyn Any + Send + Sync),
            _ctx: &mut PluginExecutionContext,
        ) -> Result<(), PluginDispatchError> {
            Ok(())
        }

        fn handle_action(
            &mut self,
            _action_id: &ActionId,
            _payload: &(dyn Any + Send + Sync),
            _ctx: &mut PluginExecutionContext,
        ) -> Result<PluginActionOutcome, PluginDispatchError> {
            Ok(PluginActionOutcome::Done)
        }
    }

    struct FakePluginAction;
    impl KeydoAction for FakePluginAction {
        const ID: &'static str = "test.fake.action";
        const TITLE: &'static str = "Fake Plugin Action";
        const DESCRIPTION: &'static str = "Owned by FakePlugin.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<FakePlugin>;
    }

    struct OtherFakePluginAction;
    impl KeydoAction for OtherFakePluginAction {
        const ID: &'static str = "test.other.action";
        const TITLE: &'static str = "Other Fake Plugin Action";
        const DESCRIPTION: &'static str = "Owned by OtherFakePlugin.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<OtherFakePlugin>;
    }

    fn plugins_x_then_y() -> Vec<Box<dyn RunnablePlugin>> {
        vec![Box::new(FakePlugin), Box::new(OtherFakePlugin)]
    }

    fn plugins_y_then_x() -> Vec<Box<dyn RunnablePlugin>> {
        vec![Box::new(OtherFakePlugin), Box::new(FakePlugin)]
    }

    fn registry_with_two_plugin_actions() -> ActionRegistry {
        let mut builder = ActionRegistryBuilder::new();
        builder
            .register_plugin_action::<FakePluginAction>()
            .expect("fake action registers");
        builder
            .register_plugin_action::<OtherFakePluginAction>()
            .expect("other action registers");
        builder.finish().expect("registry builds")
    }

    #[test]
    fn plugin_registry_routes_each_action_to_its_owner() {
        let registry = registry_with_two_plugin_actions();
        let plugins = plugins_x_then_y();

        let plugin_registry = PluginRegistry::new(plugins, &registry).expect("owners are loaded");

        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.fake.action")),
            Some(0),
            "test.fake.action should route to plugin slot 0 (FakePlugin)",
        );
        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.other.action")),
            Some(1),
            "test.other.action should route to plugin slot 1 (OtherFakePlugin)",
        );
        assert_eq!(plugin_registry.len(), 2);
    }

    #[test]
    fn plugin_registry_dispatch_indices_track_plugin_list_order() {
        let registry = registry_with_two_plugin_actions();
        let plugins = plugins_y_then_x();

        let plugin_registry = PluginRegistry::new(plugins, &registry).expect("owners are loaded");

        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.fake.action")),
            Some(1),
            "FakePlugin is at slot 1 of `plugins`",
        );
        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.other.action")),
            Some(0),
            "OtherFakePlugin is at slot 0 of `plugins`",
        );
    }

    #[test]
    fn plugin_registry_ignores_widget_actions() {
        struct DummyWidget;
        impl widget::Renderable for DummyWidget {
            fn render(
                &mut self,
                _area: ratatui::layout::Rect,
                _buf: &mut ratatui::buffer::Buffer,
                _ctx: &widget::RenderContext,
            ) {
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
                self
            }
        }
        impl widget::Focusable for DummyWidget {}

        struct WidgetAction;
        impl KeydoAction for WidgetAction {
            const ID: &'static str = "test.widget.action";
            const TITLE: &'static str = "Widget Action";
            const DESCRIPTION: &'static str = "Owned by a widget, not a plugin.";
            const CATEGORY: &'static str = "test";
            type Params = ();
            type Target = crate::action::WidgetTarget<DummyWidget>;
        }

        let handler = WidgetActionHandler(Arc::new(|_, _, _, _| {
            Ok(crate::action::ErasedWidgetActionOutcome::Done)
        }));
        let mut builder = ActionRegistryBuilder::new();
        builder
            .register_plugin_action::<FakePluginAction>()
            .expect("fake action registers");
        builder
            .register_widget_action::<WidgetAction>(
                handler,
                vec![WidgetActionBinding { widget_type: TypeId::of::<DummyWidget>(), mode: None }],
            )
            .expect("widget action registers");
        let registry = builder.finish().expect("registry builds");

        let plugins: Vec<Box<dyn RunnablePlugin>> = vec![Box::new(FakePlugin)];
        let plugin_registry = PluginRegistry::new(plugins, &registry).expect("owners are loaded");

        assert_eq!(plugin_registry.dispatch(ActionId::new("test.fake.action")), Some(0),);
        assert_eq!(
            plugin_registry.dispatch(ActionId::new("test.widget.action")),
            None,
            "widget actions must not be present in the plugin dispatch table",
        );
    }

    #[test]
    fn plugin_registry_reports_missing_owners() {
        let registry = registry_with_two_plugin_actions();
        let plugins: Vec<Box<dyn RunnablePlugin>> = vec![Box::new(FakePlugin)];

        let missing = match PluginRegistry::new(plugins, &registry) {
            Ok(_) => panic!("OtherFakePlugin's action should have no loaded owner"),
            Err(missing) => missing,
        };

        assert_eq!(missing.len(), 1, "exactly one offending action should be reported",);
        assert_eq!(
            missing[0].action_id,
            ActionId::new("test.other.action"),
            "the unloaded plugin's action is the offender",
        );
        assert_eq!(missing[0].type_id, TypeId::of::<OtherFakePlugin>());
        assert!(
            missing[0].owner_name.contains("OtherFakePlugin"),
            "owner_name should include the missing owner's type name, got {:?}",
            missing[0].owner_name,
        );
    }

    #[test]
    fn plugin_registry_succeeds_when_no_plugin_actions_or_owners() {
        let builder = ActionRegistryBuilder::new();
        let registry = builder.finish().expect("empty registry builds");
        let plugins: Vec<Box<dyn RunnablePlugin>> = vec![];

        let plugin_registry =
            PluginRegistry::new(plugins, &registry).expect("empty inputs validate");

        assert!(plugin_registry.is_empty());
        assert!(plugin_registry.dispatch(ActionId::new("any.action")).is_none());
    }
}
