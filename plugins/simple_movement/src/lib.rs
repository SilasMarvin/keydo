use crossterm::event::KeyCode;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use ropey::RopeSlice;

use keydo_core::line_ending;
use keydo_core::term::TerminalInput;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::{graphemes, selection::Selection};

pub struct EditorNormal;

impl Mode for EditorNormal {
    const ID: &'static str = "simple_movement.editor.normal";
    type Widget = Editor;
    const TITLE: Option<&'static str> = Some("Editor Normal");
}

pub struct SimpleMovementFactory;

impl EditorMovementFactory for SimpleMovementFactory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(SimpleMovement)
    }

    fn default_mode(&self) -> ModeId {
        EditorNormal::ID.into()
    }
}

pub struct SimpleMovement;

impl EditorMovement for SimpleMovement {
    fn handle_input(&mut self, input: &TerminalInput, view: EditorView<'_>) -> Option<Transaction> {
        let TerminalInput::Key(key) = input else {
            return None;
        };

        let cursor = view.selection.primary().cursor(view.doc);
        let new_selection = match key.code {
            KeyCode::Left => Selection::point(graphemes::prev_grapheme_boundary(view.doc, cursor)),
            KeyCode::Right => Selection::point(graphemes::next_grapheme_boundary(view.doc, cursor)),
            KeyCode::Up => move_vert(view.doc, cursor, -1),
            KeyCode::Down => move_vert(view.doc, cursor, 1),
            _ => return None,
        };

        Some(Transaction::new_from_slice(view.doc).with_selection(new_selection))
    }
}

fn move_vert(doc: RopeSlice<'_>, cursor: usize, delta: isize) -> Selection {
    let line = doc.char_to_line(cursor);

    let target_line = if delta < 0 {
        if line == 0 {
            return Selection::point(cursor);
        }
        line - 1
    } else {
        let last_line = doc.len_lines().saturating_sub(1);
        if line >= last_line {
            return Selection::point(cursor);
        }
        line + 1
    };

    let col = cursor - doc.line_to_char(line);
    let target_start = doc.line_to_char(target_line);
    let target_end = line_ending::line_end_char_index(&doc, target_line);
    let target_len = target_end.saturating_sub(target_start);
    Selection::point(target_start + col.min(target_len))
}
