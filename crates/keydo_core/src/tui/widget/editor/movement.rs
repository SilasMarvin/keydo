use ropey::Rope;

use crate::buffer::core::Buffer;
use crate::config::EditorConfig;
use crate::context::Ctx;
use crate::context::InWindow;
use crate::indent::IndentContext;
use crate::input::TextInsertConfig;
use crate::input::TextIntent;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::syntax::LanguageRegistry;
use crate::term::TerminalInput;
use crate::transaction::Transaction;
use crate::tui::widget::editor::insertion::Key;

#[derive(Clone)]
pub struct PreparedEdit {
    pub(crate) transaction: Transaction,
    pub(crate) base_epoch: u64,
    /// The edit is typing, which joins the undo step of the typing before it as
    /// [`Join::Typing`](crate::history::Join::Typing) allows. Set via
    /// [`PreparedEdit::allow_history_coalescing`].
    pub(crate) history_coalescing: bool,
    /// The mode the user typed this text in, for text they typed. Set by [`EditorView::prepare`].
    pub(crate) typed_in: Option<ModeId>,
    /// The edit auto-indents the lines it leaves cursors on, like Enter. Set by
    /// [`EditorView::prepare`].
    pub(crate) auto_indents: bool,
    /// The key this carries out, to be carried out again when the insert is repeated.
    pub(crate) key: Option<Key>,
}

impl PreparedEdit {
    /// An edit of `transaction`, measured against the buffer at `base_epoch`, that is not typed
    /// text: its own undo step.
    pub fn new(transaction: Transaction, base_epoch: u64) -> Self {
        Self {
            transaction,
            base_epoch,
            history_coalescing: false,
            typed_in: None,
            auto_indents: false,
            key: None,
        }
    }

    /// Mark this edit as eligible to merge into the previous history entry's
    /// undo step. Pass `true` for typing-style edits (single-character
    /// inserts), `false` for anything that should always stand on its own
    /// (pastes, structural edits, deletes).
    pub(crate) fn allow_history_coalescing(mut self, history_coalescing: bool) -> Self {
        self.history_coalescing = history_coalescing;
        self
    }
}

#[non_exhaustive]
pub enum MovementOutcome {
    Edit(PreparedEdit),
    Move(Selection),
}

pub trait EditorMovement: Send + Sync + 'static {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        mode: ModeId,
        ctx: Ctx<'_, InWindow>,
    ) -> Option<MovementOutcome>;

    /// Cursor style to render for the current mode. Defaults to block.
    fn cursor_style(&self, _mode: &ModeId) -> crate::tui::widget::cursor::CursorStyle {
        crate::tui::widget::cursor::CursorStyle::Block
    }

    /// Whether the cursor sits between characters, at a range's head, rather than on the last
    /// character of the range. The selection is then drawn whatever the cursor's style.
    fn cursor_between_chars(&self) -> bool {
        false
    }

    /// Bring `selection` back to what `mode` considers well-formed. Defaults to
    /// leaving it alone.
    ///
    /// States the shape a mode's selections have rather than every operation
    /// re-deriving it: a block-cursor mode widens bare cursors here (see
    /// [`Selection::min_width_1`]), and everything downstream reads what it is given.
    ///
    /// Must be idempotent.
    fn normalize_selection(
        &self,
        selection: Selection,
        _text: ropey::RopeSlice,
        _mode: &ModeId,
    ) -> Selection {
        selection
    }
}

pub trait EditorMovementFactory: Send + Sync + 'static {
    fn create(&self) -> Box<dyn EditorMovement>;

    /// Initial mode to set when focusing the editor widget.
    fn default_mode(&self) -> ModeId;
}

/// What a movement sees of the editor it handles input for, and the edits it can prepare there.
pub struct EditorView<'a> {
    pub(crate) buffer: &'a Buffer,
    pub(crate) selection: &'a Selection,
    pub(crate) editor: &'a EditorConfig,
    pub(crate) languages: &'a LanguageRegistry,
    pub(crate) epoch: u64,
    /// The mode the editor is handling input in.
    pub(crate) mode: ModeId,
    /// Text typed now replaces each selected range, as over a placeholder.
    pub(crate) replaces_selection: bool,
}

impl<'a> EditorView<'a> {
    /// The same view, where an edit replaces the selected text, if any is selected.
    pub fn replacing_selection(mut self) -> Self {
        self.replaces_selection |= self.selection.iter().any(|range| !range.is_empty());
        self
    }

    /// The buffer's text.
    pub fn rope(&self) -> &'a Rope {
        &self.buffer.rope
    }

    /// The editor's selection.
    pub fn selection(&self) -> &'a Selection {
        self.selection
    }

    /// How text goes in here: with the buffer's line ending and indentation, replacing the
    /// selection when it is armed to be.
    pub fn insert_config(&self) -> TextInsertConfig {
        TextInsertConfig::new(self.buffer.line_ending, self.buffer.indentation(self.editor))
            .replacing_selection(self.replaces_selection)
    }

    /// The edit `intent` makes here, or `None` when it changes nothing. Enter indents the new
    /// line, continues a line comment and splits a bracket pair; Tab indents to the next level;
    /// Backspace in leading whitespace deletes back to the previous indent stop.
    pub fn edit(&self, intent: &TextIntent) -> Option<PreparedEdit> {
        let indent = IndentContext::new(self.buffer, self.languages, self.editor);
        let txn = carry_out(intent, &indent, self.selection, self.insert_config())?;
        let mut edit = self.prepare(txn, intent);
        let key = if self.replaces_selection { Key::Over } else { Key::Text };
        edit.key = Some(key(intent.clone()));
        Some(edit)
    }

    /// Stamp `txn`, which carries out `intent`, with this view's epoch for staleness detection. The
    /// intent decides whether it joins the previous undo step, whether it counts as typed in this
    /// view's mode, and, for [`TextIntent::Enter`], whether whitespace it inserted alone on a
    /// cursor's line is auto-indentation, emptied if still unused when the mode changes or a
    /// typed or auto-indenting edit lands elsewhere.
    pub fn prepare(&self, txn: Transaction, intent: &TextIntent) -> PreparedEdit {
        let mut edit = PreparedEdit::new(txn, self.epoch)
            .allow_history_coalescing(intent.coalesces_with_history());
        edit.typed_in = intent.is_typed_text().then_some(self.mode);
        edit.auto_indents = matches!(intent, TextIntent::Enter);
        edit
    }
}

/// What `intent` does at `selection`, as [`EditorView::edit`] says.
pub(crate) fn carry_out(
    intent: &TextIntent,
    indent: &IndentContext,
    selection: &Selection,
    insert: TextInsertConfig,
) -> Option<Transaction> {
    let replace = insert.replace_selection;
    match intent {
        TextIntent::Enter => Some(indent.insert_newline(selection, replace)),
        TextIntent::Tab if !replace => Some(indent.insert_tab(selection, 1)),
        TextIntent::Backspace if !replace => indent.delete_char_backward(selection),
        _ => intent.to_transaction(indent.rope(), selection, insert),
    }
}
