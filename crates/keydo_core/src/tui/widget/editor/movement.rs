use ropey::RopeSlice;

use crate::mode::ModeId;
use crate::selection::Selection;
use crate::term::TerminalInput;
use crate::transaction::Transaction;

pub trait EditorMovement: Send + Sync + 'static {
    fn handle_input(&mut self, input: &TerminalInput, view: EditorView<'_>) -> Option<Transaction>;
}

pub trait EditorMovementFactory: Send + Sync + 'static {
    fn create(&self) -> Box<dyn EditorMovement>;

    /// Initial mode to set when focusing the editor widget.
    fn default_mode(&self) -> ModeId;
}

pub struct EditorView<'a> {
    pub doc: RopeSlice<'a>,
    pub selection: &'a Selection,
}
