use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use crossterm::event::KeyEventState;

use super::*;

fn crossterm_key(
    code: crossterm::event::KeyCode,
    modifiers: crossterm::event::KeyModifiers,
    kind: KeyEventKind,
) -> crossterm::event::Event {
    crossterm::event::Event::Key(KeyEvent { code, modifiers, kind, state: KeyEventState::NONE })
}

#[test]
fn a_key_release_is_not_input() {
    let release = crossterm_key(
        crossterm::event::KeyCode::Char('a'),
        crossterm::event::KeyModifiers::NONE,
        KeyEventKind::Release,
    );
    assert_eq!(TerminalInput::from_crossterm(&release), None);
}

#[test]
fn a_shifted_character_carries_its_shift_in_the_character() {
    let press = crossterm_key(
        crossterm::event::KeyCode::Char('W'),
        crossterm::event::KeyModifiers::SHIFT | crossterm::event::KeyModifiers::CONTROL,
        KeyEventKind::Press,
    );
    let expected = KeyChord { code: KeyCode::Char('W'), modifiers: KeyModifiers::CONTROL };
    assert_eq!(TerminalInput::from_crossterm(&press), Some(TerminalInput::Key(expected)));
}

#[test]
fn back_tab_is_tab_with_shift() {
    let press = crossterm_key(
        crossterm::event::KeyCode::BackTab,
        crossterm::event::KeyModifiers::NONE,
        KeyEventKind::Press,
    );
    let expected = KeyChord { code: KeyCode::Tab, modifiers: KeyModifiers::SHIFT };
    assert_eq!(TerminalInput::from_crossterm(&press), Some(TerminalInput::Key(expected)));
}

#[test]
fn a_key_keydo_does_not_name_is_not_input() {
    let press = crossterm_key(
        crossterm::event::KeyCode::Menu,
        crossterm::event::KeyModifiers::NONE,
        KeyEventKind::Press,
    );
    assert_eq!(TerminalInput::from_crossterm(&press), None);
}

#[test]
fn a_mouse_event_keeps_its_button_cell_and_modifiers() {
    let click = crossterm::event::Event::Mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Right),
        column: 4,
        row: 9,
        modifiers: crossterm::event::KeyModifiers::ALT,
    });
    let expected =
        MouseEvent::new(MouseEventKind::Down(MouseButton::Right), 4, 9, KeyModifiers::ALT);
    assert_eq!(TerminalInput::from_crossterm(&click), Some(TerminalInput::Mouse(expected)));
}

#[test]
fn a_paste_is_its_text() {
    let paste = crossterm::event::Event::Paste("hi".to_string());
    assert_eq!(TerminalInput::from_crossterm(&paste), Some(TerminalInput::Paste("hi".into())));
}
