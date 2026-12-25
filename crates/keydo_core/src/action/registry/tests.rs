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
    keymaps.push_layer(LayerId::new("test"), 0).bind::<TestMode>().action::<TestAction>().keys("a");

    registry.validate_keymaps(&keymaps).unwrap();
}

#[test]
fn an_action_registered_in_two_modes_runs_in_both_and_no_other() {
    let mut builder = ActionRegistryBuilder::new();
    builder.register_widget_action::<TestAction>(Some(ModeId::of::<TestMode>()), done).unwrap();
    builder.register_widget_action::<TestAction>(Some(ModeId::of::<OtherMode>()), done).unwrap();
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

#[test]
fn plugin_debug_emits_owner_name() {
    let kind = ActionKind::Plugin { owner: TypeId::of::<()>(), owner_name: "my_crate::MyPlugin" };
    let dbg = format!("{kind:?}");
    assert!(dbg.contains("my_crate::MyPlugin"), "got {dbg}");
    assert!(dbg.contains("Plugin"), "got {dbg}");
}
