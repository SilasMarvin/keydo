use crate::config::GlobalConfig;
use crate::history::RevisionId;
use crate::line_ending::LineEnding;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::term::TerminalInput;
use crate::transaction::Transaction;

#[derive(Clone)]
pub struct PreparedEdit {
    pub(crate) transaction: Transaction,
    pub(crate) base_revision: RevisionId,
    pub(crate) base_epoch: u64,
    /// Marks this edit as eligible to merge into the previous history entry's
    /// undo step when the typing-style coalescing conditions are met (intent
    /// opts in, no deletes, cursor at the prior post-state, within window).
    /// Set via [`PreparedEdit::allow_history_coalescing`].
    pub(crate) history_coalescing: bool,
}

impl PreparedEdit {
    pub(crate) fn new(
        transaction: Transaction,
        base_revision: RevisionId,
        base_epoch: u64,
    ) -> Self {
        Self { transaction, base_revision, base_epoch, history_coalescing: false }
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
    /// The runner calls this once after every action, event, and input that could
    /// have touched an editor's selection, so an implementation states the shape a
    /// mode's selections have rather than every operation re-deriving it. A block
    /// cursor mode widens bare cursors here (see [`Selection::min_width_1`]) and
    /// every operation downstream reads the range it is given.
    ///
    /// Must be idempotent: it runs against its own output on the next action.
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
    pub(crate) revision: RevisionId,
    pub(crate) epoch: u64,
}

impl<'a> EditorView<'a> {
    /// Stamp a transaction with this view's revision and epoch for staleness
    /// detection by the editor. `coalesce_with_history` enables merging into
    /// the previous undo step when the typing-style coalescing conditions are
    /// met; set it to `true` for typing-style intents (single-character
    /// inserts) and `false` for anything that should stand on its own.
    ///
    /// This is the only way to construct a `PreparedEdit` from outside
    /// the crate.
    pub fn prepare(&self, txn: Transaction, coalesce_with_history: bool) -> PreparedEdit {
        PreparedEdit::new(txn, self.revision, self.epoch)
            .allow_history_coalescing(coalesce_with_history)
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
