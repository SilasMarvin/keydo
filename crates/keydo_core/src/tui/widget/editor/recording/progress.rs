//! Keeping up with what is typed while a recording is going.

use std::ops::Range;
use std::sync::Arc;

use ropey::Rope;
use ropey::RopeSlice;

use crate::Tendril;
use crate::graphemes::ensure_grapheme_boundary_prev;
use crate::selection;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::tui::widget::editor::recording::RecorderId;
use crate::tui::widget::editor::recording::Recording;
use crate::tui::widget::editor::recording::step::Effect;
use crate::tui::widget::editor::recording::step::Replacement;
use crate::tui::widget::editor::recording::step::Step;

/// Steps, the last first. Those that start alike share that start, so that keeping how a recording
/// stood takes no more room the longer it is.
#[derive(Debug, Clone, Default)]
pub(super) struct Steps(pub(super) Option<Arc<(Step, Steps)>>);

impl Steps {
    fn push(&mut self, step: Step) {
        let before = std::mem::take(self);
        self.0 = Some(Arc::new((step, before)));
    }

    /// The steps in order, with typing in a row as one, so it is repeated in one edit.
    fn in_order(&self) -> Vec<Step> {
        let back = std::iter::successors(self.0.as_deref(), |(_, before)| before.0.as_deref());
        let back: Vec<_> = back.map(|(step, _)| step).collect();
        let mut steps: Vec<Step> = Vec::new();
        for step in back.into_iter().rev() {
            match (steps.last_mut(), step) {
                (
                    Some(Step::Type { text, over_selection: first }),
                    Step::Type { text: more, over_selection },
                ) if first == over_selection => text.push_str(more),
                _ => steps.push(step.clone()),
            }
        }
        steps
    }
}

impl Drop for Steps {
    /// One by one, where dropping each inside the last would overflow the stack.
    fn drop(&mut self) {
        let mut last = self.0.take();
        while let Some((_, mut before)) = last.and_then(Arc::into_inner) {
            last = before.0.take();
        }
    }
}

/// An edit as the recordings hear of it.
#[derive(Clone, Copy)]
pub(super) struct Made<'a> {
    pub(super) changes: &'a ChangeSet,
    /// The text it was made to.
    pub(super) text: &'a Rope,
    /// The primary range before and after it.
    pub(super) before: selection::Range,
    pub(super) after: selection::Range,
}

/// A [`Recording`] being made. `steps` say what was typed until `is_text`, and from then on
/// `settled` and the text at `inserted` do.
#[derive(Debug, Clone)]
pub(super) struct Progress {
    pub(super) steps: Steps,
    /// The steps before the text now being typed, which that text cannot stand for.
    settled: Steps,
    /// Since `settled`, only the text it came to says what was typed.
    is_text: bool,
    moved_away: bool,
    /// Where the text typed since `settled` is.
    inserted: Range<usize>,
    /// How many characters from before the recording went on each side of it.
    deleted_before: usize,
    deleted_after: usize,
    /// It started by replacing a selection.
    over_selection: bool,
    /// Where the last step left the primary range.
    cursor: selection::Range,
    /// Where the text before the cursor that is the same wherever it is repeated starts: what
    /// follows the last step whose text varies.
    literal_from: usize,
    /// It was repeated, so what is typed next is typed on its own.
    is_done: bool,
}

impl Progress {
    pub(super) fn new(cursor: selection::Range, moved_away: bool) -> Self {
        Self {
            steps: Steps::default(),
            settled: Steps::default(),
            is_text: false,
            moved_away,
            inserted: cursor.head..cursor.head,
            deleted_before: 0,
            deleted_after: 0,
            over_selection: false,
            cursor,
            literal_from: 0,
            is_done: false,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.steps.0.is_none() && !self.is_text
    }

    /// Whether nothing has gone in or out since `settled`.
    fn is_untouched(&self) -> bool {
        self.inserted.is_empty() && self.deleted_before == 0 && self.deleted_after == 0
    }

    /// Carries it through `changes` that are not part of it.
    pub(super) fn follow(&mut self, changes: &ChangeSet) {
        if changes.is_empty() {
            return;
        }
        let start = changes.map_pos(self.inserted.start, Assoc::After);
        let end = changes.map_pos(self.inserted.end, Assoc::Before).max(start);
        self.inserted = start..end;
        self.literal_from = changes.map_pos(self.literal_from, Assoc::Before);
        self.cursor = self.cursor.map(changes);
    }

    /// Carries it through `changes` that repeated it.
    pub(super) fn repeated(&mut self, changes: &ChangeSet) {
        self.follow(changes);
        self.is_done = true;
    }

    /// Notes a change that `step` makes again.
    pub(super) fn stepped(&mut self, step: &Step, made: Made<'_>) {
        let Made { changes, text, before, after } = made;
        let mut has_moved = before.head != self.cursor.head;
        let selected = before.from()..before.to();
        let is_over = !selected.is_empty()
            && changes
                .changes_iter()
                .any(|(from, to, _)| from <= selected.start && selected.end <= to);
        let at = if is_over { selected } else { before.head..before.head };
        let is_elsewhere = self.is_done
            || has_moved && (at.end < self.inserted.start || self.inserted.end < at.start);
        let deletes = matches!(step, Step::Run(rule) if rule.effect == Effect::Deletes);
        let is_typed = matches!(step, Step::Run(rule) if rule.is_typed);
        let reaches_cursor =
            changes.changes_iter().any(|(from, to, _)| from <= before.head && before.head <= to);
        // Only another cursor had something to delete.
        let deletes_nothing = deletes && !is_over && !reaches_cursor;
        let only_moves = changes.is_empty() && !is_typed;
        if deletes_nothing || only_moves && is_elsewhere {
            self.follow(changes);
            return;
        }
        if is_elsewhere {
            *self = Self::new(before, true);
            has_moved = false;
        }
        let replaces = is_over || matches!(step, Step::Type { over_selection: true, .. });
        if self.is_untouched() {
            self.over_selection |= replaces;
        } else if has_moved || is_over {
            self.is_text = true;
        }
        // What is typed over a selection that a step left cannot be told from what was selected.
        let selects = !after.is_empty() && !self.is_text;
        if changes.is_empty() {
            if !selects && (self.inserted.start..=self.inserted.end).contains(&after.head) {
                self.steps.push(step.clone());
                self.literal_from = after.head;
                self.cursor = after;
            } else {
                self.settle(step, made);
            }
            return;
        }
        let mut grown = self.clone();
        grown.inserted = grown.inserted.start.min(at.start)..grown.inserted.end.max(at.end);
        let is_run = matches!(step, Step::Run(_));
        let touches = grown.grow(changes, text, is_run);
        let stays = touches && (grown.inserted.start..=grown.inserted.end).contains(&after.head);
        if !stays || selects {
            self.settle(step, made);
            return;
        }
        let taken = if deletes { self.typed_text_taken(made, is_over) } else { None };
        *self = grown;
        match taken {
            Some(before) => {
                self.steps.push(Step::Replace(Replacement { before, ..Replacement::default() }));
            }
            None => {
                self.steps.push(step.clone());
                if matches!(step, Step::Run(rule) if rule.effect == Effect::Varies) {
                    self.literal_from = after.head;
                }
            }
        }
        self.cursor = after;
    }

    /// How many characters back from the cursor were deleted, when only typed text was. It is
    /// taken by its length, so that where it is repeated no more than it goes.
    fn typed_text_taken(&self, made: Made<'_>, is_over: bool) -> Option<usize> {
        let head = made.before.head;
        let mut deleted =
            made.changes.changes_iter().filter(|&(from, to, _)| from <= head && head <= to);
        let (from, to, None) = deleted.next()? else { return None };
        let is_typed = self.inserted.start.max(self.literal_from) <= from && to == head;
        (is_typed && !is_over && from < to && deleted.next().is_none()).then_some(to - from)
    }

    /// Notes a step that went elsewhere, from where what is typed is told apart from before it.
    fn settle(&mut self, step: &Step, Made { text, before, after, .. }: Made<'_>) {
        if self.is_text {
            self.steps = self.settled.clone();
            if let Some(replacement) = self.replacement(text, before.head) {
                self.steps.push(Step::Replace(replacement));
            }
        }
        self.steps.push(step.clone());
        *self = Self {
            settled: self.steps.clone(),
            steps: std::mem::take(&mut self.steps),
            literal_from: after.head,
            ..Self::new(after, self.moved_away)
        };
    }

    /// Notes an edit that does not say how to make it again.
    pub(super) fn edited(&mut self, made: Made<'_>) {
        let Made { changes, text, before, after } = made;
        let hunk = changes
            .changes_iter()
            .map(|change| Hunk::new(change, text, before.head))
            .find(|hunk| hunk.reaches(before.head) || hunk.is_inside(&self.inserted));
        let Some(hunk) = hunk.filter(|hunk| {
            // Deleting what was there before is no part of typing.
            !hunk.text.is_empty() || hunk.is_inside(&self.inserted)
        }) else {
            self.follow(changes);
            return;
        };
        let is_within = self.inserted.start <= before.head && before.head <= self.inserted.end;
        if self.is_done || !is_within && !hunk.is_inside(&self.inserted) {
            *self = Self::new(before, true);
        }
        let start = changes.map_pos(hunk.from - hunk.shared, Assoc::Before) + hunk.shared;
        let landed = start + hunk.text.chars().count();
        let is_step = before.head == self.cursor.head
            && hunk.reaches(before.head)
            && hunk.from >= self.literal_from
            && hunk.to.min(self.inserted.end) <= before.head
            && after.head == landed;
        if is_step && !self.is_text {
            let before = before.head - hunk.from;
            let text = hunk.text.clone();
            self.steps.push(Step::Replace(Replacement { before, text, ..Replacement::default() }));
        } else {
            self.is_text = true;
        }
        // What the hunk only puts back was there before.
        let older = self.inserted.start.saturating_sub(hunk.from - hunk.shared).min(hunk.shared);
        self.grow(changes, text, false);
        self.deleted_before = self.deleted_before.saturating_sub(older);
        self.inserted.start += older;
        self.cursor = after;
    }

    /// Carries it through `changes` of `text` that are part of it. `is_run` says a step that is
    /// run again made them, so what they took after the cursor is part of it too. Gives whether any
    /// of them reach it.
    fn grow(&mut self, changes: &ChangeSet, text: &Rope, is_run: bool) -> bool {
        let Range { start, end } = self.inserted;
        let mut from = start;
        let mut landed = changes.map_pos(end, Assoc::After);
        let mut reaches = false;
        for (hunk_from, hunk_to, put_in) in changes.changes_iter() {
            // Enter trims the whitespace around it, which is no deletion of the user's.
            let breaks_line =
                is_run && put_in.as_ref().is_some_and(|put_in| put_in.contains(['\n', '\r']));
            let is_trim = |range: Range<usize>| breaks_line && is_indentation(text.slice(range));
            reaches |= hunk_from <= end && start <= hunk_to;
            if hunk_from < start {
                let trims = is_trim(hunk_from..start);
                if hunk_to >= start || trims {
                    reaches = true;
                    from = from.min(hunk_from);
                    self.deleted_before += if trims { 0 } else { start - hunk_from };
                }
            }
            if hunk_from <= end && end <= hunk_to {
                // Mapping `end` leaves it before text that replaces what follows it.
                landed = landed.max(changes.map_pos(hunk_to, Assoc::Before));
                if is_run && end < hunk_to && !is_trim(end..hunk_to) {
                    self.deleted_after += hunk_to - end;
                }
            }
        }
        self.inserted = changes.map_pos(from, Assoc::Before)..landed;
        self.literal_from = changes.map_pos(self.literal_from, Assoc::Before);
        self.cursor = self.cursor.map(changes);
        reaches
    }

    /// The text typed since `settled` in place of what it replaced, with the cursor at `cursor`.
    fn replacement(&self, text: &Rope, cursor: usize) -> Option<Replacement> {
        let Range { start, end } = self.inserted;
        let replacement = Replacement {
            before: self.deleted_before,
            after: self.deleted_after,
            over_selection: self.over_selection,
            text: text.slice(start..end).to_string().into(),
            cursor_back: end - cursor.clamp(start, end),
        };
        (!self.is_untouched()).then_some(replacement)
    }

    pub(super) fn recording(&self, text: &Rope, source: RecorderId) -> Recording {
        let steps = if self.is_text {
            let mut steps = self.settled.in_order();
            steps.extend(self.replacement(text, self.cursor.head).map(Step::Replace));
            steps
        } else {
            self.steps.in_order()
        };
        Recording {
            steps: steps.into(),
            text: text.slice(self.inserted.clone()).to_string().into(),
            moved_away: self.moved_away,
            source,
        }
    }
}

fn is_indentation(text: RopeSlice<'_>) -> bool {
    text.chars().all(|ch| ch.is_whitespace() && !matches!(ch, '\n' | '\r'))
}

/// How many characters `old` and `new` start with alike, in whole graphemes.
fn shared_start(old: &str, new: &str) -> usize {
    let shared = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let whole = |text: &str| ensure_grapheme_boundary_prev(Rope::from_str(text).slice(..), shared);
    whole(old).min(whole(new))
}

/// A replacement of `from..to`, less the start of it that it puts back.
struct Hunk {
    from: usize,
    to: usize,
    text: Tendril,
    /// How long the start it puts back is.
    shared: usize,
}

impl Hunk {
    /// Completing `foo` to `foobar` only adds `bar`, whatever is before the cursor when that is
    /// repeated.
    fn new(
        (from, to, inserted): (usize, usize, Option<Tendril>),
        text: &Rope,
        cursor: usize,
    ) -> Self {
        let inserted = inserted.unwrap_or_default();
        let old = text.slice(from..to.min(cursor).max(from)).to_string();
        let shared = shared_start(&old, &inserted);
        Self { from: from + shared, to, text: inserted.chars().skip(shared).collect(), shared }
    }

    fn reaches(&self, pos: usize) -> bool {
        self.from <= pos && pos <= self.to
    }

    /// Whether it changes some of `inserted`.
    fn is_inside(&self, inserted: &Range<usize>) -> bool {
        self.from < inserted.end && self.to > inserted.start
    }
}
