use crate::config::EditorConfig;
use crate::config::GlobalConfig;
use crate::input::TextInsertConfig;
use crate::input::TextIntent;
use crate::line_ending::LineEnding;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::term::TerminalInput;
use crate::transaction::Transaction;

#[derive(Clone)]
pub struct PreparedEdit {
    pub(crate) transaction: Transaction,
    pub(crate) base_epoch: u64,
    /// Marks this edit as eligible to merge into the previous history entry's
    /// undo step when the typing-style coalescing conditions are met (intent
    /// opts in, no deletes, cursor at the prior post-state, within window).
    /// Set via [`PreparedEdit::allow_history_coalescing`].
    pub(crate) history_coalescing: bool,
    /// The mode the user typed this text in, for text they typed. Set by [`EditorView::prepare`].
    pub(crate) typed_in: Option<ModeId>,
}

impl PreparedEdit {
    pub(crate) fn new(transaction: Transaction, base_epoch: u64) -> Self {
        Self { transaction, base_epoch, history_coalescing: false, typed_in: None }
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

pub enum MovementOutcome {
    Edit(PreparedEdit),
    Move(Selection),
}

pub trait EditorMovement: Send + Sync + 'static {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        ctx: &EditorInputContext<'_>,
    ) -> Option<MovementOutcome>;

    /// Cursor style to render for the current mode. Defaults to block.
    fn cursor_style(&self, _mode: &ModeId) -> crate::tui::widget::cursor::CursorStyle {
        crate::tui::widget::cursor::CursorStyle::Block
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

pub struct EditorView<'a> {
    pub rope: &'a ropey::Rope,
    pub selection: &'a Selection,
    pub line_ending: LineEnding,
    pub(crate) epoch: u64,
    /// The mode the editor is handling input in.
    pub(crate) mode: ModeId,
    /// Text typed now replaces each selected range, as over a snippet's placeholder.
    pub(crate) replaces_selection: bool,
}

impl<'a> EditorView<'a> {
    /// Stamp `txn`, which carries out `intent`, with this view's epoch for staleness detection; the
    /// intent decides whether it joins the previous undo step and whether it counts as typed in
    /// this view's mode.
    ///
    /// This is the only way to construct a `PreparedEdit` from outside the crate.
    /// How text goes in here under `editor`, replacing the selection when it is armed to be.
    pub fn insert_config(&self, editor: &EditorConfig) -> TextInsertConfig {
        TextInsertConfig { replace_selection: self.replaces_selection, ..editor.into() }
    }

    pub fn prepare(&self, txn: Transaction, intent: &TextIntent) -> PreparedEdit {
        let mut edit = PreparedEdit::new(txn, self.epoch)
            .allow_history_coalescing(intent.coalesces_with_history());
        edit.typed_in = intent.is_typed_text().then_some(self.mode);
        edit
    }
}

pub struct EditorInputContext<'a> {
    config: &'a GlobalConfig,
    mode: ModeId,
}

impl<'a> EditorInputContext<'a> {
    pub fn new(config: &'a GlobalConfig, mode: ModeId) -> Self {
        Self { config, mode }
    }

    pub fn config(&self) -> &'a GlobalConfig {
        self.config
    }

    /// The editor widget's active mode when this input arrived.
    pub fn mode(&self) -> ModeId {
        self.mode
    }
}
