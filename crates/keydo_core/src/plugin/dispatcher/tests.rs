use std::any::Any;
use std::any::TypeId;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::action::Action;
use crate::action::ActionId;
use crate::action::PluginTarget;
use crate::action::WidgetActionOutcome;
use crate::action::registry::ActionRegistry;
use crate::action::registry::ActionRegistryBuilder;
use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::EventCtx;
use crate::context::Global;
use crate::context::InWindow;
use crate::context::Of;
use crate::plugin::Plugin;
use crate::plugin::PluginDispatchError;
use crate::plugin::dispatcher::PluginRegistry;
use crate::plugin::wrapper::RunnablePlugin;
use crate::provider::AnyRequest;
use crate::provider::Registry;
use crate::tui::widget;
use crate::tui::widget::Focus;

/// Only `type_id()` and basic dispatch shapes are exercised by these
/// tests; `handle_event`/`handle_action` always succeed.
struct FakePlugin;

impl Plugin for FakePlugin {
    type Requires = ();
}

impl RunnablePlugin for FakePlugin {
    fn type_id(&self) -> TypeId {
        TypeId::of::<FakePlugin>()
    }

    fn handle_event(
        &mut self,
        _event_type: TypeId,
        _payload: &(dyn Any + Send + Sync),
        _ctx: EventCtx<'_, '_>,
    ) -> Result<(), PluginDispatchError> {
        Ok(())
    }

    fn handle_action(
        &mut self,
        _action_id: &ActionId,
        _payload: &(dyn Any + Send + Sync),
        _ctx: &mut CtxMut<'_, InWindow>,
    ) -> Result<(), PluginDispatchError> {
        Ok(())
    }

    fn handle_request(&mut self, _request: AnyRequest, _ctx: &mut CtxMut<'_, Global>) {}
}

/// Second mock plugin, used to verify routing respects slot order.
struct OtherFakePlugin;

impl Plugin for OtherFakePlugin {
    type Requires = ();
}

impl RunnablePlugin for OtherFakePlugin {
    fn type_id(&self) -> TypeId {
        TypeId::of::<OtherFakePlugin>()
    }

    fn handle_event(
        &mut self,
        _event_type: TypeId,
        _payload: &(dyn Any + Send + Sync),
        _ctx: EventCtx<'_, '_>,
    ) -> Result<(), PluginDispatchError> {
        Ok(())
    }

    fn handle_action(
        &mut self,
        _action_id: &ActionId,
        _payload: &(dyn Any + Send + Sync),
        _ctx: &mut CtxMut<'_, InWindow>,
    ) -> Result<(), PluginDispatchError> {
        Ok(())
    }

    fn handle_request(&mut self, _request: AnyRequest, _ctx: &mut CtxMut<'_, Global>) {}
}

struct FakePluginAction;
impl Action for FakePluginAction {
    const ID: &'static str = "test.fake.action";
    const TITLE: &'static str = "Fake Plugin Action";
    const DESCRIPTION: &'static str = "Owned by FakePlugin.";
    const CATEGORY: &'static str = "test";
    type Params = ();
    type Target = PluginTarget<FakePlugin>;
}

struct OtherFakePluginAction;
impl Action for OtherFakePluginAction {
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
    builder.register_plugin_action::<FakePluginAction>().expect("fake action registers");
    builder.register_plugin_action::<OtherFakePluginAction>().expect("other action registers");
    builder.finish()
}

#[test]
fn plugin_registry_routes_each_action_to_its_owner() {
    let registry = registry_with_two_plugin_actions();
    let plugins = plugins_x_then_y();

    let plugin_registry =
        PluginRegistry::new(plugins, &registry, &Registry::default()).expect("owners are loaded");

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

    let plugin_registry =
        PluginRegistry::new(plugins, &registry, &Registry::default()).expect("owners are loaded");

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
        type Mount = Focus;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    }
    impl widget::Focusable for DummyWidget {}

    struct WidgetAction;
    impl Action for WidgetAction {
        const ID: &'static str = "test.widget.action";
        const TITLE: &'static str = "Widget Action";
        const DESCRIPTION: &'static str = "Owned by a widget, not a plugin.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = crate::action::WidgetTarget<DummyWidget>;
    }

    let mut builder = ActionRegistryBuilder::new();
    builder.register_plugin_action::<FakePluginAction>().expect("fake action registers");
    builder
        .register_widget_action::<WidgetAction>(None, |_, _, _| Ok(WidgetActionOutcome::done()))
        .expect("widget action registers");
    let registry = builder.finish();

    let plugins: Vec<Box<dyn RunnablePlugin>> = vec![Box::new(FakePlugin)];
    let plugin_registry =
        PluginRegistry::new(plugins, &registry, &Registry::default()).expect("owners are loaded");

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

    let missing = match PluginRegistry::new(plugins, &registry, &Registry::default()) {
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
    let registry = builder.finish();
    let plugins: Vec<Box<dyn RunnablePlugin>> = vec![];

    let plugin_registry = PluginRegistry::new(plugins, &registry, &Registry::default())
        .expect("empty inputs validate");

    assert!(plugin_registry.is_empty());
    assert!(plugin_registry.dispatch(ActionId::new("any.action")).is_none());
}
