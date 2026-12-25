//! What an insert put in, recorded so a movement can put it in again elsewhere, as Vim's `.` does.
//!
//! What is typed or put in at the cursor is kept as steps, so that Enter indents for the line it is
//! repeated on. What steps cannot say, such as going between a snippet's tabstops, is kept as the
//! text it all came to. That leaves out what Delete took after the cursor.

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use ropey::Rope;
use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::Tendril;
use crate::config::EditorConfig;
use crate::graphemes::ensure_grapheme_boundary_prev;
use crate::history::History;
use crate::history::RevisionId;
use crate::indent::IndentContext;
use crate::input::TextInsertConfig;
use crate::input::TextIntent;
use crate::line_ending::normalize_line_endings;
use crate::runtime::GlobalRuntime;
use crate::selection;
use crate::selection::Selection;
use crate::transaction::Assoc;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::movement::PreparedEdit;
use crate::tui::widget::editor::movement::carry_out;

/// What an insert put in at the primary cursor, from [`Editor::record_insertion`] to
/// [`Editor::end_insertion`].
#[derive(Debug, Clone)]
pub struct Insertion {
    steps: Vec<Step>,
    moved_away: bool,
}

impl Insertion {
    /// Whether it changes nothing.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Whether the cursor left what was inserted and went on inserting elsewhere. It then holds
    /// only what went in there, which does not follow on from what started the insert.
    pub fn moved_away(&self) -> bool {
        self.moved_away
    }
}

/// A key that edits at the cursor, to be pressed again when the insert is repeated.
#[derive(Debug, Clone)]
pub(crate) enum Key {
    Text(TextIntent),
    /// Typed where what is selected goes.
    Over(TextIntent),
    /// Deletes back to where this says from the cursor.
    DeleteBack(fn(RopeSlice<'_>, usize) -> usize),
}

#[derive(Debug, Clone)]
enum Step {
    Type(TextIntent),
    DeleteBack(fn(RopeSlice<'_>, usize) -> usize),
    /// Text in place of the `before` characters before the cursor.
    Replace {
        before: usize,
        text: Tendril,
    },
}

/// The recording going on, and how it stood at each revision the buffer has left since it started.
#[derive(Debug)]
pub(super) struct Recorder {
    recording: Recording,
    started: RevisionId,
    revision: RevisionId,
    left: HashMap<RevisionId, Recording>,
}

impl Recorder {
    fn new(cursor: selection::Range, revision: RevisionId) -> Self {
        let recording = Recording::new(cursor, false);
        Self { recording, started: revision, revision, left: HashMap::new() }
    }

    /// The recording, to be told how the buffer came to `revision`.
    pub(super) fn at(&mut self, revision: RevisionId) -> &mut Recording {
        if revision != self.revision {
            self.left.insert(self.revision, self.recording.clone());
            self.revision = revision;
        }
        &mut self.recording
    }

    /// Goes to how it stood at the current revision of `history`, which undoing or redoing went to
    /// by `changes`. From before it started it starts over at `cursor`.
    pub(super) fn step_to(
        &mut self,
        history: &History,
        changes: &ChangeSet,
        cursor: selection::Range,
    ) {
        let revision = history.current_revision();
        let stood = self.left.get(&revision).cloned();
        self.at(revision);
        if let Some(stood) = stood {
            self.recording = stood;
        } else if history.descends_from(self.started) {
            // One of several edits another window made at once, which this one did not see alone.
            self.recording.follow(changes);
        } else {
            self.recording = Recording::new(cursor, true);
        }
    }
}

/// Steps, the last first. Those that start alike share that start, so that keeping how a recording
/// stood takes no more room the longer it is.
#[derive(Debug, Clone, Default)]
struct Steps(Option<Arc<(Step, Steps)>>);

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
                    Some(Step::Type(TextIntent::Insert(typed))),
                    Step::Type(TextIntent::Insert(more)),
                ) => typed.push_str(more),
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

/// An [`Insertion`] being made.
#[derive(Debug, Clone)]
pub(super) struct Recording {
    /// `None` once only the text it comes to is kept.
    steps: Option<Steps>,
    moved_away: bool,
    /// Where what was inserted is.
    inserted: Range<usize>,
    /// How many characters from before the insert it deleted, back from its start.
    deleted_before: usize,
    /// Where the last step left the primary range.
    cursor: selection::Range,
    /// Where the text before the cursor that is the same wherever it is repeated starts: what
    /// follows the last Enter or Tab.
    literal_from: usize,
}

impl Recording {
    fn new(cursor: selection::Range, moved_away: bool) -> Self {
        Self {
            steps: Some(Steps::default()),
            moved_away,
            inserted: cursor.head..cursor.head,
            deleted_before: 0,
            cursor,
            literal_from: 0,
        }
    }

    /// Carries it through `changes` that are not part of it.
    pub(super) fn follow(&mut self, changes: &ChangeSet) {
        let start = changes.map_pos(self.inserted.start, Assoc::After);
        let end = changes.map_pos(self.inserted.end, Assoc::Before).max(start);
        self.inserted = start..end;
        self.literal_from = changes.map_pos(self.literal_from, Assoc::Before);
        self.cursor = self.cursor.map(changes);
    }

    /// Notes that `key` made `changes` to `text`, taking the primary range from `before` to
    /// `after`.
    pub(super) fn typed(
        &mut self,
        key: &Key,
        changes: &ChangeSet,
        text: &Rope,
        before: selection::Range,
        after: selection::Range,
    ) {
        let over = match key {
            Key::Over(_) => before.from()..before.to(),
            Key::Text(_) | Key::DeleteBack(_) => before.head..before.head,
        };
        let has_moved = before.head != self.cursor.head;
        if has_moved && (over.end < self.inserted.start || self.inserted.end < over.start) {
            *self = Self::new(before, true);
        }
        let is_new = self.inserted.is_empty() && self.deleted_before == 0;
        if !is_new && (has_moved || !over.is_empty()) {
            self.steps = None;
        }
        if !over.is_empty() {
            // What was selected goes with what goes in for it, and is no deletion to repeat.
            let Range { start, end } = self.inserted;
            self.inserted = start.min(over.start)..end.max(over.end);
        }
        let step = match key {
            // Only what was selected is deleted.
            Key::Over(TextIntent::Backspace | TextIntent::Delete) => None,
            Key::Text(intent) | Key::Over(intent) => Some(Step::Type(intent.clone())),
            Key::DeleteBack(start) => {
                let from = start(text.slice(..), before.head).min(before.head);
                // What was typed is taken by its length, so that no more than it is.
                let is_typed = from >= self.inserted.start.max(self.literal_from);
                let by_length = Step::Replace { before: before.head - from, text: Tendril::new() };
                Some(if is_typed { by_length } else { Step::DeleteBack(*start) })
            }
        };
        self.grow(changes, text, matches!(step, Some(Step::Type(TextIntent::Enter))));
        if matches!(step, Some(Step::Type(TextIntent::Enter | TextIntent::Tab))) {
            self.literal_from = after.head;
        }
        if let (Some(steps), Some(step)) = (&mut self.steps, step) {
            steps.push(step);
        }
        self.cursor = after;
    }

    /// Notes that something other than a key made `changes` to `text`, taking the primary range
    /// from `before` to `after`.
    pub(super) fn edited(
        &mut self,
        changes: &ChangeSet,
        text: &Rope,
        before: selection::Range,
        after: selection::Range,
    ) {
        let hunk = changes
            .changes_iter()
            .map(|change| Hunk::new(change, text, before.head))
            .find(|hunk| hunk.reaches(before.head) || hunk.is_inside(&self.inserted));
        let Some(hunk) = hunk.filter(|hunk| {
            // Deleting what was there before is no part of inserting.
            !hunk.text.is_empty() || hunk.is_inside(&self.inserted)
        }) else {
            self.follow(changes);
            return;
        };
        let is_within = self.inserted.start <= before.head && before.head <= self.inserted.end;
        if !is_within && !hunk.is_inside(&self.inserted) {
            *self = Self::new(before, true);
        }
        let start = changes.map_pos(hunk.from - hunk.shared, Assoc::Before) + hunk.shared;
        let landed = start + hunk.text.chars().count();
        let is_step = before.head == self.cursor.head
            && hunk.reaches(before.head)
            && hunk.from >= self.literal_from
            && hunk.to.min(self.inserted.end) <= before.head
            && after.head == landed;
        if let Some(steps) = self.steps.as_mut().filter(|_| is_step) {
            steps.push(Step::Replace { before: before.head - hunk.from, text: hunk.text.clone() });
        } else {
            self.steps = None;
        }
        // What the hunk only puts back was there before.
        let older = self.inserted.start.saturating_sub(hunk.from - hunk.shared).min(hunk.shared);
        self.grow(changes, text, false);
        self.deleted_before = self.deleted_before.saturating_sub(older);
        self.inserted.start += older;
        self.cursor = after;
    }

    /// Carries it through `changes` of `text` that are part of it. Enter takes the indentation it
    /// moves to the next line, which is no deletion of the user's.
    fn grow(&mut self, changes: &ChangeSet, text: &Rope, by_enter: bool) {
        let Range { start, end } = self.inserted;
        let is_indent = |from: usize| {
            text.slice(from..start)
                .chars()
                .all(|ch| ch.is_whitespace() && !matches!(ch, '\n' | '\r'))
        };
        let from = changes
            .changes_iter()
            .filter(|&(from, to, _)| from < start && (to >= start || by_enter && is_indent(from)))
            .map(|(from, ..)| from)
            .min()
            .unwrap_or(start);
        if !(by_enter && is_indent(from)) {
            self.deleted_before += start - from;
        }
        let start = changes.map_pos(from, Assoc::Before);
        self.inserted = start..changes.map_pos(end, Assoc::After);
        self.literal_from = changes.map_pos(self.literal_from, Assoc::Before);
        self.cursor = self.cursor.map(changes);
    }

    fn finish(self, text: &Rope) -> Insertion {
        let steps = self.steps.map(|steps| steps.in_order()).unwrap_or_else(|| {
            let before = self.deleted_before;
            let text = Tendril::from(text.slice(self.inserted).to_string());
            let is_nothing = before == 0 && text.is_empty();
            if is_nothing { Vec::new() } else { vec![Step::Replace { before, text }] }
        });
        Insertion { steps, moved_away: self.moved_away }
    }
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

impl Editor {
    /// Starts recording what goes in at the primary cursor, dropping a recording already going.
    pub fn record_insertion(&mut self) {
        let revision = self.document.buffer.read().history.current_revision();
        self.recorder = Some(Recorder::new(self.document.selection().primary(), revision));
    }

    /// Ends the recording, giving what went in; `None` when there is no recording.
    ///
    /// A plugin can still finish what was typed as the editor leaves insert mode, in answer to
    /// [`ModeChanged`](crate::window::ModeChanged). To have that recorded too, call this
    /// from an action a handler of that event dispatches.
    pub fn end_insertion(&mut self) -> Option<Insertion> {
        let recorder = self.recorder.take()?;
        Some(recorder.recording.finish(&self.document.buffer.read().rope))
    }

    /// Deletes back from each cursor to where `start` says, as a key like Ctrl+w does while
    /// typing. A repeated insert deletes as much when that was only what was typed, and otherwise
    /// asks `start` again. A place after the cursor deletes nothing.
    pub fn delete_back(
        &mut self,
        start: fn(RopeSlice<'_>, usize) -> usize,
        runtime: &GlobalRuntime,
    ) {
        let mut edit = {
            let buffer = self.document.buffer.read();
            let from = |cursor| start(buffer.rope.slice(..), cursor);
            let transaction = replace_back(&buffer.rope, self.document.selection(), from, "");
            PreparedEdit::new(transaction, buffer.history.mutation_epoch())
        };
        if !edit.transaction.changes().is_empty() {
            edit.key = Some(Key::DeleteBack(start));
            self.apply_prepared_edit(&edit, runtime);
        }
    }

    /// Puts `insertion` in at each cursor, leaving cursors alone where text was selected.
    /// [`Self::undo_as_one`] then makes one undo take it back.
    pub fn insert_again(
        &mut self,
        insertion: &Insertion,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) {
        let cursors = |range: selection::Range| selection::Range::point(range.head);
        self.document.set_selection(self.document.selection().clone().transform(cursors));
        for step in &insertion.steps {
            self.take_step(step, config, runtime);
        }
    }

    /// Makes one undo take back all this editor did since the buffer was at revision `since`. Edits
    /// before a save or another editor's edit stay apart, so do it all in one action. Revisions
    /// between the two are no longer ones the buffer goes through.
    pub fn undo_as_one(&mut self, since: RevisionId) {
        self.document.buffer.write().history.fold_since(since, self.window);
    }

    /// Empties the lines left with only the indentation Enter gave them, as leaving the mode they
    /// were typed in does.
    pub fn drop_unused_indentation(&mut self, runtime: &GlobalRuntime) {
        let (unused, epoch) = {
            let buffer = self.document.buffer.read();
            let epoch = buffer.history.mutation_epoch();
            (self.auto_indent.take_all(&buffer.rope, epoch), epoch)
        };
        if let Some(unused) = unused {
            self.amend_last_edit(&unused, epoch, false, runtime);
        }
    }

    fn take_step(&mut self, step: &Step, config: &EditorConfig, runtime: &GlobalRuntime) {
        match step {
            Step::Type(intent) => self.press(intent, config, runtime),
            Step::DeleteBack(start) => self.delete_back(*start, runtime),
            Step::Replace { before, text } => self.replace_before(*before, text, runtime),
        }
    }

    fn press(&mut self, intent: &TextIntent, config: &EditorConfig, runtime: &GlobalRuntime) {
        let edit = {
            let buffer = self.document.buffer.read();
            let indent = IndentContext::new(&buffer, runtime.languages(), config);
            let insert = TextInsertConfig::new(buffer.line_ending, buffer.indentation(config));
            let made = carry_out(intent, &indent, self.document.selection(), insert);
            let Some(transaction) = made else { return };
            let mut edit = PreparedEdit::new(transaction, buffer.history.mutation_epoch());
            edit.auto_indents = matches!(intent, TextIntent::Enter);
            edit.key = Some(Key::Text(intent.clone()));
            edit
        };
        self.apply_prepared_edit(&edit, runtime);
    }

    /// Puts `text` in place of the `before` characters before each cursor.
    fn replace_before(&mut self, before: usize, text: &str, runtime: &GlobalRuntime) {
        let edit = {
            let buffer = self.document.buffer.read();
            let from = |cursor: usize| match before {
                0 => cursor,
                _ => {
                    let from = cursor.saturating_sub(before);
                    ensure_grapheme_boundary_prev(buffer.rope.slice(..), from)
                }
            };
            let text = normalize_line_endings(text, buffer.line_ending);
            let transaction = replace_back(&buffer.rope, self.document.selection(), from, &text);
            PreparedEdit::new(transaction, buffer.history.mutation_epoch())
        };
        self.apply_prepared_edit(&edit, runtime);
    }
}

/// `text` in place of what is before each cursor from where `start` says, less any another's took.
fn replace_back(
    rope: &Rope,
    selection: &Selection,
    start: impl Fn(usize) -> usize,
    text: &str,
) -> Transaction {
    let inserted = text.chars().count();
    let mut edits: SmallVec<[(usize, usize, Option<Tendril>); 1]> = SmallVec::new();
    let mut cursors: SmallVec<[selection::Range; 1]> = SmallVec::new();
    let (mut taken_to, mut shift) = (0, 0_isize);
    for range in selection.iter() {
        let to = range.head.max(taken_to);
        let from = start(to).clamp(taken_to, to);
        cursors.push(selection::Range::point(from.saturating_add_signed(shift) + inserted));
        shift += inserted as isize - (to - from) as isize;
        edits.push((from, to, (!text.is_empty()).then(|| text.into())));
        taken_to = to;
    }
    Transaction::change(rope, edits.into_iter())
        .with_selection(Selection::new(cursors, selection.primary_index()))
}
