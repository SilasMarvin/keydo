//! Vim key notation (`:h key-notation`) to the key events a terminal would deliver.
//!
//! Keys terminals conflate are kept apart, as the kitty keyboard protocol keeps them: `<C-I>` is
//! Ctrl+i, not Tab; `<C-M>` is Ctrl+m, not Enter; `<NL>` is Ctrl+j. Shift on a character
//! (`<S-+>`) is rejected, because keydo's `KeyChord` folds Shift into the character and so has no
//! chord that tells `<S-+>` from `+`.

use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use snafu::Snafu;

#[derive(Debug, Clone, PartialEq, Eq, Snafu)]
pub enum KeyParseError {
    #[snafu(display("Unknown key name <{name}>"))]
    UnknownKey { name: String },

    #[snafu(display("<{name}> has no keydo chord: Shift is folded into the character"))]
    ShiftedChar { name: String },
}

/// Parses `keys`, e.g. `3w`, `d<C-End>`, `f<Space>`. A `<` that does not open a known
/// `<...>` group is the literal `<` key, as in vim.
pub fn parse_vim_keys(keys: &str) -> Result<Vec<KeyEvent>, KeyParseError> {
    let mut events = Vec::new();
    let mut rest = keys;
    while let Some(ch) = rest.chars().next() {
        if ch == '<'
            && let Some(end) = rest.find('>')
            && end > 1
            && !rest[1..end].contains('<')
        {
            events.push(parse_named(&rest[1..end])?);
            rest = &rest[end + 1..];
            continue;
        }
        events.push(char_key(ch));
        rest = &rest[ch.len_utf8()..];
    }
    Ok(events)
}

/// A typed character, reported with Shift when shifted, as terminals report it.
fn char_key(ch: char) -> KeyEvent {
    let modifiers = if ch.is_uppercase() { KeyModifiers::SHIFT } else { KeyModifiers::NONE };
    KeyEvent::new(KeyCode::Char(ch), modifiers)
}

/// The inside of a `<...>` group: modifier prefixes, then a key name or a single character.
fn parse_named(name: &str) -> Result<KeyEvent, KeyParseError> {
    let unknown = || KeyParseError::UnknownKey { name: name.to_owned() };

    let mut modifiers = KeyModifiers::NONE;
    let mut key = name;
    // A trailing `-` is the minus key itself (`<S-->`), not a separator.
    while key.len() > 2 && key.as_bytes()[1] == b'-' {
        modifiers |= match key.as_bytes()[0].to_ascii_uppercase() {
            b'C' => KeyModifiers::CONTROL,
            b'S' => KeyModifiers::SHIFT,
            b'A' | b'M' => KeyModifiers::ALT,
            b'D' => KeyModifiers::SUPER,
            _ => return Err(unknown()),
        };
        key = &key[2..];
    }

    let code = match key.to_ascii_lowercase().as_str() {
        "esc" => KeyCode::Esc,
        "cr" | "return" | "enter" => KeyCode::Enter,
        "nl" => return Ok(KeyEvent::new(KeyCode::Char('j'), modifiers | KeyModifiers::CONTROL)),
        "tab" => KeyCode::Tab,
        "bs" => KeyCode::Backspace,
        "del" => KeyCode::Delete,
        "space" => KeyCode::Char(' '),
        "lt" => KeyCode::Char('<'),
        "bar" => KeyCode::Char('|'),
        "bslash" => KeyCode::Char('\\'),
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "insert" => KeyCode::Insert,
        f if f.len() > 1 && f.starts_with('f') && f[1..].parse::<u8>().is_ok() => {
            KeyCode::F(f[1..].parse().map_err(|_| unknown())?)
        }
        _ => {
            let mut chars = key.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else { return Err(unknown()) };
            if modifiers.contains(KeyModifiers::SHIFT) {
                if !ch.is_ascii_alphabetic() {
                    return Err(KeyParseError::ShiftedChar { name: name.to_owned() });
                }
                // `<S-a>` is `A`.
                return Ok(KeyEvent::new(KeyCode::Char(ch.to_ascii_uppercase()), modifiers));
            }
            // Vim treats `<C-x>` and `<C-X>` alike.
            let ch = if modifiers.contains(KeyModifiers::CONTROL) {
                ch.to_ascii_lowercase()
            } else {
                ch
            };
            KeyCode::Char(ch)
        }
    };
    Ok(KeyEvent::new(code, modifiers))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn plain_characters_are_one_key_each() {
        assert_eq!(
            parse_vim_keys("3wG").unwrap(),
            vec![
                key(KeyCode::Char('3'), KeyModifiers::NONE),
                key(KeyCode::Char('w'), KeyModifiers::NONE),
                key(KeyCode::Char('G'), KeyModifiers::SHIFT),
            ]
        );
    }

    #[test]
    fn named_keys_and_modifiers() {
        assert_eq!(
            parse_vim_keys("d<C-End><CR><C-o><Space>").unwrap(),
            vec![
                key(KeyCode::Char('d'), KeyModifiers::NONE),
                key(KeyCode::End, KeyModifiers::CONTROL),
                key(KeyCode::Enter, KeyModifiers::NONE),
                key(KeyCode::Char('o'), KeyModifiers::CONTROL),
                key(KeyCode::Char(' '), KeyModifiers::NONE),
            ]
        );
    }

    #[test]
    fn conflated_terminal_keys_stay_distinct() {
        assert_eq!(parse_vim_keys("<NL>").unwrap(), parse_vim_keys("<C-J>").unwrap());
        assert_ne!(parse_vim_keys("<C-I>").unwrap(), parse_vim_keys("<Tab>").unwrap());
        assert_ne!(parse_vim_keys("<C-M>").unwrap(), parse_vim_keys("<CR>").unwrap());
    }

    #[test]
    fn a_lone_angle_bracket_is_the_key_itself() {
        assert_eq!(parse_vim_keys("<").unwrap(), vec![key(KeyCode::Char('<'), KeyModifiers::NONE)]);
        assert_eq!(parse_vim_keys("d<<").unwrap().len(), 3);
        assert_eq!(parse_vim_keys("<lt>").unwrap(), parse_vim_keys("<").unwrap());
    }

    #[test]
    fn shifted_symbols_have_no_chord() {
        assert!(matches!(parse_vim_keys("<S-+>"), Err(KeyParseError::ShiftedChar { .. })));
        assert!(matches!(parse_vim_keys("<S-->"), Err(KeyParseError::ShiftedChar { .. })));
        assert_eq!(
            parse_vim_keys("<S-a>").unwrap(),
            vec![key(KeyCode::Char('A'), KeyModifiers::SHIFT)]
        );
    }

    #[test]
    fn unknown_names_are_errors() {
        assert!(matches!(parse_vim_keys("<Nope>"), Err(KeyParseError::UnknownKey { .. })));
    }
}
