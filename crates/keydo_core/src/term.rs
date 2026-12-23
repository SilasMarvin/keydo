use crate::context::InWindow;
use crate::event::Event;
use crate::keymap::KeyChord;
use crate::window::WindowId;

/// Input from a terminal, delivered only to the window it happened in.
#[doc(hidden)]
pub struct TerminalEvent;

#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct TerminalInputEvent {
    pub window_id: WindowId,
    pub input: crossterm::event::Event,
}

impl Event for TerminalEvent {
    type Payload = TerminalInputEvent;
    type Scope = InWindow;
}

/// Input a widget is handed: a key press, a mouse event, or pasted text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalInput {
    Key(KeyChord),
    Mouse(MouseEvent),
    Paste(String),
}

impl TerminalInput {
    /// The input a terminal event carries for a widget; `None` for one it is not handed, such as a
    /// key release or a resize.
    pub(crate) fn from_crossterm(event: &crossterm::event::Event) -> Option<Self> {
        match event {
            crossterm::event::Event::Key(key) => KeyChord::from_crossterm(key).map(Self::Key),
            crossterm::event::Event::Mouse(mouse) => {
                Some(Self::Mouse(MouseEvent::from_crossterm(mouse)))
            }
            crossterm::event::Event::Paste(text) => Some(Self::Paste(text.clone())),
            _ => None,
        }
    }
}

/// A key, without its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyCode {
    Char(char),
    F(u8),
    Enter,
    Esc,
    Tab,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Right,
    Up,
    Down,
}

impl KeyCode {
    fn from_crossterm(code: crossterm::event::KeyCode) -> Option<Self> {
        use crossterm::event::KeyCode as C;
        Some(match code {
            C::Char(c) => Self::Char(c),
            C::F(n) => Self::F(n),
            C::Enter => Self::Enter,
            C::Esc => Self::Esc,
            C::Tab | C::BackTab => Self::Tab,
            C::Backspace => Self::Backspace,
            C::Delete => Self::Delete,
            C::Insert => Self::Insert,
            C::Home => Self::Home,
            C::End => Self::End,
            C::PageUp => Self::PageUp,
            C::PageDown => Self::PageDown,
            C::Left => Self::Left,
            C::Right => Self::Right,
            C::Up => Self::Up,
            C::Down => Self::Down,
            _ => return None,
        })
    }
}

/// The modifier keys held with a key or a mouse event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1);
    pub const CONTROL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);
    pub const HYPER: Self = Self(1 << 4);
    pub const META: Self = Self(1 << 5);

    pub const fn empty() -> Self {
        Self::NONE
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether every modifier in `other` is held.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    fn from_crossterm(modifiers: crossterm::event::KeyModifiers) -> Self {
        use crossterm::event::KeyModifiers as M;
        [
            (M::SHIFT, Self::SHIFT),
            (M::CONTROL, Self::CONTROL),
            (M::ALT, Self::ALT),
            (M::SUPER, Self::SUPER),
            (M::HYPER, Self::HYPER),
            (M::META, Self::META),
        ]
        .into_iter()
        .filter(|(theirs, _)| modifiers.contains(*theirs))
        .fold(Self::NONE, |held, (_, ours)| held | ours)
    }
}

impl std::ops::BitOr for KeyModifiers {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for KeyModifiers {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::Sub for KeyModifiers {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

impl KeyChord {
    /// The key press this chord is made by.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn to_crossterm(&self) -> crossterm::event::KeyEvent {
        use crossterm::event::KeyCode as C;
        use crossterm::event::KeyModifiers as M;
        let code = match self.code {
            KeyCode::Char(c) => C::Char(c),
            KeyCode::F(n) => C::F(n),
            KeyCode::Enter => C::Enter,
            KeyCode::Esc => C::Esc,
            KeyCode::Tab if self.modifiers.contains(KeyModifiers::SHIFT) => C::BackTab,
            KeyCode::Tab => C::Tab,
            KeyCode::Backspace => C::Backspace,
            KeyCode::Delete => C::Delete,
            KeyCode::Insert => C::Insert,
            KeyCode::Home => C::Home,
            KeyCode::End => C::End,
            KeyCode::PageUp => C::PageUp,
            KeyCode::PageDown => C::PageDown,
            KeyCode::Left => C::Left,
            KeyCode::Right => C::Right,
            KeyCode::Up => C::Up,
            KeyCode::Down => C::Down,
        };
        let modifiers = [
            (KeyModifiers::SHIFT, M::SHIFT),
            (KeyModifiers::CONTROL, M::CONTROL),
            (KeyModifiers::ALT, M::ALT),
            (KeyModifiers::SUPER, M::SUPER),
            (KeyModifiers::HYPER, M::HYPER),
            (KeyModifiers::META, M::META),
        ]
        .into_iter()
        .filter(|(ours, _)| self.modifiers.contains(*ours))
        .fold(M::NONE, |held, (_, theirs)| held | theirs);
        crossterm::event::KeyEvent::new(code, modifiers)
    }

    /// The chord a key press or repeat makes; `None` for a release or a key keydo does not name.
    #[doc(hidden)]
    pub fn from_crossterm(event: &crossterm::event::KeyEvent) -> Option<Self> {
        use crossterm::event::KeyEventKind;
        if event.kind == KeyEventKind::Release {
            return None;
        }
        let code = KeyCode::from_crossterm(event.code)?;
        let mut modifiers = KeyModifiers::from_crossterm(event.modifiers);
        // A typed character already carries its shift, so parsed bindings never name Shift+<char>.
        if matches!(code, KeyCode::Char(_)) {
            modifiers = modifiers - KeyModifiers::SHIFT;
        }
        // Shift+Tab arrives as `BackTab`; bindings write it as Tab with Shift.
        if event.code == crossterm::event::KeyCode::BackTab {
            modifiers |= KeyModifiers::SHIFT;
        }
        Some(Self { code, modifiers })
    }
}

/// A mouse event at a cell of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct MouseEvent {
    pub kind: MouseEventKind,
    pub column: u16,
    pub row: u16,
    pub modifiers: KeyModifiers,
}

impl MouseEvent {
    pub fn new(kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) -> Self {
        Self { kind, column, row, modifiers }
    }

    fn from_crossterm(event: &crossterm::event::MouseEvent) -> Self {
        use crossterm::event::MouseEventKind as K;
        let kind = match event.kind {
            K::Down(button) => MouseEventKind::Down(MouseButton::from_crossterm(button)),
            K::Up(button) => MouseEventKind::Up(MouseButton::from_crossterm(button)),
            K::Drag(button) => MouseEventKind::Drag(MouseButton::from_crossterm(button)),
            K::Moved => MouseEventKind::Moved,
            K::ScrollDown => MouseEventKind::ScrollDown,
            K::ScrollUp => MouseEventKind::ScrollUp,
            K::ScrollLeft => MouseEventKind::ScrollLeft,
            K::ScrollRight => MouseEventKind::ScrollRight,
        };
        Self::new(kind, event.column, event.row, KeyModifiers::from_crossterm(event.modifiers))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MouseEventKind {
    Down(MouseButton),
    Up(MouseButton),
    Drag(MouseButton),
    Moved,
    ScrollDown,
    ScrollUp,
    ScrollLeft,
    ScrollRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl MouseButton {
    fn from_crossterm(button: crossterm::event::MouseButton) -> Self {
        use crossterm::event::MouseButton as B;
        match button {
            B::Left => Self::Left,
            B::Right => Self::Right,
            B::Middle => Self::Middle,
        }
    }
}

#[cfg(test)]
mod tests {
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
}
