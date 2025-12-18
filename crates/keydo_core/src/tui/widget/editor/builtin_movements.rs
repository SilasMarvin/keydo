use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::utils::move_vert;

impl Editor {
    pub fn move_line_down(&mut self, count: u16, extend: bool) {
        let buffer_guard = self.buffer.write();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        let delta = count as isize;
        self.selection = move_vert(doc, self.selection.clone(), delta, extend);
    }
}
