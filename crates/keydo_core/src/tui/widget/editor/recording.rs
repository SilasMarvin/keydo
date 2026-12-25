//! What was typed, recorded so that it can be typed again elsewhere, as Vim's `.` does.
//!
//! A recording is a list of steps. Each is text put in at the cursor, or a change to make again
//! there: what Enter, Tab and Backspace do, and whatever is given to [`Editor::perform`] or
//! [`EditorView::edit_by`]. An edit that says nothing of how to make it again, such as a
//! completion, is recorded as the text it put in at the cursor. Once the cursor has gone back into
//! what was typed, steps no longer say what happened, and the text it all came to is kept.
//!
//! [`EditorView::edit_by`]: crate::tui::widget::editor::movement::EditorView::edit_by

#[cfg(test)]
mod tests;

mod progress;
pub(crate) mod step;

use std::any::TypeId;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use ropey::Rope;
use ropey::RopeSlice;
use smallvec::SmallVec;

use crate::Tendril;
use crate::config::EditorConfig;
use crate::graphemes::ensure_grapheme_boundary_next;
use crate::graphemes::ensure_grapheme_boundary_prev;
use crate::history::History;
use crate::history::RevisionId;
use crate::input::TextInsertConfig;
use crate::input::TextIntent;
use crate::line_ending::normalize_line_endings;
use crate::runtime::GlobalRuntime;
use crate::selection;
use crate::selection::Selection;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::auto_indent::BlankLines;
use crate::tui::widget::editor::movement::PreparedEdit;
use crate::tui::widget::editor::recording::progress::Made;
use crate::tui::widget::editor::recording::progress::Progress;
use crate::tui::widget::editor::recording::step::Effect;
use crate::tui::widget::editor::recording::step::Replacement;
use crate::tui::widget::editor::recording::step::Rule;
use crate::tui::widget::editor::recording::step::Step;
use crate::tui::widget::editor::recording::step::has_selected;

/// What was typed, for [`Editor::repeat`] to type again.
#[derive(Debug, Clone)]
pub struct Recording {
    steps: Arc<[Step]>,
    text: Tendril,
    moved_away: bool,
    /// Which recording this is from.
    source: RecorderId,
}

impl Recording {
    /// Whether there is nothing to repeat.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The text that went in, as it stood when this was recorded. After a step that moved the
    /// cursor elsewhere, only what went in since.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether this does not follow on from what was done before the recording started: the cursor
    /// went on typing elsewhere after a move that was not itself recorded, another buffer was
    /// shown, or more was undone than was recorded. This holds only what was typed since.
    pub fn moved_away(&self) -> bool {
        self.moved_away
    }
}

/// Tells recordings apart, even those of one owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
pub(super) struct RecorderId(u64);

impl RecorderId {
    fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A recording going on, and how it stood at each revision the buffer has left since it started.
#[derive(Debug)]
pub(super) struct Recorder {
    owner: TypeId,
    id: RecorderId,
    progress: Progress,
    started: RevisionId,
    revision: RevisionId,
    left: HashMap<RevisionId, Progress>,
    /// What was typed in the buffer shown before, until something is typed in this one.
    carried: Option<Recording>,
}

impl Recorder {
    fn new(owner: TypeId, cursor: selection::Range, revision: RevisionId) -> Self {
        Self {
            owner,
            id: RecorderId::fresh(),
            progress: Progress::new(cursor, false),
            started: revision,
            revision,
            left: HashMap::new(),
            carried: None,
        }
    }

    /// The progress, to be told how the buffer came to `revision`.
    fn at(&mut self, revision: RevisionId) -> &mut Progress {
        if revision != self.revision {
            self.left.insert(self.revision, self.progress.clone());
            self.revision = revision;
        }
        &mut self.progress
    }

    /// Goes to how it stood at the current revision of `history`, which undoing or redoing went to
    /// by `changes`. From before it started it starts over at `cursor`.
    fn step_to(&mut self, history: &History, changes: &ChangeSet, cursor: selection::Range) {
        let revision = history.current_revision();
        let stood = self.left.get(&revision).cloned();
        self.at(revision);
        if let Some(stood) = stood {
            self.progress = stood;
        } else if history.descends_from(self.started) {
            // One of several edits another window made at once, which this one did not see alone.
            self.progress.follow(changes);
        } else {
            self.progress = Progress::new(cursor, true);
        }
    }

    fn recording(&self, text: &Rope) -> Recording {
        match &self.carried {
            Some(carried) if self.progress.is_empty() => carried.clone(),
            _ => self.progress.recording(text, self.id),
        }
    }
}

impl Editor {
    /// Starts recording what is typed, as seen by the primary cursor, in place of any recording
    /// `O` has going here. `O` names whose recording it is, such as a movement's plugin type, so
    /// that several can record at once.
    ///
    /// Typing in one place is recorded as one run, however long ago it started and wherever in it
    /// the cursor goes. Typing elsewhere after a move that was not itself
    /// [performed](Self::perform) starts it over, so one can be left going and read when it is
    /// needed, as [`EditorMovement::records_for`] does. Undoing what was typed takes it out.
    /// A recording started inside `perform` starts after what that does.
    ///
    /// [`EditorMovement::records_for`]: crate::tui::widget::editor::movement::EditorMovement::records_for
    pub fn start_recording<O: 'static>(&mut self) {
        let owner = TypeId::of::<O>();
        self.recorders.retain(|recorder| recorder.owner != owner);
        self.record_for(owner);
    }

    /// Starts a recording for `owner` unless it has one going.
    pub(super) fn record_for(&mut self, owner: TypeId) {
        if self.recorders.iter().any(|recorder| recorder.owner == owner) {
            return;
        }
        let revision = self.document.buffer.read().history.current_revision();
        let cursor = self.document.selection().primary();
        self.recorders.push(Recorder::new(owner, cursor, revision));
    }

    /// What `O` has recorded so far, or `None` when it has no recording going here.
    pub fn recording<O: 'static>(&self) -> Option<Recording> {
        let owner = TypeId::of::<O>();
        let recorder = self.recorders.iter().find(|recorder| recorder.owner == owner)?;
        Some(recorder.recording(&self.document.buffer.read().rope))
    }

    /// Ends the recording `O` has going here and gives it. One the movement
    /// [always has going](crate::tui::widget::editor::movement::EditorMovement::records_for) starts
    /// over.
    ///
    /// A plugin can still finish what was typed as the editor leaves the mode it was typed in, in
    /// answer to [`ModeChanged`](crate::window::ModeChanged). To have that recorded too, call this
    /// from an action a handler of that event dispatches.
    pub fn stop_recording<O: 'static>(&mut self) -> Option<Recording> {
        let recording = self.recording::<O>()?;
        let owner = TypeId::of::<O>();
        self.recorders.retain(|recorder| recorder.owner != owner);
        if self.movement.records_for() == Some(owner) {
            self.record_for(owner);
        }
        Some(recording)
    }

    /// Types `recording` again at each cursor, `times` over, as one undo step. Each starts
    /// where the one before left the cursor. Other recordings keep this as a step; to the one
    /// `recording` is from, it is no part of what is typed.
    pub fn repeat(
        &mut self,
        recording: &Recording,
        times: usize,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) {
        if recording.is_empty() || times == 0 {
            return;
        }
        let source = recording.source;
        let recording = recording.clone();
        let repeat = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            for _ in 0..times {
                for step in recording.steps.iter() {
                    editor.take_step(step, config, runtime);
                }
            }
        };
        self.perform_unless_from(Some(source), repeat, config, runtime);
    }

    /// Runs `change`, which edits, moves the cursors or both, as one undo step. A recording keeps
    /// it as one step and repeats it by running it again, so what it does can depend on where it
    /// is repeated. Anything it needs besides the editor it captures. It must not undo or redo,
    /// and must edit through the editor it is given. Gives what `change` gives.
    ///
    /// ```ignore
    /// editor.perform(|editor, _, runtime| my_edit(editor, runtime), config, runtime);
    /// ```
    pub fn perform<R>(
        &mut self,
        change: impl Fn(&mut Self, &EditorConfig, &GlobalRuntime) -> R + Send + Sync + 'static,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) -> R {
        self.perform_unless_from(None, change, config, runtime)
    }

    /// [`Self::perform`], which is no part of the recording `source` names.
    fn perform_unless_from<R>(
        &mut self,
        source: Option<RecorderId>,
        change: impl Fn(&mut Self, &EditorConfig, &GlobalRuntime) -> R + Send + Sync + 'static,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) -> R {
        let change = Arc::new(change);
        let again = Arc::clone(&change);
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            again(editor, config, runtime);
        };
        self.run_step(source, Rule::new(again), |editor| change(editor, config, runtime))
    }

    /// Runs `run`, one of the editor's own edits, as a step that `again` makes again.
    pub(super) fn as_step<R>(
        &mut self,
        again: impl Fn(&mut Self, &EditorConfig, &GlobalRuntime) + Send + Sync + 'static,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if self.recorders.is_empty() {
            run(self)
        } else {
            self.run_step(None, Rule::new(again), run)
        }
    }

    /// Runs `run` as one undo step, and tells every recording but `source` that `rule` makes it
    /// again. Inside another step it is only part of that one.
    pub(super) fn run_step<R>(
        &mut self,
        source: Option<RecorderId>,
        rule: Rule,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if self.performed.is_some() {
            return run(self);
        }
        let (text, since) = {
            let buffer = self.document.buffer.read();
            (buffer.rope.clone(), buffer.history.current_revision())
        };
        let before = self.document.selection().primary();
        let began = RecorderId::fresh();
        self.performed = Some(ChangeSet::new(text.slice(..)));
        let made = run(self);
        let changes = self.performed.take().unwrap_or_default();
        self.fold_undo_since(since);
        let after = self.document.selection().primary();
        let revision = self.document.buffer.read().history.current_revision();
        // One started by `run` starts after it.
        let started = self.recorders.extract_if(.., |recorder| recorder.id > began);
        let started: Vec<_> = started.map(|it| Recorder::new(it.owner, after, revision)).collect();
        if !self.recorders.is_empty() {
            self.note(Some(&Step::Run(rule)), source, &changes, &text, before);
        }
        self.recorders.extend(started);
        made
    }

    /// Deletes what is selected, or from a bare cursor to where `target` says, before or after it,
    /// as Ctrl+w does. A recording deletes as much again when that was only what was typed, and
    /// otherwise asks `target` again.
    pub fn delete_to(
        &mut self,
        target: impl Fn(RopeSlice<'_>, usize) -> usize + Send + Sync + 'static,
        config: &EditorConfig,
        runtime: &GlobalRuntime,
    ) {
        let delete = move |editor: &mut Self, _: &EditorConfig, runtime: &GlobalRuntime| {
            let spans = {
                let buffer = editor.document.buffer.read();
                let text = buffer.rope.slice(..);
                let span = |range: &selection::Range| {
                    if !range.is_empty() {
                        return range.from()..range.to();
                    }
                    let to = target(text, range.head).min(text.len_chars());
                    to.min(range.head)..to.max(range.head)
                };
                editor.document.selection().iter().map(span).collect()
            };
            editor.replace_spans(spans, "", 0, runtime);
        };
        let delete = Arc::new(delete);
        let again = Arc::clone(&delete);
        let again = move |editor: &mut Self, config: &EditorConfig, runtime: &GlobalRuntime| {
            again(editor, config, runtime);
        };
        let rule = Rule::new(again).with_effect(Effect::Deletes);
        self.run_step(None, rule, |editor| delete(editor, config, runtime));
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

    /// Tells every recording of an edit just made to `text`, from the primary range `before`.
    /// `step` makes it again, if it said how. To the recording `source` names it is no part of what
    /// is typed.
    pub(super) fn note(
        &mut self,
        step: Option<&Step>,
        source: Option<RecorderId>,
        changes: &ChangeSet,
        text: &Rope,
        before: selection::Range,
    ) {
        let revision = self.document.buffer.read().history.current_revision();
        let after = self.document.selection().primary();
        let made = Made { changes, text, before, after };
        for recorder in &mut self.recorders {
            let recorder_id = recorder.id;
            let progress = recorder.at(revision);
            match step {
                _ if source == Some(recorder_id) => progress.repeated(changes),
                Some(step) => progress.stepped(step, made),
                None => progress.edited(made),
            }
        }
    }

    /// Carries every recording through `changes` that are no part of them.
    pub(super) fn carry_recordings(&mut self, changes: &ChangeSet) {
        let revision = self.document.buffer.read().history.current_revision();
        for recorder in &mut self.recorders {
            recorder.at(revision).follow(changes);
        }
    }

    /// Takes every recording to the revision undoing or redoing went to by `changes`.
    pub(super) fn step_recordings(&mut self, changes: &ChangeSet) {
        let buffer = self.document.buffer.read();
        let cursor = self.document.selection().primary();
        for recorder in &mut self.recorders {
            recorder.step_to(&buffer.history, changes, cursor);
        }
    }

    /// Goes on with the recordings of `previous`, which showed another buffer in this window. What
    /// they hold stays to be repeated until something is typed here.
    pub(crate) fn keep_recordings(&mut self, previous: &Editor) {
        let text = previous.document.buffer.read().rope.clone();
        let revision = self.document.buffer.read().history.current_revision();
        let cursor = self.document.selection().primary();
        let kept = previous.recorders.iter().map(|recorder| Recorder {
            id: recorder.id,
            progress: Progress::new(cursor, true),
            carried: Some(recorder.recording(&text)),
            ..Recorder::new(recorder.owner, cursor, revision)
        });
        let own = std::mem::replace(&mut self.recorders, kept.collect());
        for recorder in own {
            self.record_for(recorder.owner);
        }
    }

    fn take_step(&mut self, step: &Step, config: &EditorConfig, runtime: &GlobalRuntime) {
        match step {
            Step::Run(rule) => (rule.change)(self, config, runtime),
            Step::Replace(replacement) => self.replace_around(replacement, runtime),
            Step::Type { text, over_selection } => {
                let insert = {
                    let buffer = self.document.buffer.read();
                    let selection = self.document.selection();
                    let config =
                        TextInsertConfig::new(buffer.line_ending, buffer.indentation(config))
                            .replacing_selection(*over_selection && has_selected(selection));
                    let intent = TextIntent::Insert(text.clone());
                    intent.to_transaction(&buffer.rope, selection, config)
                };
                if let Some(insert) = insert {
                    let epoch = self.document.buffer.read().history.mutation_epoch();
                    let mut edit = PreparedEdit::new(insert, epoch);
                    edit.blank_lines = BlankLines::Trim;
                    self.apply_prepared_edit(&edit, runtime);
                }
            }
        }
    }

    fn replace_around(&mut self, replacement: &Replacement, runtime: &GlobalRuntime) {
        let Replacement { before, after, over_selection, text, cursor_back } = replacement;
        let (spans, text) = {
            let buffer = self.document.buffer.read();
            let old = buffer.rope.slice(..);
            let span = |range: &selection::Range| {
                if *over_selection && !range.is_empty() {
                    return range.from()..range.to();
                }
                let head = range.head;
                let from = match before {
                    0 => head,
                    _ => ensure_grapheme_boundary_prev(old, head.saturating_sub(*before)),
                };
                let to = match after {
                    0 => head,
                    _ => ensure_grapheme_boundary_next(old, (head + after).min(old.len_chars())),
                };
                from..to
            };
            let spans = self.document.selection().iter().map(span).collect();
            (spans, normalize_line_endings(text, buffer.line_ending).into_owned())
        };
        // Line endings may be longer here, so the way back is counted in what is put in.
        let back = replacement.text.chars().rev().take(*cursor_back).collect::<String>();
        let back: String = back.chars().rev().collect();
        let back = {
            let buffer = self.document.buffer.read();
            normalize_line_endings(&back, buffer.line_ending).chars().count()
        };
        self.replace_spans(spans, &text, back, runtime);
    }

    /// Puts `text` in place of each of `spans`, one for each cursor, less any another's took, and
    /// leaves the cursors `back` characters before its end.
    fn replace_spans(
        &mut self,
        spans: SmallVec<[Range<usize>; 1]>,
        text: &str,
        back: usize,
        runtime: &GlobalRuntime,
    ) {
        let mut spans = spans;
        // One that starts further back than those before it takes what is left between them.
        for i in (1..spans.len()).rev() {
            let start = spans[i].start;
            let previous = &mut spans[i - 1];
            if start < previous.start {
                previous.start = start;
            }
        }
        let inserted = text.chars().count();
        let mut edits: SmallVec<[(usize, usize, Option<Tendril>); 1]> = SmallVec::new();
        let mut cursors: SmallVec<[selection::Range; 1]> = SmallVec::new();
        let (mut taken_to, mut shift) = (0, 0_isize);
        for Range { start, end } in spans {
            let (from, to) = (start.max(taken_to), end.max(taken_to));
            let landed = from.saturating_add_signed(shift) + inserted - back.min(inserted);
            cursors.push(selection::Range::point(landed));
            shift += inserted as isize - (to - from) as isize;
            edits.push((from, to, (!text.is_empty()).then(|| text.into())));
            taken_to = to;
        }
        let selection = Selection::new(cursors, self.document.selection().primary_index());
        let transaction = {
            let buffer = self.document.buffer.read();
            Transaction::change(&buffer.rope, edits.into_iter()).with_selection(selection)
        };
        if !transaction.changes().is_empty() {
            self.apply_change(transaction, runtime);
        }
    }
}
