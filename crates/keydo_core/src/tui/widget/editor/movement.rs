use std::any::TypeId;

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
use crate::tui::widget::editor::auto_indent::BlankLines;
use crate::tui::widget::editor::recording::step::Effect;
use crate::tui::widget::editor::recording::step::Over;
use crate::tui::widget::editor::recording::step::Rule;
use crate::tui::widget::editor::recording::step::Step;
use crate::tui::widget::editor::recording::step::has_selected;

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
    /// Set by [`EditorView::prepare`] for typed text.
    pub(crate) blank_lines: BlankLines,
    /// What a recording keeps to make this edit again. Without it the recording keeps the text
    /// the edit put in at the cursor.
    pub(crate) step: Option<Step>,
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
            blank_lines: BlankLines::Keep,
            step: None,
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

    /// Whose recording an editor always has going: what was last typed or done in one place, for a
    /// key to repeat. For a movement without an insert mode to record from entering to leaving, as
    /// [`Editor::start_recording`](crate::tui::widget::editor::Editor::start_recording) does.
    fn records_for(&self) -> Option<TypeId> {
        None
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
    /// The mode the editor is handling input in, or `None` when a recorded edit is made again.
    pub(crate) mode: Option<ModeId>,
    /// What typing does to what is selected, here and where it is repeated.
    over: Over,
}

impl<'a> EditorView<'a> {
    pub(crate) fn new(
        buffer: &'a Buffer,
        selection: &'a Selection,
        editor: &'a EditorConfig,
        languages: &'a LanguageRegistry,
        mode: Option<ModeId>,
        over: Over,
    ) -> Self {
        let epoch = buffer.history.mutation_epoch();
        Self { buffer, selection, editor, languages, epoch, mode, over }
    }

    /// Whether text typed now replaces what is selected.
    fn replaces_selection(&self) -> bool {
        self.over != Over::Keeps && has_selected(self.selection)
    }

    /// The same view, where an edit replaces the selected text, if any is selected.
    pub fn replacing_selection(mut self) -> Self {
        self.over = Over::Replaces;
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
            .replacing_selection(self.replaces_selection())
    }

    /// The edit `intent` makes here, or `None` when it changes nothing. Enter indents the new
    /// line, continues a line comment and splits a bracket pair; Tab indents to the next level;
    /// Backspace in leading whitespace deletes back to the previous indent stop.
    pub fn edit(&self, intent: &TextIntent) -> Option<PreparedEdit> {
        let indent = IndentContext::new(self.buffer, self.languages, self.editor);
        let replace = self.replaces_selection();
        let txn = match intent {
            TextIntent::Enter => Some(indent.insert_newline(self.selection, replace)),
            TextIntent::Tab if !replace => Some(indent.insert_tab(self.selection, 1)),
            TextIntent::Backspace if !replace => indent.delete_char_backward(self.selection),
            _ => intent.to_transaction(self.rope(), self.selection, self.insert_config()),
        }?;
        let mut edit = self.prepare(txn, intent);
        let again = intent.clone();
        let over = self.over;
        edit.step = Some(match intent {
            TextIntent::Insert(text) => {
                Step::Type { text: text.clone(), over_selection: over != Over::Keeps }
            }
            TextIntent::Backspace | TextIntent::Delete if over == Over::Placeholder => {
                Step::Run(Rule::editing(over, move |view| {
                    if view.replaces_selection() { view.edit(&again) } else { None }
                }))
            }
            _ => {
                let effect = match intent {
                    TextIntent::Backspace => Effect::Deletes,
                    TextIntent::Paste(_) | TextIntent::Delete => Effect::SameText,
                    _ => Effect::Varies,
                };
                let rule = Rule::editing(over, move |view| view.edit(&again));
                Step::Run(rule.with_effect(effect))
            }
        });
        Some(edit)
    }

    /// The edit `rule` makes here, for typing that [`Self::edit`] does not do, such as typing over
    /// what follows the cursor. A recording repeats it by asking `rule` again where it is
    /// repeated, replacing what is selected there if this view does. An edit of no text, with a
    /// selection, only moves there, as typing over a `)` that is already there does.
    /// [`Editor::perform`](crate::tui::widget::editor::Editor::perform) is the same for an action.
    pub fn edit_by(
        &self,
        rule: impl Fn(&EditorView<'_>) -> Option<PreparedEdit> + Send + Sync + 'static,
    ) -> Option<PreparedEdit> {
        let mut edit = rule(self)?;
        edit.step = Some(Step::Run(Rule::editing(self.over, rule)));
        Some(edit)
    }

    /// Stamp `txn`, which carries out `intent`, with this view's epoch for staleness detection. The
    /// intent decides whether it joins the previous undo step, whether it counts as typed in this
    /// view's mode, and, for [`TextIntent::Enter`], whether whitespace it inserted alone on a
    /// cursor's line is auto-indentation, emptied if still unused when the mode changes or a
    /// typed or auto-indenting edit lands elsewhere.
    ///
    /// A recording keeps it as the text it puts in at the cursor. To have it worked out again where
    /// it is repeated, prepare it in [`Self::edit_by`].
    pub fn prepare(&self, txn: Transaction, intent: &TextIntent) -> PreparedEdit {
        let mut edit = PreparedEdit::new(txn, self.epoch)
            .allow_history_coalescing(intent.coalesces_with_history());
        edit.typed_in = self.mode.filter(|_| intent.is_typed_text());
        edit.blank_lines = match intent {
            TextIntent::Enter => BlankLines::Indent,
            _ if intent.is_typed_text() => BlankLines::Trim,
            _ => BlankLines::Keep,
        };
        edit
    }
}
