use std::any::TypeId;

use crossterm::event::KeyEvent;

use super::*;
use crate::action::ActionId;
use crate::action::invocation::ActionInvocation;
use crate::keymap::Binding;
use crate::keymap::KeyScope;
use crate::keymap::KeySequence;
use crate::keymap::ParamsSource;
use crate::term::KeyModifiers;

fn chord(c: char) -> KeyChord {
    KeyChord { code: KeyCode::Char(c), modifiers: KeyModifiers::empty() }
}

fn invocation(action: &'static str) -> BindingInvocation {
    BindingInvocation::Action(ActionInvocation::new(
        ActionId::new(action),
        ParamsSource::static_value(()),
        None,
    ))
}

fn trie(bindings: &[(&str, &'static str)]) -> KeymapTrie {
    let mut trie = KeymapTrie::default();
    for (keys, action) in bindings {
        let chords: Vec<KeyChord> = keys.chars().map(chord).collect();
        let scope = KeyScope::Mode { widget_type: TypeId::of::<()>(), mode: MODE };
        let sequence = KeySequence::new(chords.clone());
        trie.insert(&chords, Binding::new(scope, sequence, invocation(action)));
    }
    trie
}

const MODE: ModeId = ModeId::new("test.normal");

fn press_counted(
    pending: &mut PendingKeys,
    trie: &KeymapTrie,
    c: char,
    counts: bool,
) -> Vec<String> {
    press_in_mode(pending, trie, c, MODE, counts)
}

fn press_in_mode(
    pending: &mut PendingKeys,
    trie: &KeymapTrie,
    c: char,
    mode: ModeId,
    counts: bool,
) -> Vec<String> {
    let event = CrosstermEvent::Key(KeyEvent::from(crossterm::event::KeyCode::Char(c)));
    feed(pending, trie, Some(chord(c)), event, mode, counts)
}

/// A key keydo has no name for, such as Menu.
fn press_unnamed(pending: &mut PendingKeys, trie: &KeymapTrie) -> Vec<String> {
    let event = CrosstermEvent::Key(KeyEvent::from(crossterm::event::KeyCode::Menu));
    feed(pending, trie, None, event, MODE, true)
}

fn feed(
    pending: &mut PendingKeys,
    trie: &KeymapTrie,
    chord: Option<KeyChord>,
    event: CrosstermEvent,
    mode: ModeId,
    counts: bool,
) -> Vec<String> {
    pending
        .on_key(chord, event, trie, mode, counts)
        .into_iter()
        .map(|outcome| match outcome {
            KeyOutcome::Replay(CrosstermEvent::Key(key)) => match key.code {
                crossterm::event::KeyCode::Char(c) => format!("replay:{c}"),
                code => format!("replay:{code:?}"),
            },
            KeyOutcome::Replay(event) => format!("replay:{event:?}"),
            KeyOutcome::Invoke { invocation, pending_keys } => {
                let name = match invocation {
                    BindingInvocation::Action(invocation) => {
                        invocation.action().as_str().to_string()
                    }
                    BindingInvocation::Inline(_) => "inline".into(),
                };
                match pending_keys.count {
                    Some(count) => format!("invoke:{name}:{count}"),
                    None => format!("invoke:{name}"),
                }
            }
        })
        .collect()
}

fn press(pending: &mut PendingKeys, trie: &KeymapTrie, c: char) -> Vec<String> {
    press_counted(pending, trie, c, false)
}

#[test]
fn a_snapshot_displays_count_then_keys() {
    let snapshot = PendingKeysSnapshot { keys: vec![chord('g')], count: NonZeroUsize::new(3) };
    assert_eq!(snapshot.to_string(), "3g");
    assert!(!snapshot.is_empty());
    assert!(PendingKeysSnapshot::default().is_empty());
}

#[test]
fn a_snapshot_in_flight_is_what_the_machine_reports() {
    let trie = trie(&[("d", "delete")]);
    let mut pending = PendingKeys::default();

    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    let event = CrosstermEvent::Key(KeyEvent::from(crossterm::event::KeyCode::Char('d')));
    let outcomes = pending.on_key(Some(chord('d')), event, &trie, MODE, true);
    let [KeyOutcome::Invoke { pending_keys, .. }] = outcomes.as_slice() else {
        panic!("the binding fired");
    };
    assert!(pending.snapshot().is_empty(), "resolving emptied the buffer and took the count");

    pending.set_in_flight(Some(pending_keys.clone()));
    assert_eq!(pending.snapshot().to_string(), "3d", "so this is where the count lives");

    pending.set_in_flight(None);
    assert!(pending.snapshot().is_empty(), "until the action it fired returns");
}

#[test]
fn a_key_buffered_behind_a_fired_sequence_waits_its_turn() {
    let trie = trie(&[("a", "one"), ("abc", "three"), ("qz", "wait")]);
    let mut pending = PendingKeys::default();

    for key in ['3', 'a', 'b'] {
        assert_eq!(press_counted(&mut pending, &trie, key, true), Vec::<String>::new());
    }
    assert_eq!(
        press_counted(&mut pending, &trie, 'q', true),
        ["invoke:one:3", "replay:b"],
        "`abq` disproved `abc`, so the `a` in it fires and `b` replays"
    );
    assert_eq!(pending.snapshot().to_string(), "q", "and `q` is left towards `qz`");

    pending.set_in_flight(Some(PendingKeysSnapshot {
        keys: vec![chord('a')],
        count: NonZeroUsize::new(3),
    }));
    assert_eq!(pending.snapshot().to_string(), "3a", "which `q` does not show through");
}

#[test]
fn exact_match_fires() {
    let trie = trie(&[("d", "delete")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'd'), ["invoke:delete"]);
}

#[test]
fn unbound_key_replays() {
    let trie = trie(&[("d", "delete")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'x'), ["replay:x"]);

    // Same for a completely empty keymap.
    let empty = KeymapTrie::default();
    assert_eq!(press(&mut pending, &empty, 'x'), ["replay:x"]);
}

#[test]
fn prefix_buffers_until_resolved() {
    let trie = trie(&[("jk", "escape")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'j'), Vec::<String>::new());
    assert_eq!(press(&mut pending, &trie, 'k'), ["invoke:escape"]);
}

#[test]
fn broken_prefix_replays_head_and_keeps_matching_tail() {
    // "jj" must insert two j's, not one.
    let trie = trie(&[("jk", "escape")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'j'), Vec::<String>::new());
    // [j, j] fails, but the second j starts the prefix over.
    assert_eq!(press(&mut pending, &trie, 'j'), ["replay:j"]);
    // ...so it still completes the binding.
    assert_eq!(press(&mut pending, &trie, 'k'), ["invoke:escape"]);
}

#[test]
fn nomatch_cascade_replays_everything_in_order() {
    let trie = trie(&[("abc", "deep")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'a'), Vec::<String>::new());
    assert_eq!(press(&mut pending, &trie, 'b'), Vec::<String>::new());
    assert_eq!(press(&mut pending, &trie, 'x'), ["replay:a", "replay:b", "replay:x"]);
}

#[test]
fn rematched_tail_can_fire_a_binding() {
    let trie = trie(&[("jj", "down"), ("x", "delete")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'j'), Vec::<String>::new());
    // j replays raw; x re-matches from the root and fires.
    assert_eq!(press(&mut pending, &trie, 'x'), ["replay:j", "invoke:delete"]);
}

#[test]
fn rematched_tail_can_start_a_new_prefix() {
    let trie = trie(&[("jj", "down"), ("xy", "swap")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'j'), Vec::<String>::new());
    // j replays; x stays buffered as the start of "xy".
    assert_eq!(press(&mut pending, &trie, 'x'), ["replay:j"]);
    assert_eq!(press(&mut pending, &trie, 'y'), ["invoke:swap"]);
}

#[test]
fn exact_and_prefix_waits_then_fires_longer() {
    let trie = trie(&[("j", "down"), ("jk", "escape")]);
    let mut pending = PendingKeys::default();
    // j is withheld: it could still become "jk".
    assert_eq!(press(&mut pending, &trie, 'j'), Vec::<String>::new());
    assert_eq!(press(&mut pending, &trie, 'k'), ["invoke:escape"]);
}

#[test]
fn exact_and_prefix_fires_shorter_on_mismatch() {
    let trie = trie(&[("j", "down"), ("jk", "escape"), ("x", "delete")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'j'), Vec::<String>::new());
    // x disproves "jk": fire "j", then x fires its own binding.
    assert_eq!(press(&mut pending, &trie, 'x'), ["invoke:down", "invoke:delete"]);
}

#[test]
fn exact_and_prefix_repeat_fires_one_behind() {
    let trie = trie(&[("j", "down"), ("jk", "escape")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press(&mut pending, &trie, 'j'), Vec::<String>::new());
    // Each additional j fires the previous one and is itself withheld.
    assert_eq!(press(&mut pending, &trie, 'j'), ["invoke:down"]);
    assert_eq!(press(&mut pending, &trie, 'j'), ["invoke:down"]);
    // A non-j, non-k key fires the held j and replays itself.
    assert_eq!(press(&mut pending, &trie, 'x'), ["invoke:down", "replay:x"]);
}

#[test]
fn count_accumulates_and_fires_with_the_binding() {
    let trie = trie(&[("j", "down")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '1', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, '2', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), ["invoke:down:12"]);
    // The count is consumed: the next press fires without one.
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), ["invoke:down"]);
}

#[test]
fn count_survives_a_multi_key_sequence() {
    let trie = trie(&[("gg", "file_start")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'g', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'g', true), ["invoke:file_start:3"]);
}

#[test]
fn zero_only_continues_a_count() {
    let trie = trie(&[("j", "down")]);
    let mut pending = PendingKeys::default();
    // No pending count: 0 is an ordinary (here unbound) key.
    assert_eq!(press_counted(&mut pending, &trie, '0', true), ["replay:0"]);
    // With one: it is a digit.
    assert_eq!(press_counted(&mut pending, &trie, '1', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, '0', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), ["invoke:down:10"]);
}

#[test]
fn count_is_discarded_when_the_sequence_replays() {
    let trie = trie(&[("j", "down")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'x', true), ["replay:x"]);
    // Raw events cannot carry a count; it does not leak onto later keys.
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), ["invoke:down"]);
}

#[test]
fn digits_are_ordinary_keys_when_counts_are_off() {
    let trie = trie(&[("j", "down")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', false), ["replay:3"]);
}

#[test]
fn digit_ending_a_sequence_replays_it_and_starts_a_count() {
    let trie = trie(&[("gg", "file_start")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, 'g', true), Vec::<String>::new());
    // [g, 3] matches nothing: g replays raw, and the 3 restarts from
    // the root as a fresh count.
    assert_eq!(press_counted(&mut pending, &trie, '3', true), ["replay:g"]);
    assert_eq!(press_counted(&mut pending, &trie, 'g', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'g', true), ["invoke:file_start:3"]);
}

#[test]
fn fired_snapshot_carries_the_matched_keys() {
    let trie = trie(&[("gg", "file_start")]);
    let mut pending = PendingKeys::default();
    press_counted(&mut pending, &trie, 'g', true);
    let event = CrosstermEvent::Key(KeyEvent::from(crossterm::event::KeyCode::Char('g')));
    let outcomes = pending.on_key(Some(chord('g')), event, &trie, MODE, true);
    let [KeyOutcome::Invoke { pending_keys, .. }] = outcomes.as_slice() else {
        panic!("expected a single invoke");
    };
    assert_eq!(pending_keys.keys, vec![chord('g'), chord('g')]);
}

#[test]
fn an_unnamed_key_breaks_the_sequence_and_its_count() {
    let trie = trie(&[("gg", "file_start")]);
    let mut pending = PendingKeys::default();
    press_counted(&mut pending, &trie, '3', true);
    press_counted(&mut pending, &trie, 'g', true);
    assert_eq!(press_unnamed(&mut pending, &trie), ["replay:g", "replay:Menu"]);
    assert_eq!(press_counted(&mut pending, &trie, 'g', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'g', true), ["invoke:file_start"]);
}

#[test]
fn an_unnamed_key_fires_the_binding_it_cut_short() {
    let trie = trie(&[("j", "down"), ("jk", "escape")]);
    let mut pending = PendingKeys::default();
    press_counted(&mut pending, &trie, 'j', true);
    assert_eq!(press_unnamed(&mut pending, &trie), ["invoke:down", "replay:Menu"]);
    assert!(pending.snapshot().is_empty());
}

#[test]
fn count_goes_to_the_first_binding_that_fires() {
    let trie = trie(&[("j", "down"), ("jk", "escape"), ("x", "delete")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), Vec::<String>::new());
    // x disproves "jk": the held j fires with the count, x without.
    assert_eq!(press_counted(&mut pending, &trie, 'x', true), ["invoke:down:3", "invoke:delete"]);
}

#[test]
fn count_dies_when_its_sequence_replays_even_if_a_binding_follows() {
    let trie = trie(&[("ax", "alpha"), ("b", "bee")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'a', true), Vec::<String>::new());
    // The count was typed for the dead "a..." sequence, not for b.
    assert_eq!(press_counted(&mut pending, &trie, 'b', true), ["replay:a", "invoke:bee"]);
}

#[test]
fn count_does_not_leak_across_a_replay_into_a_later_sequence() {
    let trie = trie(&[("jk", "escape")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), Vec::<String>::new());
    // [j, j] disproves the count's sequence; the second j re-buffers...
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), ["replay:j"]);
    // ...and the binding it eventually completes fires without the
    // stale count.
    assert_eq!(press_counted(&mut pending, &trie, 'k', true), ["invoke:escape"]);
}

#[test]
fn digit_disproving_a_held_binding_starts_a_new_count() {
    // 3j5j must move down 8: the 5 disproves the held j..., the j
    // fires with 3, and the 5 restarts from the root as a new count.
    let trie = trie(&[("j", "down"), ("jk", "escape")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, '5', true), ["invoke:down:3"]);
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'x', true), ["invoke:down:5", "replay:x"]);
}

#[test]
fn digit_after_a_replayed_sequence_starts_a_new_count() {
    let trie = trie(&[("ax", "alpha"), ("j", "down")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'a', true), Vec::<String>::new());
    // The 3 dies with the a... sequence; the 5 begins a new count.
    assert_eq!(press_counted(&mut pending, &trie, '5', true), ["replay:a"]);
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), ["invoke:down:5"]);
}

#[test]
fn zero_after_resolution_stays_a_key() {
    let trie = trie(&[("j", "down"), ("jk", "escape")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), Vec::<String>::new());
    // 0 cannot start a count, so it resolves as an ordinary key.
    assert_eq!(press_counted(&mut pending, &trie, '0', true), ["invoke:down", "replay:0"]);
}

#[test]
fn count_is_dropped_on_mode_change() {
    let trie = trie(&[("j", "down")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '3', true), Vec::<String>::new());
    let other = ModeId::new("test.select");
    assert_eq!(press_in_mode(&mut pending, &trie, 'j', other, true), ["invoke:down"]);
}

#[test]
fn withheld_keys_are_dropped_on_mode_change() {
    let trie = trie(&[("jk", "escape")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), Vec::<String>::new());
    // The withheld j belonged to the old mode: the k matches from the
    // root alone instead of completing jk.
    let other = ModeId::new("test.select");
    assert_eq!(pending.unfinished(MODE), [chord('j')]);
    assert!(pending.unfinished(other).is_empty(), "so nothing is offered to follow it");
    assert_eq!(press_in_mode(&mut pending, &trie, 'k', other, true), ["replay:k"]);
}

#[test]
fn withheld_binding_fires_even_under_a_deeper_dead_sequence() {
    // "a" is a binding and a prefix of "abc"; "ab" keeps it withheld.
    let trie = trie(&[("a", "alpha"), ("abc", "deep")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, 'a', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'b', true), Vec::<String>::new());
    // x disproves "abc": the held "a" fires; b and x replay.
    assert_eq!(
        press_counted(&mut pending, &trie, 'x', true),
        ["invoke:alpha", "replay:b", "replay:x"]
    );
}

#[test]
fn longest_withheld_binding_wins() {
    let trie = trie(&[("a", "alpha"), ("ab", "beta"), ("abc", "deep")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, '2', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'a', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'b', true), Vec::<String>::new());
    // x disproves "abc": "ab" (not "a") fires, with the count.
    assert_eq!(press_counted(&mut pending, &trie, 'x', true), ["invoke:beta:2", "replay:x"]);
}

#[test]
fn exact_binding_in_a_rematched_remainder_fires() {
    // After a replays raw, the remainder restarts from the root, where
    // b is a complete binding even though [b, q] matches nothing.
    let trie = trie(&[("abc", "deep"), ("b", "bee")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, 'a', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'b', true), Vec::<String>::new());
    assert_eq!(
        press_counted(&mut pending, &trie, 'q', true),
        ["replay:a", "invoke:bee", "replay:q"]
    );
}

#[test]
fn exact_binding_fires_in_the_remainder_of_a_disproved_hold() {
    let trie = trie(&[("a", "alpha"), ("abc", "deep"), ("b", "bee")]);
    let mut pending = PendingKeys::default();
    assert_eq!(press_counted(&mut pending, &trie, 'a', true), Vec::<String>::new());
    assert_eq!(press_counted(&mut pending, &trie, 'b', true), Vec::<String>::new());
    // The held a fires; the remainder's b fires on its own; q replays.
    assert_eq!(
        press_counted(&mut pending, &trie, 'q', true),
        ["invoke:alpha", "invoke:bee", "replay:q"]
    );
}

#[test]
fn live_snapshot_shows_what_is_mid_typed() {
    let trie = trie(&[("gg", "file_start")]);
    let mut pending = PendingKeys::default();
    assert!(pending.snapshot().is_empty());
    press_counted(&mut pending, &trie, '3', true);
    press_counted(&mut pending, &trie, 'g', true);
    let snapshot = pending.snapshot();
    assert_eq!(snapshot.keys, vec![chord('g')]);
    assert_eq!(snapshot.count, NonZeroUsize::new(3));
    // Firing consumes it all.
    press_counted(&mut pending, &trie, 'g', true);
    assert!(pending.snapshot().is_empty());
}

#[test]
fn count_caps_at_u16_max() {
    let trie = trie(&[("j", "down")]);
    let mut pending = PendingKeys::default();
    for _ in 0..7 {
        assert_eq!(press_counted(&mut pending, &trie, '9', true), Vec::<String>::new());
    }
    assert_eq!(press_counted(&mut pending, &trie, 'j', true), ["invoke:down:65535"]);
}
