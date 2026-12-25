use std::any::TypeId;

use super::PluginHandlers;
use crate::action::Action;
use crate::action::ActionId;
use crate::action::PluginTarget;
use crate::action::registration::register;
use crate::action::registry::ActionKind;
use crate::action::registry::ActionRegistry;
use crate::action::registry::ActionRegistryBuilder;
use crate::action::registry::ActionRegistryError;
use crate::action::registry::RegisterActionError;
use crate::context::CtxMut;
use crate::context::InWindow;
use crate::plugin::Plugin;

struct CountingPlugin;
impl Plugin for CountingPlugin {
    type Requires = ();
}

struct OtherPlugin;
impl Plugin for OtherPlugin {
    type Requires = ();
}

struct CountingAction;
impl Action for CountingAction {
    const ID: &'static str = "test.counting.action";
    const TITLE: &'static str = "Counting Action";
    const DESCRIPTION: &'static str = "Owned by CountingPlugin.";
    const CATEGORY: &'static str = "test";
    type Params = ();
    type Target = PluginTarget<CountingPlugin>;
}

fn count(_: &mut CountingPlugin, _: &(), _: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
    Ok(())
}

fn register_counting_into(builder: &mut ActionRegistryBuilder) {
    let mut handlers = PluginHandlers::<CountingPlugin>::default();
    register::<CountingAction>(builder, &mut handlers, count).expect("counting registers");
    assert!(handlers.get(&ActionId::of::<CountingAction>()).is_some(), "with its handler");
}

#[test]
fn a_plugin_action_registered_outside_its_plugin_is_refused() {
    let mut builder = ActionRegistryBuilder::new();
    let mut handlers = PluginHandlers::<OtherPlugin>::default();

    let result = register::<CountingAction>(&mut builder, &mut handlers, count);

    assert!(result.is_err(), "another plugin's handlers cannot take it");
    assert!(builder.finish().get(&ActionId::of::<CountingAction>()).is_none());
}

#[test]
fn a_plugin_action_records_its_plugin_as_owner() {
    let mut builder = ActionRegistryBuilder::new();
    register_counting_into(&mut builder);
    let registry: ActionRegistry = builder.finish();

    let registered = registry.get(&ActionId::new("test.counting.action")).unwrap();
    match &registered.kind {
        ActionKind::Plugin { owner, owner_name } => {
            assert_eq!(
                *owner,
                TypeId::of::<CountingPlugin>(),
                "registry should store the registrar's plugin TypeId as the owner",
            );
            assert!(
                owner_name.contains("CountingPlugin"),
                "owner_name should include the plugin's type name, got {owner_name:?}",
            );
        }
        other => panic!("expected Plugin kind, got {other:?}"),
    }
}

#[test]
fn a_second_registration_of_one_id_is_refused() {
    let mut builder = ActionRegistryBuilder::new();
    register_counting_into(&mut builder);

    let result = builder.register_plugin_action::<CountingAction>();
    assert!(
        matches!(
            result,
            Err(ActionRegistryError::Register {
                source: RegisterActionError::DuplicateActionId { .. },
            })
        ),
        "second register_plugin_action for the same id should fail with DuplicateActionId, got {result:?}",
    );
}
