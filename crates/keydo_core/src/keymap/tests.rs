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

#[test]
fn a_risky_chord_warns_once_in_the_editors_own_keys_and_not_in_a_plugins_defaults() {
    let mut keymaps = KeymapRegistry::new();
    keymaps.default_keys::<TestPlugin>().bind::<Scope>().func(|_| Ok(())).keys("Ctrl+i");
    let layer = keymaps.push_layer(LayerId::new("user.keymap"), 100);
    layer.bind::<Scope>().func(|_| Ok(())).keys("Ctrl+i");
    layer.bind::<Scope>().func(|_| Ok(())).keys("Ctrl+i");

    let warnings = keymaps.dangerous_chords();

    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].starts_with("Ctrl+i for an inline binding in layer user.keymap: "));
}

#[test]
fn a_leader_a_terminal_may_take_warns() {
    let mut keymaps = KeymapRegistry::new();
    keymaps.set_leader(KeySequence::from("Ctrl+i")).expect("a leader of chords");

    assert_eq!(
        keymaps.dangerous_chords(),
        ["Ctrl+i for the leader: Terminals often send it as Tab"]
    );
}
