use super::*;
use crate::attachment::Attachment;
use crate::tui::widget::editor::Editor;

struct TestPlugin;

impl Plugin for TestPlugin {
    type Requires = ();
}

struct OtherPlugin;

impl Plugin for OtherPlugin {
    type Requires = ();
}

struct Scope;

impl Attachment for Scope {
    const TITLE: &'static str = "Scope";
    type Widget = Editor;
}

#[test]
fn each_plugin_has_one_layer_of_default_keys() {
    let mut keymaps = KeymapRegistry::new();
    keymaps.default_keys::<TestPlugin>().bind::<Scope>().func(|_| Ok(())).keys("a");
    keymaps.default_keys::<OtherPlugin>().bind::<Scope>().func(|_| Ok(())).keys("a");
    keymaps.default_keys::<TestPlugin>().bind::<Scope>().func(|_| Ok(())).keys("b");

    assert_eq!(keymaps.default_keys::<TestPlugin>().bindings().len(), 2);
    assert_eq!(keymaps.default_keys::<OtherPlugin>().bindings().len(), 1);
    assert_eq!(keymaps.layers().len(), 2);
}
