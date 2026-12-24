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
//!   does not re-interpret later replays. The same staleness window applies to digit
//!   classification: a digit swallowed as a count just before a queued mode change lands is
//!   discarded by the reset.
//! - In modes that opt in ([`ModeId::counts`]), plain digit keys typed before a sequence accumulate
//!   a count prefix (`3w`); `1-9` start a count and `0` only continues one, so `0` stays bindable.
//!   The count is handed to the first binding that fires and dies when its sequence resolves to raw
//!   replays instead. Digits are ordinary keys while a sequence is pending, but once it resolves,
//!   the keys that restart from the root can begin a new count — `3j5j` moves down 8.
//! - All pending state is mode-scoped: when a key arrives in a different mode than the last one,
//!   the count and any withheld keys are dropped — they were typed against the old mode's bindings,
//!   and replaying them into the new mode would feed it stale input.

use std::num::NonZeroUsize;

use crossterm::event::Event as CrosstermEvent;

use crate::keymap::BindingInvocation;
use crate::keymap::KeyChord;
use crate::keymap::KeymapMatch;
use crate::keymap::KeymapTrie;
use crate::mode::ModeId;
use crate::term::KeyCode;

/// A copy of the pending-key state at the moment it was taken.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PendingKeysSnapshot {
    /// The keys typed so far, or those that fired the action, then any it has taken since.
    pub keys: Vec<KeyChord>,
    /// The count prefix typed before the sequence (`3w`).
    pub count: Option<NonZeroUsize>,
}

impl PendingKeysSnapshot {
    #[doc(hidden)]
    pub fn new(keys: Vec<KeyChord>, count: Option<NonZeroUsize>) -> Self {
        Self { keys, count }
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.count.is_none()
    }
}

/// vim's `showcmd` shape: the count then the chords, `3g`.
impl std::fmt::Display for PendingKeysSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(count) = self.count {
            write!(f, "{count}")?;
        }
        for key in &self.keys {
            write!(f, "{key}")?;
        }
        Ok(())
    }
}

/// What the runner should do with a resolved key, in order.
#[doc(hidden)]
#[derive(Debug)]
pub enum KeyOutcome {
    /// The key is not part of any binding: dispatch the original terminal
    /// event so widgets see exactly what was typed.
    Replay(CrosstermEvent),
    /// A binding fired, with the pending-keys snapshot from the instant
    /// it resolved.
    Invoke { invocation: BindingInvocation, pending_keys: PendingKeysSnapshot },
}

/// A key buffered while it is still a prefix of some binding. The original
/// terminal event is kept because [`KeyChord`] is a lossy, one-way
/// normalization (it drops the press/repeat kind, keyboard state, and the
/// SHIFT modifier on chars) — replay must be byte-faithful.
struct BufferedKey {
    /// `None` for a key keydo has no name for, which no binding matches.
    chord: Option<KeyChord>,
    event: CrosstermEvent,
}

#[derive(Default)]
pub struct PendingKeys {
    buffer: Vec<BufferedKey>,
    /// Accumulated count prefix; 0 means none. Capped at `u16::MAX` so a
    /// stray `999999999w` cannot stall per-count motion loops.
    count: u32,
    /// The single mode every piece of pending state above was typed in.
    /// Modes only change between keystrokes, so one slot is enough; it is
    /// the change-detection memory for [`PendingKeys::enter_mode`].
    mode: Option<ModeId>,
    /// The keys that fired the invocation currently running, if one is.
    in_flight: Option<PendingKeysSnapshot>,
}

impl PendingKeys {
    /// The keys in effect: what fired the invocation now running, else what has accumulated since.
    pub fn snapshot(&self) -> PendingKeysSnapshot {
        if let Some(in_flight) = &self.in_flight {
            return in_flight.clone();
        }
        PendingKeysSnapshot {
            keys: self.buffer.iter().filter_map(|key| key.chord.clone()).collect(),
            count: NonZeroUsize::new(self.count as usize),
        }
    }

    /// Whether keys typed so far wait on the next one to resolve.
    pub fn is_mid_sequence(&self) -> bool {
        !self.buffer.is_empty()
    }

    /// The keys waiting on another to finish a sequence in `mode`. Empty when there are none, or
    /// they were typed in another mode and the next key will drop them.
    pub fn unfinished(&self, mode: ModeId) -> Vec<KeyChord> {
        if self.mode != Some(mode) {
            return Vec::new();
        }
        self.buffer.iter().filter_map(|key| key.chord.clone()).collect()
    }

    /// What fired the invocation now running; `None` when no key did.
    pub fn fired(&self) -> Option<&PendingKeysSnapshot> {
        self.in_flight.as_ref()
    }

    /// What an action that no key fired runs with: the count typed so far, and no keys.
    pub fn typed_count(&self) -> PendingKeysSnapshot {
        PendingKeysSnapshot { keys: Vec::new(), count: NonZeroUsize::new(self.count as usize) }
    }

    /// Returns what was in effect before, for the caller to put back.
    pub fn set_in_flight(
        &mut self,
        keys: Option<PendingKeysSnapshot>,
    ) -> Option<PendingKeysSnapshot> {
        std::mem::replace(&mut self.in_flight, keys)
    }

    /// Snapshot the state resolving into a binding: the `matched` chords
    /// that fired it plus the accumulated count, which is consumed here.
    fn take_snapshot(&mut self, matched: usize) -> PendingKeysSnapshot {
        PendingKeysSnapshot {
            keys: self.buffer[..matched].iter().filter_map(|key| key.chord.clone()).collect(),
            count: NonZeroUsize::new(std::mem::take(&mut self.count) as usize),
        }
    }

    /// The digit value of the chord if it extends the count prefix: a plain
    /// digit, where `1-9` start a count and `0` only continues one (so `0`
    /// stays bindable).
    fn count_digit(&self, chord: &KeyChord) -> Option<u32> {
        if !chord.modifiers.is_empty() {
            return None;
        }
        let KeyCode::Char(c) = chord.code else { return None };
        let digit = c.to_digit(10)?;
        (digit != 0 || self.count != 0).then_some(digit)
    }

    fn accumulate_count(&mut self, digit: u32) {
        self.count = self.count.saturating_mul(10).saturating_add(digit).min(u16::MAX as u32);
    }

    /// Consume leading count digits from the buffer. Applies whenever the
    /// buffer (re)starts from the trie root: digits there begin a new count
    /// exactly as if freshly typed, so `3j5j` moves down 8.
    fn absorb_leading_count_digits(&mut self, counts: bool) {
        if !counts {
            return;
        }
        while let Some(digit) =
            self.buffer.first().and_then(|key| key.chord.as_ref()).and_then(|c| self.count_digit(c))
        {
            self.accumulate_count(digit);
            self.buffer.remove(0);
        }
    }

    /// Note the mode the current key arrived in. Pending state is scoped
    /// to the mode it was typed in: a count or withheld prefix targets the
    /// old mode's bindings, so a mode change discards both.
    fn enter_mode(&mut self, mode: ModeId) {
        if self.mode.replace(mode) != Some(mode) {
            self.count = 0;
            self.buffer.clear();
        }
    }

    /// Feed one key press. Returns the outcomes to process, in order; an
    /// empty result means the key was buffered awaiting more input.
    pub fn on_key(
        &mut self,
        chord: Option<KeyChord>,
        event: CrosstermEvent,
        trie: &KeymapTrie,
        mode: ModeId,
        counts: bool,
    ) -> Vec<KeyOutcome> {
        self.enter_mode(mode);

        if counts
            && self.buffer.is_empty()
            && let Some(digit) = chord.as_ref().and_then(|chord| self.count_digit(chord))
        {
            self.accumulate_count(digit);
            return Vec::new();
        }

        let mut outcomes = Vec::new();
        self.buffer.push(BufferedKey { chord, event });

        while !self.buffer.is_empty() {
            let chords: Vec<KeyChord> =
                self.buffer.iter().map_while(|key| key.chord.clone()).collect();
            let found = if chords.len() == self.buffer.len() {
                trie.match_keys(&chords)
            } else {
                KeymapMatch::NoMatch
            };
            match found {
                // Wait for the next key to extend or resolve the sequence.
                KeymapMatch::Prefix | KeymapMatch::ExactAndPrefix { .. } => break,
                KeymapMatch::Exact { invocation } => {
                    let pending_keys = self.take_snapshot(self.buffer.len());
                    outcomes
                        .push(KeyOutcome::Invoke { invocation: invocation.clone(), pending_keys });
                    self.buffer.clear();
                }
                KeymapMatch::NoMatch => {
                    // The new key disproved the buffered sequence. If a
                    // prefix of it is itself a binding, the longest one
                    // fires and the rest re-matches from the root. In the
                    // withheld region that binding is an ExactAndPrefix
                    // ("a b x" with "a" and "a b c" bound fires "a"); in a
                    // re-matched remainder it can also be a plain Exact
                    // leaf, which would have fired on its own had the keys
                    // been typed fresh.
                    let held =
                        (1..=chords.len().min(self.buffer.len() - 1)).rev().find_map(|len| {
                            match trie.match_keys(&chords[..len]) {
                                KeymapMatch::ExactAndPrefix { invocation }
                                | KeymapMatch::Exact { invocation } => {
                                    Some((len, invocation.clone()))
                                }
                                _ => None,
                            }
                        });
                    if let Some((len, invocation)) = held {
                        let pending_keys = self.take_snapshot(len);
                        outcomes.push(KeyOutcome::Invoke { invocation, pending_keys });
                        self.buffer.drain(..len);
                    } else {
                        // Classic typeahead: the first buffered key is now
                        // provably not part of any binding. Replay it raw
                        // and re-match the remainder, which starts a fresh
                        // sequence of its own. The count dies with the
                        // sequence it was typed for: raw replays cannot
                        // carry one, and the remainder must not inherit it.
                        self.count = 0;
                        outcomes.push(KeyOutcome::Replay(self.buffer.remove(0).event));
                    }
                    // Either way the rest of the buffer restarts from the
                    // root, where leading digits begin a new count.
                    self.absorb_leading_count_digits(counts);
                }
            }
        }

        outcomes
    }
}

#[cfg(test)]
mod test {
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
        assert_eq!(
            press_counted(&mut pending, &trie, 'x', true),
            ["invoke:down:3", "invoke:delete"]
        );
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
}
