mod auto_indent;
pub mod builtin_movements;
pub mod events;
mod indenting;
pub mod movement;
pub mod recording;
mod surround;

use std::sync::Arc;

use auto_indent::AutoIndent;
use auto_indent::BlankLines;
use events::SelectionChange;
use events::SelectionChanged;
use keydo_types::BufferId;
use keydo_types::WindowId;
use movement::EditorMovement;
use movement::EditorMovementFactory;
use movement::EditorView;
use movement::MovementOutcome;
use movement::PreparedEdit;
use ratatui::layout::Rect;
use recording::Recorder;
use recording::step::Over;
use recording::step::Step;

use crate::buffer::core::Buffer;
use crate::buffer::core::HistoryStep;
use crate::buffer::shared::SharedBuffer;
use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::InWindow;
use crate::context::Of;
use crate::history::Join;
use crate::history::RevisionId;
use crate::history::RevisionSelections;
use crate::mode::ModeId;
use crate::runtime::GlobalRuntime;
use crate::selection::Selection;
use crate::syntax::LanguageRegistry;
use crate::term::TerminalInput;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;
use crate::tui::widget::Focus;
use crate::tui::widget::Focusable;
use crate::tui::widget::Renderable;
use crate::tui::widget::cursor::Cursor;
use crate::tui::widget::document::Document;
use crate::tui::widget::document::builder::DocumentBuilder;

pub struct NoopEditorMovementFactory;

impl EditorMovementFactory for NoopEditorMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(NoopEditorMovement)
    }

    fn default_mode(&self) -> ModeId {
        ModeId::new("core.editor.normal")
    }
}

struct NoopEditorMovement;

impl EditorMovement for NoopEditorMovement {
    fn handle_input(
        &mut self,
        _input: &TerminalInput,
        _view: EditorView<'_>,
        _mode: ModeId,
        _ctx: Ctx<'_, InWindow>,
    ) -> Option<MovementOutcome> {
        None
    }
}

pub struct Editor {
    pub(crate) document: Document,
    pub(crate) movement: Box<dyn EditorMovement>,
    /// The window this editor is in, named on every edit it applies.
    window: WindowId,
    /// A selection the next text typed replaces, while it is still the selection.
    replacing: Option<Selection>,
    /// Where the selection was when it last settled, against which buffer.
    settled: Option<(BufferId, Selection)>,
    /// Leading whitespace auto-indent put in at this editor's cursors, emptied when the editor
    /// settles in another mode or a typed or auto-indenting edit lands on another line.
    pub(crate) auto_indent: AutoIndent,
    /// The recordings going on, one for each owner.
    recorders: Vec<Recorder>,
    /// What [`Editor::perform`] has changed so far, while it runs.
    performed: Option<ChangeSet>,
}

impl Editor {
    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    /// The name of the language its buffer is written in, as languages are configured.
    pub fn language_name(&self) -> Option<String> {
        let buffer = self.document.buffer.read();
        buffer.language.as_ref().map(|language| language.config.name.clone())
    }

    pub(crate) fn new(
        buffer: SharedBuffer,
        movement: Box<dyn EditorMovement>,
        window: WindowId,
    ) -> Self {
        let builder = DocumentBuilder::new(buffer);
        Self::showing(builder, movement, window)
    }

    pub(crate) fn with_selection(
        buffer: SharedBuffer,
        movement: Box<dyn EditorMovement>,
        selection: Selection,
        window: WindowId,
    ) -> Self {
        let builder = DocumentBuilder::new(buffer).with_selection(selection).center_on_selection();
        Self::showing(builder, movement, window)
    }

    fn showing(
        document: DocumentBuilder,
        movement: Box<dyn EditorMovement>,
        window: WindowId,
    ) -> Self {
        let owner = movement.records_for();
        let mut editor = Self {
            document: document.cursor_between_chars(movement.cursor_between_chars()).build(),
            movement,
            window,
            replacing: None,
            settled: None,
            auto_indent: AutoIndent::default(),
            recorders: Vec::new(),
            performed: None,
        };
        if let Some(owner) = owner {
            editor.record_for(owner);
        }
        editor
    }

    /// Takes over what `previous`, the editor this one replaces on the same buffer, as a jump
    /// within it does, still owes the buffer: its untouched auto-indentation, so the session that
    /// put it in still empties it, and its recordings.
    pub(crate) fn take_over(&mut self, previous: &mut Editor) {
        self.auto_indent = std::mem::take(&mut previous.auto_indent);
        self.recorders = std::mem::take(&mut previous.recorders);
    }

    pub fn set_selection(&mut self, selection: Selection) {
        // A motion ends the typing, even one that comes back to where the typing left off.
        self.document.buffer.write().history.end_typing(self.window);
        self.replacing = None;
        self.document.set_selection(selection);
    }

    /// Selects `selection` so the next key typed replaces its text, as a placeholder is typed over.
    pub fn select_to_replace(&mut self, selection: Selection) {
        self.set_selection(selection.clone());
        // Cursors alone have nothing to replace, and a key there acts as it would anyway.
        if selection.iter().any(|range| range.from() < range.to()) {
            self.replacing = Some(selection);
        }
    }

    /// Whether input typed now replaces the selection, which [`Self::select_to_replace`] armed.
    pub(crate) fn replaces_selection(&self) -> bool {
        self.replacing.as_ref() == Some(self.document.selection())
    }

    /// Applies an edit a movement made from input; the selection to replace is spent on it.
    pub(crate) fn apply_input(&mut self, edit: &PreparedEdit, runtime: &GlobalRuntime) -> bool {
        self.replacing = None;
        self.apply_prepared_edit(edit, runtime)
    }

    /// Moves the selection, and the selection armed to replace, through edits made elsewhere:
    /// every edit since the buffer last reached this editor, so both end aligned to its text.
    pub(crate) fn follow<'a>(&mut self, edits: impl IntoIterator<Item = &'a ChangeSet>) {
        for changes in edits {
            let armed = self.replacing.take();
            self.replacing = armed.map(|armed| armed.clamp_to(changes.len()).map(changes));
            self.document.follow(changes);
            self.carry_recordings(changes);
        }
        // Mapping keeps an offset whose span was replaced, so it can land inside a grapheme.
        self.document.clamp_selection();
        let buffer = self.document.buffer.read();
        let text = buffer.rope.slice(..);
        self.replacing = self
            .replacing
            .take()
            .map(|armed| armed.clamp_to(text.len_chars()).ensure_invariants(text));
    }

    /// Re-establish `mode`'s selection invariants, delegating the rule to the
    /// movement provider. Idempotent, and a no-op for modes that declare none.
    pub fn normalize_selection(&mut self, mode: &ModeId) {
        let normalized = {
            let buffer_guard = self.document.buffer.read();
            self.movement.normalize_selection(
                self.document.selection().clone(),
                buffer_guard.rope.slice(..),
                mode,
            )
        };
        if normalized != *self.document.selection() {
            self.document.set_selection(normalized);
        }
    }

    /// Applies an edit that is not the user typing: its own undo step, announced as untyped. One
    /// that changes no text only moves to its selection, if it has one.
    pub fn apply_change(&mut self, txn: Transaction, runtime: &GlobalRuntime) -> bool {
        let epoch = self.document.buffer.read().history.mutation_epoch();
        self.apply_prepared_edit(&PreparedEdit::new(txn, epoch), runtime)
    }

    /// Applies `edit` only to the buffer it was measured against: `false`, with nothing changed,
    /// when the buffer's epoch has moved past `base_epoch` (the edit is stale), the transaction is
    /// empty and has no selection to move to, or it does not fit the rope.
    pub fn apply_prepared_edit(&mut self, edit: &PreparedEdit, runtime: &GlobalRuntime) -> bool {
        let txn = &edit.transaction;
        if let Some(selection) = txn.selection().filter(|_| txn.changes().is_empty()) {
            return self.move_as_edit(selection, edit);
        }
        // What a change makes on being performed is not typed, even when it first was.
        let performs = self.performed.is_some();
        let typed_in = edit.typed_in.filter(|_| !performs);
        let typing = edit.history_coalescing && !performs && txn.changes().has_no_deletes();
        let join = if typing { Join::Typing } else { Join::New };
        let before = (!performs && !self.recorders.is_empty()).then(|| {
            (self.document.buffer.read().rope.clone(), self.document.selection().primary())
        });
        let applied =
            self.commit_edit(txn, edit.base_epoch, typed_in, join, edit.blank_lines, runtime);
        if let (Some((text, before)), Some(changes)) = (before, &applied) {
            self.note(edit.step.as_ref(), None, changes, &text, before);
        }
        applied.is_some()
    }

    /// Makes an `edit` that changes no text and only moves to `selection`.
    fn move_as_edit(&mut self, selection: &Selection, edit: &PreparedEdit) -> bool {
        if self.document.buffer.read().history.mutation_epoch() != edit.base_epoch {
            return false;
        }
        let go = |editor: &mut Self| editor.set_selection(selection.clone());
        match &edit.step {
            Some(Step::Run(rule)) => self.run_step(None, rule.clone(), go),
            _ => go(self),
        }
        true
    }

    /// Applies `txn`, measured at `base_epoch`, as part of this editor's last edit, so one undo
    /// takes back both. The selection is mapped through `txn`, not reset to where the revision
    /// left it. `auto_indents` says it is an auto-indenting edit. `false`, with nothing changed,
    /// when the last revision is not this editor's to amend (see [`Join::Amend`]), or the buffer
    /// refuses it.
    pub(crate) fn amend_last_edit(
        &mut self,
        txn: &Transaction,
        base_epoch: u64,
        auto_indents: bool,
        runtime: &GlobalRuntime,
    ) -> bool {
        let blank_lines = if auto_indents { BlankLines::Indent } else { BlankLines::Keep };
        let amended = self.commit_edit(txn, base_epoch, None, Join::Amend, blank_lines, runtime);
        if let Some(changes) = amended.as_ref().filter(|_| self.performed.is_none()) {
            self.carry_recordings(changes);
        }
        amended.is_some()
    }

    /// Commits `txn`, measured at `base_epoch`, placed as `join` says, and carries the selection,
    /// the armed replacement and the record of untouched auto-indentation through it. An edit
    /// that trims or auto-indents also empties the auto-indented lines it leaves behind. Returns
    /// the changes it made, or `None`, with nothing changed, when the buffer refuses it.
    fn commit_edit(
        &mut self,
        txn: &Transaction,
        base_epoch: u64,
        typed_in: Option<ModeId>,
        join: Join,
        blank_lines: BlankLines,
        runtime: &GlobalRuntime,
    ) -> Option<ChangeSet> {
        let (mut buffer, selection) = self.document.buffer_and_selection_mut();
        // Mapping the selection through changes that do not fit would panic.
        buffer.check(txn, base_epoch).ok()?;
        let trimmed = if join != Join::Amend && blank_lines != BlankLines::Keep {
            self.auto_indent.trimming(txn, base_epoch, &buffer.rope, selection)
        } else {
            None
        };
        let txn = trimmed.as_ref().unwrap_or(txn);
        // An amendment carries on from where the revision left the selection.
        let before = match join {
            Join::Amend => {
                if !buffer.history.can_amend(self.window) {
                    return None;
                }
                buffer.history.selections(buffer.history.current_revision())?.after.clone()
            }
            Join::New | Join::Typing => selection.clone(),
        };
        let landed = |from: &Selection| {
            txn.selection().cloned().unwrap_or_else(|| from.clone().map(txn.changes()))
        };
        let selections = RevisionSelections {
            window: self.window,
            before: before.clone(),
            after: landed(&before),
        };
        let epoch = buffer
            .commit(txn, base_epoch, Some(selections), typed_in, join, runtime.languages())
            .ok()?;
        *selection = landed(selection);
        self.replacing = self.replacing.take().map(|armed| armed.map(txn.changes()));
        let text = buffer.rope.slice(..);
        let auto_indents = blank_lines == BlankLines::Indent;
        self.auto_indent.carry(txn.changes(), base_epoch, text, epoch, selection, auto_indents);
        drop(buffer);
        let changes = txn.changes().clone();
        self.add_performed(&changes);
        Some(changes)
    }

    /// Undo the most recent edit. Returns `false` at the history root.
    pub fn undo(&mut self, runtime: &GlobalRuntime) -> bool {
        self.step_history(Buffer::undo, runtime)
    }

    /// Redo the most recently undone edit. Returns `false` at the history head.
    pub fn redo(&mut self, runtime: &GlobalRuntime) -> bool {
        self.step_history(Buffer::redo, runtime)
    }

    /// Runs `edits` so that one undo takes back all they did, as far as [`Self::fold_undo_since`]
    /// says.
    pub fn as_one_undo<R>(&mut self, edits: impl FnOnce(&mut Self) -> R) -> R {
        let since = self.document.buffer.read().history.current_revision();
        let made = edits(self);
        self.fold_undo_since(since);
        made
    }

    /// Makes one undo take back all this editor did since the buffer was at revision `since`,
    /// which may be several keys ago. Edits before a save or another editor's edit stay apart.
    /// Revisions between the two are no longer ones the buffer goes through.
    pub fn fold_undo_since(&mut self, since: RevisionId) {
        self.document.buffer.write().history.fold_since(since, self.window);
    }

    fn step_history(
        &mut self,
        step: fn(&mut Buffer, WindowId, &LanguageRegistry) -> Option<HistoryStep>,
        runtime: &GlobalRuntime,
    ) -> bool {
        let (mut buffer, selection) = self.document.buffer_and_selection_mut();
        let Some(step) = step(&mut buffer, self.window, runtime.languages()) else {
            return false;
        };
        *selection = match step.selection {
            Some((window, own)) if window == self.window => own,
            _ => selection.clone().map(&step.changes),
        };
        drop(buffer);
        if self.performed.is_some() {
            self.add_performed(&step.changes);
        } else {
            self.step_recordings(&step.changes);
        }
        true
    }

    fn add_performed(&mut self, changes: &ChangeSet) {
        self.performed = self.performed.take().map(|earlier| earlier.compose(changes.clone()));
    }

    /// Tells whoever listens where the selection went, if it moved since the last settle.
    fn announce_selection(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        let (buffer_id, version) = {
            let buffer = self.document.buffer.read();
            (buffer.id, buffer.history.mutation_epoch())
        };
        let now = (buffer_id, self.document.selection().clone());
        if self.settled.as_ref() == Some(&now) {
            return;
        }
        let (buffer_id, selection) = now.clone();
        self.settled = Some(now);
        let window = ctx.window_id();
        ctx.dispatch_event_here::<SelectionChanged>(SelectionChange {
            window,
            buffer_id,
            selection,
            version,
        });
    }
}

impl Renderable for Editor {
    type Mount = Focus;

    fn render(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, ctx: Ctx<'_, Of<Self>>) {
        let mode = ctx.mode();
        let cursor_style = self.movement.cursor_style(&mode);
        self.document.laid(area, Some(mode), ctx.in_window()).paint(buf, Some(cursor_style));
    }

    fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        // Clamp before widening: widening reads grapheme boundaries, so the selection
        // has to be in bounds first.
        self.document.clamp_selection();
        let mode = ctx.mode();
        self.normalize_selection(&mode);
        let ended = {
            let buffer = self.document.buffer.read();
            let epoch = buffer.history.mutation_epoch();
            self.auto_indent.take_ended(mode, &buffer.rope, epoch).map(|txn| (txn, epoch))
        };
        if let Some((txn, epoch)) = ended {
            // Through an op, so the next pass announces the deletion before what moved since.
            let runtime = Arc::clone(ctx.read_only().runtime());
            let handle = ctx.read_only().handle();
            ctx.reach(handle, move |editor: &mut Editor| {
                editor.amend_last_edit(&txn, epoch, false, &runtime);
            });
            return;
        }
        // The view follows the cursor once nothing else moves it.
        if let Some(area) = ctx.area() {
            self.document.settle_view(area, Some(mode), ctx.in_window());
        }
        self.announce_selection(ctx);
    }
}

impl Focusable for Editor {
    fn cursor(&self, area: Rect, ctx: Ctx<'_, Of<Self>>) -> Option<Cursor> {
        let mode = ctx.mode();
        let position = self.document.laid(area, Some(mode), ctx.in_window()).cursor_cell()?;
        Some(Cursor::new(position).style(self.movement.cursor_style(&mode)))
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut CtxMut<'_, Of<Self>>) {
        let mode = ctx.mode();
        let outcome = {
            let buffer_guard = self.document.buffer.read();
            let window = ctx.in_window();
            let view = EditorView::new(
                &buffer_guard,
                self.document.selection(),
                &window.config().editor,
                window.runtime().languages(),
                Some(mode),
                Over::of(self.replaces_selection()),
            );
            self.movement.handle_input(input, view, mode, window)
        };
        let Some(outcome) = outcome else { return };

        match outcome {
            MovementOutcome::Edit(edit) => {
                let _ = self.apply_input(&edit, ctx.runtime());
            }
            MovementOutcome::Move(selection) => {
                self.set_selection(selection);
            }
        }
    }
}

#[cfg(test)]
mod tests;
