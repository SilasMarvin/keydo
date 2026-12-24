//! Keys: one chord, a sequence of them, and how both are written.

use snafu::Snafu;

use crate::term::KeyCode;
use crate::term::KeyModifiers;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl KeyChord {
    /// The character it types: one held with no modifier but Shift, which the character has in it.
    pub(crate) fn typed_char(&self) -> Option<char> {
        match self.code {
            KeyCode::Char(char) if self.modifiers.is_empty() => Some(char),
            _ => None,
        }
    }
}

/// The inverse of parsing a chord: `Ctrl+Alt+x`, `PageUp`, `g`.
impl std::fmt::Display for KeyChord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (modifier, name) in [
            (KeyModifiers::CONTROL, "Ctrl"),
            (KeyModifiers::ALT, "Alt"),
            (KeyModifiers::SHIFT, "Shift"),
            (KeyModifiers::SUPER, "Super"),
            (KeyModifiers::HYPER, "Hyper"),
            (KeyModifiers::META, "Meta"),
        ] {
            if self.modifiers.contains(modifier) {
                write!(f, "{name}+")?;
            }
        }
        match self.code {
            KeyCode::Char(' ') => write!(f, "Space"),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::F(n) => write!(f, "F{n}"),
            KeyCode::Enter => write!(f, "Enter"),
            KeyCode::Esc => write!(f, "Esc"),
            KeyCode::Tab => write!(f, "Tab"),
            KeyCode::Backspace => write!(f, "Backspace"),
            KeyCode::Delete => write!(f, "Delete"),
            KeyCode::Insert => write!(f, "Insert"),
            KeyCode::Home => write!(f, "Home"),
            KeyCode::End => write!(f, "End"),
            KeyCode::PageUp => write!(f, "PageUp"),
            KeyCode::PageDown => write!(f, "PageDown"),
            KeyCode::Left => write!(f, "Left"),
            KeyCode::Right => write!(f, "Right"),
            KeyCode::Up => write!(f, "Up"),
            KeyCode::Down => write!(f, "Down"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum KeySequenceToken {
    Chord(KeyChord),
    Leader,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySequence(pub Vec<KeySequenceToken>);

impl KeySequence {
    pub fn new(chords: impl Into<Vec<KeyChord>>) -> Self {
        Self(chords.into().into_iter().map(KeySequenceToken::Chord).collect())
    }

    pub fn char(char: char) -> Self {
        KeyChord::from(char).into()
    }

    pub fn parse(input: &str) -> Result<Self, ParseKeySequenceError> {
        let mut chords = Vec::new();
        for token in input.split_whitespace() {
            if token == "Leader" {
                chords.push(KeySequenceToken::Leader);
            } else {
                chords.push(KeySequenceToken::Chord(parse_key_chord(token)?));
            }
        }
        Ok(Self(chords))
    }

    pub fn chords_only(&self) -> Option<Vec<KeyChord>> {
        let mut chords = Vec::new();
        for token in &self.0 {
            match token {
                KeySequenceToken::Chord(chord) => chords.push(chord.clone()),
                KeySequenceToken::Leader => return None,
            }
        }
        Some(chords)
    }

    /// These keys, as a group's prefix, then `rest`.
    ///
    /// # Panics
    ///
    /// If both start with `Leader` and `rest` goes on: it was written in full by mistake.
    pub(super) fn join(&self, rest: &Self) -> Self {
        let leads = |keys: &Self| keys.0.first() == Some(&KeySequenceToken::Leader);
        assert!(
            !(leads(self) && leads(rest) && rest.0.len() > 1),
            "'{rest}' is bound in the group '{self}', so write only the keys after '{self}'"
        );
        Self(self.0.iter().chain(&rest.0).cloned().collect())
    }

    pub fn expand_with_leader(&self, leader: &[KeyChord]) -> Vec<KeyChord> {
        let mut expanded = Vec::new();
        for token in &self.0 {
            match token {
                KeySequenceToken::Chord(chord) => expanded.push(chord.clone()),
                KeySequenceToken::Leader => expanded.extend_from_slice(leader),
            }
        }
        expanded
    }
}

impl std::fmt::Display for KeySequence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::with_capacity(self.0.len());
        for token in &self.0 {
            match token {
                KeySequenceToken::Leader => parts.push("Leader".to_string()),
                KeySequenceToken::Chord(chord) => parts.push(format_key_chord(chord)),
            }
        }
        write!(f, "{}", parts.join(" "))
    }
}

impl From<char> for KeyChord {
    fn from(char: char) -> Self {
        KeyCode::Char(char).into()
    }
}

impl From<KeyCode> for KeyChord {
    fn from(code: KeyCode) -> Self {
        Self { code, modifiers: KeyModifiers::NONE }
    }
}

impl From<KeyChord> for KeySequence {
    fn from(value: KeyChord) -> Self {
        Self(vec![KeySequenceToken::Chord(value)])
    }
}

impl From<Vec<KeyChord>> for KeySequence {
    fn from(value: Vec<KeyChord>) -> Self {
        Self(value.into_iter().map(KeySequenceToken::Chord).collect())
    }
}

impl From<&[KeyChord]> for KeySequence {
    fn from(value: &[KeyChord]) -> Self {
        Self(value.iter().cloned().map(KeySequenceToken::Chord).collect())
    }
}

impl<const N: usize> From<[KeyChord; N]> for KeySequence {
    fn from(value: [KeyChord; N]) -> Self {
        Self(value.into_iter().map(KeySequenceToken::Chord).collect())
    }
}

impl From<&str> for KeySequence {
    fn from(value: &str) -> Self {
        Self::parse(value).unwrap_or_else(|e| panic!("Invalid key sequence {value:?}: {e}"))
    }
}

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum ParseKeySequenceError {
    #[snafu(display("Invalid key chord: {token}"))]
    #[non_exhaustive]
    InvalidChord { token: String },

    #[snafu(display("Invalid key: {token}"))]
    #[non_exhaustive]
    InvalidKey { token: String },

    #[snafu(display("Invalid function key: {token}"))]
    #[non_exhaustive]
    InvalidFunctionKey { token: String },
}

// Some control-key chords are collapsed by terminals into non-modified key codes, which makes
// them effectively unbindable (or indistinguishable from another key). Keep this list small and
// warn early so users are not surprised when a binding never fires.
pub fn dangerous_chord_reason(chord: &KeyChord) -> Option<&'static str> {
    if !chord.modifiers.contains(KeyModifiers::CONTROL) {
        return None;
    }

    match chord.code {
        KeyCode::Char('j') | KeyCode::Char('J') => Some("Ctrl+J is often normalized to Enter."),
        KeyCode::Char('m') | KeyCode::Char('M') => Some("Ctrl+M is often normalized to Enter."),
        KeyCode::Char('i') | KeyCode::Char('I') => Some("Ctrl+I is often normalized to Tab."),
        KeyCode::Char('h') | KeyCode::Char('H') => Some("Ctrl+H is often normalized to Backspace."),
        KeyCode::Char('[') => Some("Ctrl+[ is often normalized to Esc."),
        KeyCode::Char(' ') => Some("Ctrl+Space is often normalized to NUL."),
        KeyCode::Char('?') => Some("Ctrl+? is often normalized to Delete."),
        _ => None,
    }
}

pub fn default_leader_sequence() -> KeySequence {
    KeySequence::from(KeyChord { code: KeyCode::Char('k'), modifiers: KeyModifiers::CONTROL })
}

fn parse_key_chord(token: &str) -> Result<KeyChord, ParseKeySequenceError> {
    let mut modifiers = KeyModifiers::empty();
    let mut parts = token.split('+').peekable();

    let mut key_part: Option<&str> = None;
    while let Some(part) = parts.next() {
        let part = part.trim();
        if part.is_empty() {
            return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
        }
        if parts.peek().is_none() {
            key_part = Some(part);
            break;
        }

        let modifier = match part {
            "Ctrl" => KeyModifiers::CONTROL,
            "Alt" => KeyModifiers::ALT,
            "Shift" => KeyModifiers::SHIFT,
            "Super" => KeyModifiers::SUPER,
            "Hyper" => KeyModifiers::HYPER,
            "Meta" => KeyModifiers::META,
            _ => return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() }),
        };

        if modifiers.contains(modifier) {
            return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
        }
        modifiers |= modifier;
    }

    let Some(key_part) = key_part else {
        return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
    };
    if key_part.trim().is_empty() {
        return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
    }

    let code = parse_key_code(key_part)?;
    if matches!(code, KeyCode::Char(_)) && modifiers.contains(KeyModifiers::SHIFT) {
        return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
    }
    Ok(KeyChord { code, modifiers })
}

fn parse_key_code(token: &str) -> Result<KeyCode, ParseKeySequenceError> {
    let normalized = token.trim();
    if normalized.is_empty() {
        return Err(ParseKeySequenceError::InvalidKey { token: token.to_string() });
    }

    let code = match normalized {
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        "Delete" => KeyCode::Delete,
        "Insert" => KeyCode::Insert,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Space" => KeyCode::Char(' '),
        _ => {
            // `F` followed by digits is a function key (`F5`); a bare `F` (or
            // `F` + non-digits) falls through to the single-char branch so the
            // character `F` stays bindable.
            if let Some(rest) = normalized.strip_prefix('F')
                && !rest.is_empty()
                && rest.bytes().all(|b| b.is_ascii_digit())
            {
                let n = rest.parse::<u8>().map_err(|_| {
                    ParseKeySequenceError::InvalidFunctionKey { token: token.to_string() }
                })?;
                if !(1..=24).contains(&n) {
                    return Err(ParseKeySequenceError::InvalidFunctionKey {
                        token: token.to_string(),
                    });
                }
                return Ok(KeyCode::F(n));
            }

            let mut chars = normalized.chars();
            let Some(ch) = chars.next() else {
                return Err(ParseKeySequenceError::InvalidKey { token: token.to_string() });
            };
            if chars.next().is_some() {
                return Err(ParseKeySequenceError::InvalidKey { token: token.to_string() });
            }
            KeyCode::Char(ch)
        }
    };

    Ok(code)
}

fn format_key_chord(chord: &KeyChord) -> String {
    let mut parts: Vec<String> = Vec::new();
    if chord.modifiers.contains(KeyModifiers::CONTROL) {
        parts.push("Ctrl".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::ALT) {
        parts.push("Alt".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::SHIFT) {
        parts.push("Shift".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::SUPER) {
        parts.push("Super".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::HYPER) {
        parts.push("Hyper".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::META) {
        parts.push("Meta".to_string());
    }
    parts.push(format_key_code(&chord.code));
    parts.join("+")
}

fn format_key_code(code: &KeyCode) -> String {
    match code {
        KeyCode::Enter => "Enter".to_string(),
        KeyCode::Esc => "Esc".to_string(),
        KeyCode::Tab => "Tab".to_string(),
        KeyCode::Backspace => "Backspace".to_string(),
        KeyCode::Delete => "Delete".to_string(),
        KeyCode::Insert => "Insert".to_string(),
        KeyCode::Home => "Home".to_string(),
        KeyCode::End => "End".to_string(),
        KeyCode::PageUp => "PageUp".to_string(),
        KeyCode::PageDown => "PageDown".to_string(),
        KeyCode::Left => "Left".to_string(),
        KeyCode::Right => "Right".to_string(),
        KeyCode::Up => "Up".to_string(),
        KeyCode::Down => "Down".to_string(),
        KeyCode::F(n) => format!("F{n}"),
        KeyCode::Char(' ') => "Space".to_string(),
        KeyCode::Char(ch) => ch.to_string(),
    }
}

#[cfg(test)]
mod tests;
