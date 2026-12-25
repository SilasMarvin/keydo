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
    #[cfg(test)]
    pub(crate) fn new(keys: Vec<KeyChord>, count: Option<NonZeroUsize>) -> Self {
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

/// What the engine should do with a resolved key, in order.
#[derive(Debug)]
pub(crate) enum KeyOutcome {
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
mod tests;
