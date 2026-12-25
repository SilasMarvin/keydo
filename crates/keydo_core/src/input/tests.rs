use super::*;
use crate::config::EditorConfig;
use crate::indent::IndentWidth;
use crate::line_ending::NATIVE_LINE_ENDING;

impl From<&EditorConfig> for TextInsertConfig {
    fn from(config: &EditorConfig) -> Self {
        Self::new(NATIVE_LINE_ENDING, config.indentation)
    }
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyChord {
    KeyChord { code, modifiers }
}

#[test]
fn mapper_rejects_ctrl() {
    let mapper = TextInputMapper::default();
    let input = TerminalInput::Key(key(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(mapper.map(&input), None);
}

#[test]
fn mapper_takes_shift_tab_for_no_text() {
    let mapper = TextInputMapper::default();
    let input = TerminalInput::Key(key(KeyCode::Tab, KeyModifiers::SHIFT));
    assert_eq!(mapper.map(&input), None);
}

#[test]
fn mapper_char_ok() {
    let mapper = TextInputMapper::default();
    let input = TerminalInput::Key(key(KeyCode::Char('a'), KeyModifiers::NONE));
    assert_eq!(mapper.map(&input), Some(TextIntent::Insert(Tendril::from("a"))));
}

#[test]
fn intent_backspace_respects_grapheme() {
    let rope = Rope::from("a👍"); // '👍' is one grapheme, two chars
    let selection = Selection::point(rope.len_chars()); // cursor at end
    let config = EditorConfig::default();
    let insert = TextInsertConfig::from(&config);
    let txn = TextIntent::Backspace.to_transaction(&rope, &selection, insert).unwrap();

    let mut doc = rope.clone();
    assert!(txn.apply(&mut doc));
    assert_eq!(doc.to_string(), "a");
}

#[test]
fn intent_delete_noop_at_eof() {
    let rope = Rope::from("abc");
    let selection = Selection::point(rope.len_chars());
    let config = EditorConfig::default();
    let insert = TextInsertConfig::from(&config);
    assert!(TextIntent::Delete.to_transaction(&rope, &selection, insert).is_none());
}

#[test]
fn text_state_apply() {
    let mut state: TextState = "a👍".parse().unwrap();
    let config = EditorConfig::default();
    assert!(state.apply_intent(&TextIntent::Backspace, (&config).into()));
    assert_eq!(state.to_string(), "a");
    assert_eq!(state.selection.primary().cursor(state.rope.slice(..)), 1);
}

#[test]
fn enter_uses_configured_line_ending() {
    let rope = Rope::from("a");
    let selection = Selection::point(rope.len_chars());
    let config = EditorConfig::default();
    let insert =
        TextInsertConfig { line_ending: LineEnding::Crlf, ..TextInsertConfig::from(&config) };
    let txn = TextIntent::Enter.to_transaction(&rope, &selection, insert).unwrap();

    let mut doc = rope.clone();
    assert!(txn.apply(&mut doc));
    assert_eq!(doc.to_string(), "a\r\n");
}

#[test]
fn tab_inserts_spaces_when_configured() {
    let rope = Rope::new();
    let selection = Selection::point(0);
    let config = EditorConfig::default();
    let insert = TextInsertConfig {
        indentation: Indentation::spaces(IndentWidth::new(3).expect("1 to 16")),
        ..TextInsertConfig::from(&config)
    };
    let txn = TextIntent::Tab.to_transaction(&rope, &selection, insert).unwrap();

    let mut doc = rope.clone();
    assert!(txn.apply(&mut doc));
    assert_eq!(doc.to_string(), "   ");
}

#[test]
fn paste_normalizes_line_endings_but_insert_does_not() {
    let rope = Rope::new();
    let selection = Selection::point(0);
    let insert = TextInsertConfig::from(&EditorConfig::default());

    // Pasted text carries its origin's line endings; they have to reach the buffer as the
    // buffer's own or the whole paste lands on one line.
    let paste = TextIntent::Paste(Tendril::from("a\r\nb\r\nc"));
    let mut doc = rope.clone();
    assert!(paste.to_transaction(&rope, &selection, insert).unwrap().apply(&mut doc));
    assert_eq!(doc.to_string(), "a\nb\nc");
    assert_eq!(doc.len_lines(), 3);

    // A bare CR is what a terminal sends for a line break inside a bracketed paste.
    {
        let paste = TextIntent::Paste(Tendril::from("a\rb\rc"));
        let mut doc = rope.clone();
        assert!(paste.to_transaction(&rope, &selection, insert).unwrap().apply(&mut doc));
        assert_eq!(doc.to_string(), "a\nb\nc");
    }

    // Typed input is a single grapheme at a time and is never reinterpreted.
    let typed = TextIntent::Insert(Tendril::from("a\r\nb"));
    let mut doc = rope.clone();
    assert!(typed.to_transaction(&rope, &selection, insert).unwrap().apply(&mut doc));
    assert_eq!(doc.to_string(), "a\r\nb");
}

#[test]
fn only_plain_insert_intents_opt_into_coalescing() {
    assert!(TextIntent::Insert(Tendril::from("a")).coalesces_with_history());
    assert!(TextIntent::Insert(Tendril::from("a")).is_typed_text());
    assert!(!TextIntent::Paste(Tendril::from("abc")).is_typed_text());
    assert!(!TextIntent::Enter.is_typed_text());
    assert!(!TextIntent::Backspace.is_typed_text());
    assert!(!TextIntent::Paste(Tendril::from("abc")).coalesces_with_history());
    assert!(!TextIntent::Enter.coalesces_with_history());
    assert!(!TextIntent::Tab.coalesces_with_history());
    assert!(!TextIntent::Backspace.coalesces_with_history());
    assert!(!TextIntent::Delete.coalesces_with_history());
}
