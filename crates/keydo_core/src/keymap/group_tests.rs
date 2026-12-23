use super::*;
use crate::tui::widget::editor::Editor;

struct Scope;

impl Attachment for Scope {
    const TITLE: &'static str = "Scope";
    type Widget = Editor;
}

struct Elsewhere;

impl Attachment for Elsewhere {
    const TITLE: &'static str = "Elsewhere";
    type Widget = Editor;
}

fn chords(keys: &str) -> Vec<KeyChord> {
    KeySequence::from(keys).chords_only().expect("keys with no leader")
}

fn noop(_: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
    Ok(())
}

fn layer<'a>(keymaps: &'a mut KeymapRegistry, id: &str, priority: i32) -> &'a mut KeymapLayer {
    keymaps.push_layer(LayerId::new(id), priority)
}

/// `Space g`, named Git, holding `f` and the group `m`, which holds `l`.
fn git() -> KeymapRegistry {
    let mut keymaps = KeymapRegistry::new();
    keymaps.set_leader(KeySequence::from("Space"));
    layer(&mut keymaps, "plugin", 0).group::<Scope>("Leader g", "Git", |git| {
        git.func(noop).title("Fetch").keys("f");
        git.group("m", "Against main", |main| {
            main.func(noop).title("Log").keys("l");
        });
    });
    keymaps
}

/// Each key that can follow `prefix`, as `key:binding+group/keys`.
fn after(keymaps: &KeymapRegistry, prefix: &str) -> Vec<String> {
    let trie = keymaps.build_trie(Scope::key_scope());
    let Some(continuations) = trie.continuations(&chords(prefix)) else { return Vec::new() };
    let describe = |key: &KeyContinuation| {
        let binding = key.binding.as_ref().and_then(|it| it.title.as_deref()).unwrap_or("");
        let group = key.group.as_ref().map_or(String::new(), |group| {
            format!("+{}/{}", group.title.as_deref().unwrap_or(""), group.keys)
        });
        format!("{}:{binding}{group}", key.chord)
    };
    continuations.keys.iter().map(describe).collect()
}

fn title_of(keymaps: &KeymapRegistry, prefix: &str) -> Option<String> {
    let trie = keymaps.build_trie(Scope::key_scope());
    trie.continuations(&chords(prefix))?.title.map(|title| title.to_string())
}

#[test]
fn keys_in_a_group_go_after_its_prefix() {
    let keymaps = git();
    let bound: Vec<String> =
        keymaps.layers()[0].bindings().iter().map(|it| it.sequence.to_string()).collect();
    assert_eq!(bound, ["Leader g f", "Leader g m l"]);

    let trie = keymaps.build_trie(Scope::key_scope());
    assert!(matches!(trie.match_keys(&chords("Space g m l")), KeymapMatch::Exact { .. }));
}

#[test]
fn continuations_name_the_group_and_what_each_key_does() {
    let keymaps = git();
    assert_eq!(after(&keymaps, "Space"), ["g:+Git/2"]);
    assert_eq!(after(&keymaps, "Space g"), ["f:Fetch", "m:+Against main/1"]);
    assert_eq!(title_of(&keymaps, "Space g").as_deref(), Some("Git"));
    assert!(after(&keymaps, "Space g f").is_empty(), "nothing follows a finished sequence");
    assert!(after(&keymaps, "x").is_empty());
}

#[test]
fn any_layer_can_add_to_a_group_and_the_higher_priority_names_it() {
    let mut keymaps = git();
    let user = layer(&mut keymaps, "user", 100);
    user.bind::<Scope>().func(noop).title("Push").keys("Leader g p");
    user.group::<Scope>("Leader g", "Version Control", |_| {});
    layer(&mut keymaps, "later", 0).group::<Scope>("Leader g", "Later", |_| {});

    assert_eq!(after(&keymaps, "Space g"), ["f:Fetch", "m:+Against main/1", "p:Push"]);
    assert_eq!(title_of(&keymaps, "Space g").as_deref(), Some("Version Control"));
}

#[test]
fn naming_a_group_with_no_keys_makes_nothing_wait() {
    let mut keymaps = KeymapRegistry::new();
    let user = layer(&mut keymaps, "user", 0);
    user.group::<Scope>("g", "Goto", |_| {});
    user.group::<Scope>("x", "Nothing", |_| {});
    user.bind::<Scope>().func(noop).keys("g");
    user.bind::<Elsewhere>().func(noop).keys("g g");

    let trie = keymaps.build_trie(Scope::key_scope());
    assert!(matches!(trie.match_keys(&chords("g")), KeymapMatch::Exact { .. }));
    assert!(matches!(trie.match_keys(&chords("x")), KeymapMatch::NoMatch));
}

#[test]
fn a_prefix_that_is_bound_shows_its_binding_and_its_group() {
    let mut keymaps = git();
    layer(&mut keymaps, "user", 100).bind::<Scope>().func(noop).title("Status").keys("Leader g");
    assert_eq!(after(&keymaps, "Space"), ["g:Status+Git/2"]);
}

#[test]
fn a_binding_laid_over_a_group_takes_its_name_too() {
    let keymaps = git();
    let mut trie = keymaps.build_trie(Scope::key_scope());
    let mut top = KeymapRegistry::new();
    layer(&mut top, "top", 0).bind::<Scope>().func(noop).keys("Space g");
    trie.merge_over(top.build_trie(Scope::key_scope()));
    let mut again = KeymapRegistry::new();
    layer(&mut again, "again", 0).bind::<Scope>().func(noop).keys("Space g z");
    trie.merge_over(again.build_trie(Scope::key_scope()));

    let under = trie.continuations(&chords("Space g")).expect("`z` follows");
    assert_eq!(under.keys.len(), 1);
    assert_eq!(under.title, None, "the group the binding cut off does not come back");
}

#[test]
fn unbind_group_removes_the_layers_keys_and_names_under_a_prefix() {
    let mut keymaps = git();
    let plugin = &mut keymaps.layers[0];
    plugin.bind::<Scope>().func(noop).title("Status").keys("Leader g");
    plugin.bind::<Elsewhere>().func(noop).keys("Leader g f");
    plugin.unbind_group::<Scope>("Leader g").expect("it binds keys there");

    let left: Vec<String> = plugin.bindings().iter().map(|it| it.sequence.to_string()).collect();
    assert_eq!(left, ["Leader g", "Leader g f"], "the prefix's own binding, and the other scope's");
    assert!(plugin.groups().is_empty());

    let error = plugin.unbind_group::<Scope>("Leader g").expect_err("nothing is left");
    assert_eq!(error.to_string(), "Keymap layer 'plugin' binds nothing under 'Leader g' in Scope");
}

#[test]
fn clear_forgets_the_names_in_its_scope() {
    let mut keymaps = git();
    keymaps.layers[0].clear::<Scope>();
    assert!(keymaps.layers()[0].groups().is_empty());
}

#[test]
fn continuations_are_in_a_fixed_order() {
    let mut keymaps = KeymapRegistry::new();
    let user = layer(&mut keymaps, "user", 0);
    for key in ["Ctrl+a", "Down", "/", "b", "A", "a", "Space"] {
        user.bind::<Scope>().func(noop).title("").keys(format!("g {key}").as_str());
    }
    let order: Vec<String> = after(&keymaps, "g");
    assert_eq!(order, ["a:", "A:", "b:", "/:", "Down:", "Space:", "Ctrl+a:"]);
}
