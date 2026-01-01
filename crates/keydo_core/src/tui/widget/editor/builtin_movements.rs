use crate::graphemes;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::utils::move_vert;

impl Editor {
    pub fn move_line_down(&mut self, count: u16, extend: bool) {
        let buffer_guard = self.document.buffer.write();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        let delta = count as isize;
        self.document.selection = move_vert(doc, self.document.selection.clone(), delta, extend);
    }

    pub fn move_line_up(&mut self, count: u16, extend: bool) {
        let buffer_guard = self.document.buffer.write();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        let delta = -(count as isize);
        self.document.selection = move_vert(doc, self.document.selection.clone(), delta, extend);
    }

    pub fn move_char_left(&mut self, count: u16, extend: bool) {
        let buffer_guard = self.document.buffer.write();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        self.document.selection = self.document.selection.clone().transform(|range| {
            let mut cursor = range.cursor(doc);
            for _ in 0..count {
                let new_cursor = graphemes::prev_grapheme_boundary(doc, cursor);
                if new_cursor == cursor {
                    break;
                }
                cursor = new_cursor;
            }
            range.put_cursor(doc, cursor, extend)
        });
    }

    pub fn move_char_right(&mut self, count: u16, extend: bool) {
        let buffer_guard = self.document.buffer.write();
        let rope = &buffer_guard.rope;
        let doc = rope.slice(..);

        self.document.selection = self.document.selection.clone().transform(|range| {
            let cursor = range.cursor(doc);
            let mut cursor = cursor;
            for _ in 0..count {
                let new_cursor = graphemes::next_grapheme_boundary(doc, cursor);
                if new_cursor == cursor {
                    break;
                }
                cursor = new_cursor;
            }
            range.put_cursor(doc, cursor, extend)
        });
    }
}
