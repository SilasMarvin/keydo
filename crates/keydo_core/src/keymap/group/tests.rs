use super::*;
use crate::action::Action;
use crate::action::PluginTarget;
use crate::action::registry::ActionRegistryBuilder;
use crate::attachment::Attachment;
use crate::keymap::KeyChord;
use crate::keymap::KeymapMatch;
use crate::keymap::KeymapRegistry;
use crate::keymap::LayerId;
use crate::keymap::ScopeOf;
use crate::keymap::continuation::KeyContinuation;
use crate::plugin::Plugin;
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

/// `Space g`, titled Git, holding `f` and the group `m`, which holds `l`.
fn git() -> KeymapRegistry {
    let mut keymaps = KeymapRegistry::new();
    keymaps.set_leader(KeySequence::from("Space"));
    let plugin = layer(&mut keymaps, "plugin", 0);
    let mut git = plugin.group::<Scope>("Leader g").title("Git");
    git.func(noop).title("Fetch").keys("f");
    let mut main = git.group("m").title("Against main");
    main.func(noop).title("Log").keys("l");
    keymaps
}

/// Each key that can follow `prefix`, as `key:binding+group/keys`.
fn after(keymaps: &KeymapRegistry, prefix: &str) -> Vec<String> {
    let trie = keymaps.build_trie(Scope::key_scope());
    let Some(continuations) = trie.continuations(&chords(prefix)) else { return Vec::new() };
    let describe = |key: &KeyContinuation| {
        let binding = key.binding.as_ref().and_then(|it| it.title.as_deref()).unwrap_or("");
        let group = key.group.as_ref().map_or(String::new(), |group| {
            format!("+{}/{}", group.title.as_deref().unwrap_or(""), group.key_count)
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
fn continuations_title_the_group_and_what_each_key_does() {
    let keymaps = git();
    assert_eq!(after(&keymaps, "Space"), ["g:+Git/2"]);
    assert_eq!(after(&keymaps, "Space g"), ["f:Fetch", "m:+Against main/1"]);
    assert_eq!(title_of(&keymaps, "Space g").as_deref(), Some("Git"));
    assert!(after(&keymaps, "Space g f").is_empty(), "nothing follows a finished sequence");
    assert!(after(&keymaps, "x").is_empty());
}

#[test]
fn any_layer_can_add_to_a_group_and_the_higher_priority_titles_it() {
    let mut keymaps = git();
    let user = layer(&mut keymaps, "user", 100);
    user.bind::<Scope>().func(noop).title("Push").keys("Leader g p");
    user.group::<Scope>("Leader g").title("Version Control");
    layer(&mut keymaps, "later", 0).group::<Scope>("Leader g").title("Later");

    assert_eq!(after(&keymaps, "Space g"), ["f:Fetch", "m:+Against main/1", "p:Push"]);
    assert_eq!(title_of(&keymaps, "Space g").as_deref(), Some("Version Control"));
}

#[test]
fn joining_a_group_leaves_its_title_alone() {
    let mut keymaps = git();
    let user = layer(&mut keymaps, "user", 100);
    user.group::<Scope>("Leader g").func(noop).title("Push").keys("p");

    assert_eq!(after(&keymaps, "Space g"), ["f:Fetch", "m:+Against main/1", "p:Push"]);
    assert_eq!(title_of(&keymaps, "Space g").as_deref(), Some("Git"));
}

#[test]
#[should_panic(expected = "'Leader g x' is bound in the group 'Leader g'")]
fn keys_that_repeat_the_groups_leader_panic() {
    let mut keymaps = KeymapRegistry::new();
    layer(&mut keymaps, "user", 0).group::<Scope>("Leader g").func(noop).keys("Leader g x");
}

#[test]
fn the_leader_alone_is_a_key_in_a_group() {
    let mut keymaps = KeymapRegistry::new();
    let user = layer(&mut keymaps, "user", 0);
    user.group::<Scope>("Leader").func(noop).keys("Leader");
    user.group::<Scope>("Leader").group("Leader").func(noop).keys("g");
    user.group::<Scope>("Leader g").func(noop).keys("Leader");

    let bound: Vec<String> = user.bindings().iter().map(|it| it.sequence.to_string()).collect();
    assert_eq!(bound, ["Leader Leader", "Leader Leader g", "Leader g Leader"]);
}

#[test]
fn a_key_can_repeat_a_prefix_that_is_not_the_leader() {
    let mut keymaps = KeymapRegistry::new();
    let user = layer(&mut keymaps, "user", 0);
    user.group::<Scope>("g").func(noop).keys("g");
    assert_eq!(user.bindings()[0].sequence.to_string(), "g g");
}

#[test]
fn a_binding_goes_by_its_own_title_then_its_actions() {
    struct Named;
    impl Action for Named {
        const ID: &'static str = "test.named";
        const TITLE: &'static str = "The Action";
        const DESCRIPTION: &'static str = "";
        const CATEGORY: &'static str = "";
        type Params = ();
        type Target = PluginTarget<Owner>;
    }
    struct Owner;
    impl Plugin for Owner {
        type Requires = ();
    }

    let mut actions = ActionRegistryBuilder::new();
    actions.register_plugin_action::<Named>().expect("it registers");
    let actions = actions.finish().expect("the registry builds");
    let mut keymaps = KeymapRegistry::new();
    let user = layer(&mut keymaps, "user", 0);
    user.bind::<Scope>().action::<Named>().keys("a");
    user.bind::<Scope>().action::<Named>().title("Its Own").keys("b");
    user.bind::<Scope>().func(noop).keys("c");

    let titles: Vec<&str> = user.bindings().iter().map(|it| it.title_in(&actions)).collect();
    assert_eq!(titles, ["The Action", "Its Own", "Inline Action"]);
}

#[test]
fn titling_a_group_with_no_keys_makes_nothing_wait() {
    let mut keymaps = KeymapRegistry::new();
    let user = layer(&mut keymaps, "user", 0);
    user.group::<Scope>("g").title("Goto");
    user.group::<Scope>("x").title("Nothing");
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
fn a_binding_laid_over_a_group_takes_its_title_too() {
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
fn a_group_laid_over_another_keeps_its_title_unless_it_has_its_own() {
    let laid_over = |title: Option<&str>| {
        let mut top = KeymapRegistry::new();
        let group = layer(&mut top, "top", 0).group::<Scope>("Space g");
        let mut group = match title {
            Some(title) => group.title(title),
            None => group,
        };
        group.func(noop).keys("z");
        let mut trie = git().build_trie(Scope::key_scope());
        trie.merge_over(top.build_trie(Scope::key_scope()));
        trie.continuations(&chords("Space g")).expect("keys follow").title
    };
    assert_eq!(laid_over(None).as_deref(), Some("Git"));
    assert_eq!(laid_over(Some("Popup")).as_deref(), Some("Popup"));
}

#[test]
fn unbind_group_removes_the_layers_keys_and_titles_under_a_prefix() {
    let mut keymaps = git();
    let plugin = &mut keymaps.layers[0];
    plugin.bind::<Scope>().func(noop).title("Status").keys("Leader g");
    plugin.bind::<Elsewhere>().func(noop).keys("Leader g f");
    plugin.unbind_group::<Scope>("Leader g").expect("it binds keys there");

    let left: Vec<String> = plugin.bindings().iter().map(|it| it.sequence.to_string()).collect();
    assert_eq!(left, ["Leader g", "Leader g f"], "the prefix's own binding, and the other scope's");
    assert!(plugin.groups.is_empty());

    let error = plugin.unbind_group::<Scope>("Leader g").expect_err("nothing is left");
    assert_eq!(error.to_string(), "Keymap layer 'plugin' binds nothing under 'Leader g' in Scope");
}

#[test]
fn unbind_group_removes_a_title_whose_keys_are_gone() {
    let mut keymaps = KeymapRegistry::new();
    let user = layer(&mut keymaps, "user", 0);
    user.group::<Scope>("g").title("Goto").func(noop).keys("a");
    user.unbind::<Scope>("g a").expect("it is bound");

    user.unbind_group::<Scope>("g").expect("the title is left to remove");
    assert!(user.groups.is_empty());
}

#[test]
fn clearing_forgets_titles_as_it_forgets_keys() {
    let mut keymaps = git();
    let plugin = &mut keymaps.layers[0];
    plugin.group::<Elsewhere>("g").title("Goto");

    plugin.clear::<Scope>();
    let left: Vec<&str> = plugin.groups.iter().map(|it| it.title.as_str()).collect();
    assert_eq!(left, ["Goto"], "the other scope's");

    plugin.clear_all();
    assert!(plugin.groups.is_empty());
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
