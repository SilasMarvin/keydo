use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::utils::apply_transaction;
use crate::tui::widget::editor::utils::move_vert;

impl Editor {
    pub fn move_line_down(&mut self, count: u16) {
        let mut buffer_guard = self.buffer.write();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        let cursor = self.selection.primary().cursor(doc);
        let delta = count as isize;
        let selection = move_vert(doc, cursor, delta);
        let transaction = Transaction::new_from_slice(doc).with_selection(selection);

        apply_transaction(&mut buffer_guard.rope, &mut self.selection, transaction);
    }
}
