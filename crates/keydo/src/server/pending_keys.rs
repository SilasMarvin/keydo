//! The pending-keys state machine: turns a stream of key presses into
//! binding invocations and raw-replay events by matching against the
//! active mode's keymap trie.
//!
//! Semantics (vim's typeahead, minus `timeoutlen`):
//! - Keys buffer while they form a prefix of some binding. A buffered prefix is withheld
//!   indefinitely — with `j k` bound in insert mode, a typed `j` does not appear on screen until a
//!   following key resolves the sequence. That is deliberate; there is no flush timer.
//! - A key sequence that is both a binding and a prefix of a longer one also waits indefinitely;
//!   the next key either extends it or fires it.
//! - Replayed keys are raw (`noremap` semantics): they are dispatched as terminal events and are
//!   never re-matched against bindings. The NoMatch decision is made against the mode that was
//!   active when the key resolved; a mode change caused by an earlier outcome in the same batch
//!   does not re-interpret later replays.

use crossterm::event::Event as CrosstermEvent;
use keydo_core::keymap::BindingInvocation;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeymapMatch;
use keydo_core::keymap::KeymapTrie;

/// What the runner should do with a resolved key, in order.
pub enum KeyOutcome {
    /// The key is not part of any binding: dispatch the original terminal
    /// event so widgets see exactly what was typed.
    Replay(CrosstermEvent),
    /// A binding fired.
    Invoke(BindingInvocation),
}

/// A key buffered while it is still a prefix of some binding. The original
/// terminal event is kept because [`KeyChord`] is a lossy, one-way
/// normalization (it drops the press/repeat kind, keyboard state, and the
/// SHIFT modifier on chars) — replay must be byte-faithful.
struct BufferedKey {
    chord: KeyChord,
    event: CrosstermEvent,
}

#[derive(Default)]
pub struct PendingKeys {
    buffer: Vec<BufferedKey>,
}

impl PendingKeys {
    /// Feed one key press. Returns the outcomes to process, in order; an
    /// empty result means the key was buffered awaiting more input.
    pub fn on_key(
        &mut self,
        chord: KeyChord,
        event: CrosstermEvent,
        trie: &KeymapTrie,
    ) -> Vec<KeyOutcome> {
        let mut outcomes = Vec::new();
        self.buffer.push(BufferedKey { chord, event });

        while !self.buffer.is_empty() {
            let chords: Vec<KeyChord> = self.buffer.iter().map(|key| key.chord.clone()).collect();
            match trie.r#match(&chords) {
                // Wait for the next key to extend or resolve the sequence.
                KeymapMatch::Prefix | KeymapMatch::ExactAndPrefix { .. } => break,
                KeymapMatch::Exact { invocation } => {
                    outcomes.push(KeyOutcome::Invoke(invocation.clone()));
                    self.buffer.clear();
                }
                KeymapMatch::NoMatch => {
                    // If everything but the last key was withheld as a
                    // binding that is also a prefix, the new key disproved
                    // the longer sequence: fire the binding and re-match
                    // the new key from the root.
                    if let KeymapMatch::ExactAndPrefix { invocation } =
                        trie.r#match(&chords[..chords.len() - 1])
                    {
                        outcomes.push(KeyOutcome::Invoke(invocation.clone()));
                        self.buffer.drain(..self.buffer.len() - 1);
                    } else {
                        // Classic typeahead: the first buffered key is now
                        // provably not part of any binding. Replay it raw
                        // and re-match the remainder, which starts a fresh
                        // sequence of its own.
                        outcomes.push(KeyOutcome::Replay(self.buffer.remove(0).event));
                    }
                }
            }
        }

        outcomes
    }
}

#[cfg(test)]
mod test {
    use crossterm::event::KeyCode;
    use crossterm::event::KeyEvent;
    use crossterm::event::KeyModifiers;
    use keydo_core::action::ActionId;
    use keydo_core::action::ActionInvocation;
    use keydo_core::keymap::ParamsSource;

    use super::*;

    fn chord(c: char) -> KeyChord {
        KeyChord { code: KeyCode::Char(c), modifiers: KeyModifiers::empty() }
    }

    fn invocation(action: &'static str) -> BindingInvocation {
        BindingInvocation::Action(ActionInvocation {
            action: ActionId::new(action),
            params: ParamsSource::static_value(()),
            dispatch: None,
        })
    }

    fn trie(bindings: &[(&str, &'static str)]) -> KeymapTrie {
        let mut trie = KeymapTrie::default();
        for (keys, action) in bindings {
            let chords: Vec<KeyChord> = keys.chars().map(chord).collect();
            trie.insert(&chords, invocation(action));
        }
        trie
    }

    fn press(pending: &mut PendingKeys, trie: &KeymapTrie, c: char) -> Vec<String> {
        let event = CrosstermEvent::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::empty()));
        pending
            .on_key(chord(c), event, trie)
            .into_iter()
            .map(|outcome| match outcome {
                KeyOutcome::Replay(CrosstermEvent::Key(key)) => match key.code {
                    KeyCode::Char(c) => format!("replay:{c}"),
                    code => format!("replay:{code:?}"),
                },
                KeyOutcome::Replay(event) => format!("replay:{event:?}"),
                KeyOutcome::Invoke(BindingInvocation::Action(invocation)) => {
                    format!("invoke:{}", invocation.action.as_str())
                }
                KeyOutcome::Invoke(BindingInvocation::Inline(_)) => "invoke:inline".into(),
            })
            .collect()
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
        // The TODO.md #5 bug: "jj" must insert two j's, not one.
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
}
