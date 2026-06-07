use crate::config::GlobalConfig;
use crate::line_ending::LineEnding;
use crate::mode::ModeId;
use crate::selection::Selection;
use crate::term::TerminalInput;
use crate::transaction::Transaction;

pub enum MovementOutcome {
    Edit(Transaction),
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
