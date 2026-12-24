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

struct First;

impl Attachment for First {
    const TITLE: &'static str = "First";
    type Widget = Editor;
}

struct Second;

impl Attachment for Second {
    const TITLE: &'static str = "Second";
    type Widget = Editor;
}

/// `g d` and `g n` in `First`, and `g d` in `Second`.
fn defaults() -> KeymapRegistry {
    let mut keymaps = KeymapRegistry::new();
    let layer = keymaps.default_keys::<TestPlugin>();
    layer.bind::<First>().func(|_| Ok(())).keys("g d");
    layer.bind::<First>().func(|_| Ok(())).keys("g n");
    layer.bind::<Second>().func(|_| Ok(())).keys("g d");
    keymaps
}

fn bound<M: BindingScope>(keymaps: &KeymapRegistry) -> Vec<String> {
    let bindings = keymaps.layers().iter().flat_map(KeymapLayer::bindings);
    bindings
        .filter(|binding| binding.scope == M::key_scope())
        .map(|binding| binding.sequence.to_string())
        .collect()
}

#[test]
fn unbind_removes_one_binding_from_one_mode() {
    let mut keymaps = defaults();
    keymaps.default_keys::<TestPlugin>().unbind::<First>("g d").unwrap();

    assert_eq!(bound::<First>(&keymaps), ["g n"]);
    assert_eq!(bound::<Second>(&keymaps), ["g d"]);
}

#[test]
fn unbinding_keys_that_are_not_bound_is_an_error() {
    let mut keymaps = defaults();
    let layer = keymaps.default_keys::<TestPlugin>();

    let error = layer.unbind::<Second>("g n").expect_err("only First binds g n");
    assert_eq!(
        error.to_string(),
        "Keymap layer 'keydo_core.defaults' does not bind 'g n' in Second"
    );
}

#[test]
fn clear_empties_one_mode_and_frees_its_prefixes() {
    let mut keymaps = defaults();
    keymaps.default_keys::<TestPlugin>().clear::<First>();
    keymaps.push_layer(LayerId::new("user"), 100).bind::<First>().func(|_| Ok(())).keys("g");

    let trie = keymaps.build_trie(First::key_scope());
    assert!(matches!(
        trie.match_keys(&KeySequence::from("g").chords_only().expect("no leader")),
        KeymapMatch::Exact { .. }
    ));
    assert_eq!(bound::<Second>(&keymaps), ["g d"]);
}

#[test]
fn clear_all_empties_every_mode_of_one_layer() {
    let mut keymaps = defaults();
    let other = keymaps.push_layer(LayerId::new("other"), 0);
    other.bind::<First>().func(|_| Ok(())).keys("x");
    keymaps.default_keys::<TestPlugin>().clear_all();

    assert_eq!(bound::<First>(&keymaps), ["x"]);
    assert!(bound::<Second>(&keymaps).is_empty());
}

#[test]
fn each_plugin_has_one_layer_of_default_keys() {
    let mut keymaps = defaults();
    keymaps.default_keys::<OtherPlugin>().bind::<First>().func(|_| Ok(())).keys("x");

    assert_eq!(keymaps.default_keys::<TestPlugin>().bindings().len(), 3);
    assert_eq!(keymaps.default_keys::<OtherPlugin>().bindings().len(), 1);
    assert_eq!(keymaps.layers().len(), 2);
}
