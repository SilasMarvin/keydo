use super::*;
use crate::keymap::KeyChord;
use crate::term::KeyModifiers;

fn press(line: &mut InputLine, code: KeyCode) -> bool {
    let key = KeyChord { code, modifiers: KeyModifiers::empty() };
    line.edit(&TerminalInput::Key(key), &EditorConfig::default())
}

#[test]
fn styled_text_and_cursor_share_the_viewport_inside_the_input_column() {
    let mut line = InputLine::new().with_prefix(": ");
    line.set_text("save_as src/café.rs");
    let mut cells = Buffer::empty(Rect::new(0, 0, 60, 1));
    let column = Rect::new(4, 0, 10, 1);
    line.render_with(column, &mut cells, |input| {
        assert_eq!(input.text, "café.rs");
        assert_eq!(input.available_width, 8);
        Line::styled(input.text, Style::default())
    });
    assert_eq!(cells[(12, 0)].symbol(), "s");
    assert_eq!(line.cursor(column).unwrap().primary.x, 13);
    let narrow = Rect::new(4, 0, 1, 1);
    line.render(narrow, &mut cells);
    assert_eq!(line.cursor(narrow).unwrap().primary.x, 4);
    assert!(line.cursor(Rect::default()).is_none());
}

#[test]
fn a_long_line_scrolls_to_its_cursor_without_cutting_a_wide_character() {
    let area = Rect::new(0, 0, 6, 1);
    let mut line = InputLine::new().with_prefix("> ");
    line.set_text("/dir/界x");
    let mut cells = Buffer::empty(area);
    line.render(area, &mut cells);
    assert_eq!(cells[(2, 0)].symbol(), "界");
    assert_eq!(cells[(4, 0)].symbol(), "x");
    assert_eq!(line.cursor(area).unwrap().primary.x, 5);

    assert!(!press(&mut line, KeyCode::Home));
    assert_eq!(line.cursor(area).unwrap().primary.x, 2);
    assert!(!press(&mut line, KeyCode::Right));
    assert!(press(&mut line, KeyCode::Char('a')));
    assert_eq!(line.text(), "/adir/界x");
    assert!(!press(&mut line, KeyCode::End));
    assert!(!press(&mut line, KeyCode::Left));
    assert!(press(&mut line, KeyCode::Backspace));
    assert_eq!(line.text(), "/adir/x");
}
