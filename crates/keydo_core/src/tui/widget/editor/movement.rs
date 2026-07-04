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
    pub(crate) allow_coalesce: bool,
}

impl PreparedEdit {
    pub(crate) fn new(
        transaction: Transaction,
        base_revision: RevisionId,
        base_epoch: u64,
    ) -> Self {
        Self { transaction, base_revision, base_epoch, allow_coalesce: false }
    }

    pub(crate) fn with_coalescing(mut self, allow_coalesce: bool) -> Self {
        self.allow_coalesce = allow_coalesce;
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
    /// detection by the editor, and opt into coalescing. The result is the only
    /// way to construct a `PreparedEdit` from outside the crate.
    pub fn prepare(&self, txn: Transaction, allow_coalesce: bool) -> PreparedEdit {
        PreparedEdit::new(txn, self.revision, self.epoch).with_coalescing(allow_coalesce)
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
