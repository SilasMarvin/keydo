use super::*;
use crate::action::ActionId;
use crate::action::invocation::ActionInvocation;
use crate::attachment::Attachment;
use crate::keymap::KeySequence;
use crate::keymap::ParamsSource;
use crate::keymap::ScopeOf;
use crate::term::KeyCode;
use crate::term::KeyModifiers;
use crate::tui::widget::WidgetId;
use crate::tui::widget::editor::Editor;
use crate::window::FocusId;

struct First;

impl Attachment for First {
    const TITLE: &'static str = "First";
    type Widget = Editor;
}

fn chords(keys: &str) -> Vec<KeyChord> {
    keys.chars()
        .map(|c| KeyChord { code: KeyCode::Char(c), modifiers: KeyModifiers::empty() })
        .collect()
}

fn action(id: &'static str) -> Binding {
    let invocation = BindingInvocation::Action(ActionInvocation::new(
        ActionId::new(id),
        ParamsSource::Unit,
        Some(WidgetDispatch::Focused),
    ));
    Binding::new(First::key_scope(), KeySequence::new([]), invocation)
}

fn trie_of(bindings: &[(&str, &'static str)]) -> KeymapTrie {
    let mut trie = KeymapTrie::default();
    for (keys, id) in bindings {
        trie.insert(&chords(keys), action(id));
    }
    trie
}

/// The action `keys` fires in `trie`, and whether it waits to see if a longer one follows.
fn fires(trie: &KeymapTrie, keys: &str) -> Option<(&'static str, bool)> {
    let (invocation, waits) = match trie.match_keys(&chords(keys)) {
        KeymapMatch::Exact { invocation } => (invocation, false),
        KeymapMatch::ExactAndPrefix { invocation } => (invocation, true),
        _ => return None,
    };
    let BindingInvocation::Action(invocation) = invocation else { return None };
    Some((invocation.action().as_str(), waits))
}

#[test]
fn a_binding_laid_over_takes_the_keys() {
    let mut trie = trie_of(&[("j", "below.j"), ("x", "below.x")]);
    trie.merge_over(trie_of(&[("j", "top.j")]));

    assert_eq!(fires(&trie, "j"), Some(("top.j", false)));
    assert_eq!(fires(&trie, "x"), Some(("below.x", false)), "the rest are untouched");
}

#[test]
fn a_binding_laid_over_cuts_off_longer_sequences_through_it() {
    let mut trie = trie_of(&[("gg", "below.gg"), ("ge", "below.ge")]);
    trie.merge_over(trie_of(&[("g", "top.g")]));

    assert_eq!(fires(&trie, "g"), Some(("top.g", false)), "g fires without waiting");
    assert!(fires(&trie, "gg").is_none());
}

#[test]
fn a_sequence_laid_over_a_binding_makes_it_wait() {
    let mut trie = trie_of(&[("g", "below.g")]);
    trie.merge_over(trie_of(&[("gg", "top.gg")]));

    assert_eq!(fires(&trie, "g"), Some(("below.g", true)));
    assert_eq!(fires(&trie, "gg"), Some(("top.gg", false)));
}

#[test]
fn pinning_aims_every_widget_action_at_one_widget() {
    let mut trie = trie_of(&[("j", "a"), ("gg", "b")]);
    trie.pin_to(WidgetDispatch::Widget(FocusId::new(WidgetId::from_raw(42))));

    let pinned = FocusId::new(WidgetId::from_raw(42));
    for (_, binding) in trie.flatten() {
        let BindingInvocation::Action(invocation) = binding.invocation else { panic!("an action") };
        assert!(
            matches!(invocation.dispatch(), Some(WidgetDispatch::Widget(id)) if id == pinned),
            "{:?} still targets {:?}",
            invocation.action(),
            invocation.dispatch()
        );
    }
}
