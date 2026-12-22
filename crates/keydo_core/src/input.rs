//! Input helpers for turning terminal events into edit operations.
//!
//! Goals:
//! - One path from `TerminalInput` → `TextIntent` → `Transaction` for any widget.
//! - Keep grapheme correctness by working on Rope + Selection (same model as the editor).
//! - Offer a lightweight owned text container (`TextState`) for widgets that just need a line of
//!   text.
//! - Avoid byte-index pitfalls for widget authors; they interact with intents and selections.

use std::sync::Arc;

use ropey::Rope;
use smallvec::SmallVec;

use crate::Tendril;
use crate::graphemes::next_grapheme_boundary;
use crate::graphemes::prev_grapheme_boundary;
use crate::indent::Indentation;
use crate::keymap::KeyChord;
use crate::line_ending::LineEnding;
use crate::line_ending::normalize_line_endings;
use crate::selection::Range;
use crate::selection::Selection;
use crate::term::KeyCode;
use crate::term::KeyModifiers;
use crate::term::TerminalInput;
use crate::transaction::Transaction;

/// How text goes into a buffer: its line ending for Enter, its indentation for Tab, and whether
/// typing replaces each selected range.
#[derive(Debug, Copy, Clone)]
#[non_exhaustive]
pub struct TextInsertConfig {
    /// Line ending to insert for Enter.
    pub line_ending: LineEnding,
    /// What Tab inserts one level of.
    pub indentation: Indentation,
    /// Typing replaces each selected range and a deletion deletes them, instead of at cursors.
    pub replace_selection: bool,
}

impl TextInsertConfig {
    /// Text that goes in at cursors.
    pub fn new(line_ending: LineEnding, indentation: Indentation) -> Self {
        Self { line_ending, indentation, replace_selection: false }
    }

    /// The same, replacing each selected range when `replace` is set.
    pub fn replacing_selection(mut self, replace: bool) -> Self {
        self.replace_selection = replace;
        self
    }
}

/// Apply a transaction and update the selection accordingly.
pub fn apply_transaction(doc: &mut ropey::Rope, selection: &mut Selection, txn: &Transaction) {
    let _ = txn.apply(doc);
    if let Some(new_selection) = txn.selection() {
        *selection = new_selection.clone();
    } else {
        *selection = selection.clone().map(txn.changes());
    }
}

/// Describes the user's high-level intent for text input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextIntent {
    Insert(Tendril),
    Paste(Tendril),
    Backspace,
    Delete,
    Enter,
    Tab,
}

impl TextIntent {
    /// Whether this intent should merge into the previous local typing edit.
    pub fn coalesces_with_history(&self) -> bool {
        matches!(self, Self::Insert(_))
    }

    /// Whether this is text the user typed, rather than a paste or an editing key.
    pub fn is_typed_text(&self) -> bool {
        matches!(self, Self::Insert(_))
    }

    /// Translate this intent into a document `Transaction`, or `None` if it would be a no-op.
    pub fn to_transaction(
        &self,
        doc: &Rope,
        selection: &Selection,
        insert: TextInsertConfig,
    ) -> Option<Transaction> {
        if insert.replace_selection {
            return Some(replace_ranges(doc, selection, self.text(&insert)));
        }
        match self {
            TextIntent::Insert(text) => Some(Transaction::insert(doc, selection, text.clone())),
            // Unlike `Insert`, this text came from outside the editor -- a terminal paste or the
            // system clipboard -- so its line endings are whatever its origin used.
            TextIntent::Paste(text) => {
                let text = normalize_line_endings(text, insert.line_ending);
                Some(Transaction::insert(doc, selection, Tendril::from(text.as_ref())))
            }
            TextIntent::Tab => {
                Some(Transaction::insert(doc, selection, Tendril::from(insert.indentation.unit())))
            }
            TextIntent::Enter => Some(Transaction::insert(
                doc,
                selection,
                Tendril::from(insert.line_ending.as_str()),
            )),
            TextIntent::Backspace => plan_backspace(doc, selection),
            TextIntent::Delete => plan_delete(doc, selection),
        }
    }

    /// The text this intent puts in; `None` for a deletion.
    fn text(&self, insert: &TextInsertConfig) -> Option<Tendril> {
        match self {
            TextIntent::Insert(text) => Some(text.clone()),
            TextIntent::Paste(text) => {
                Some(Tendril::from(normalize_line_endings(text, insert.line_ending).as_ref()))
            }
            TextIntent::Tab => Some(Tendril::from(insert.indentation.unit())),
            TextIntent::Enter => Some(Tendril::from(insert.line_ending.as_str())),
            TextIntent::Backspace | TextIntent::Delete => None,
        }
    }
}

/// Each range of `selection` replaced with `text`, or deleted, with a cursor after each.
fn replace_ranges(doc: &Rope, selection: &Selection, text: Option<Tendril>) -> Transaction {
    let inserted = text.as_ref().map_or(0, |text| text.chars().count());
    let mut shift: isize = 0;
    let mut cursors: SmallVec<[Range; 1]> = SmallVec::new();
    for range in selection.iter() {
        cursors.push(Range::point(range.from().saturating_add_signed(shift) + inserted));
        shift += inserted as isize - (range.to() - range.from()) as isize;
    }
    Transaction::change_by_selection(doc, selection, |range| {
        (range.from(), range.to(), text.clone())
    })
    .with_selection(Selection::new(cursors, selection.primary_index()))
}

#[derive(Clone)]
#[non_exhaustive]
pub struct TextInputConfig {
    /// Whether Tab should be translated into a text intent. Widgets like the
    /// command palette may want to reserve Tab for focus traversal.
    pub allow_tab: bool,
    /// Whether Enter should produce a newline intent. Some widgets are
    /// single-line and should ignore it.
    pub allow_enter: bool,
    /// Predicate to decide if a character is allowed. Defaults to accepting
    /// everything printable.
    pub allow_char: Arc<dyn Fn(char) -> bool + Send + Sync>,
}

impl TextInputConfig {
    /// One line of text: no Tab, no Enter.
    pub fn single_line() -> Self {
        Self { allow_tab: false, allow_enter: false, ..Self::default() }
    }
}

impl Default for TextInputConfig {
    fn default() -> Self {
        Self { allow_tab: true, allow_enter: true, allow_char: Arc::new(|_| true) }
    }
}

/// Maps terminal events into text intents.
#[derive(Clone, Default)]
pub struct TextInputMapper {
    pub config: TextInputConfig,
}

impl TextInputMapper {
    pub fn new(config: TextInputConfig) -> Self {
        Self { config }
    }

    pub fn map(&self, input: &TerminalInput) -> Option<TextIntent> {
        match input {
            TerminalInput::Key(key) => self.map_key(key),
            TerminalInput::Paste(data) => Some(TextIntent::Paste(Tendril::from(data.as_str()))),
            TerminalInput::Mouse(_) => None,
        }
    }

    fn map_key(&self, key: &KeyChord) -> Option<TextIntent> {
        // A typed character carries its own shift; Shift+Tab is not a tab.
        let modifiers = match key.code {
            KeyCode::Tab => key.modifiers,
            _ => key.modifiers - KeyModifiers::SHIFT,
        };
        if !modifiers.is_empty() {
            return None;
        }

        match key.code {
            KeyCode::Char(ch) if (self.config.allow_char)(ch) => {
                Some(TextIntent::Insert(Tendril::from(ch.to_string())))
            }
            KeyCode::Backspace => Some(TextIntent::Backspace),
            KeyCode::Delete => Some(TextIntent::Delete),
            KeyCode::Enter if self.config.allow_enter => Some(TextIntent::Enter),
            KeyCode::Tab if self.config.allow_tab => Some(TextIntent::Tab),
            _ => None,
        }
    }
}

/// Owned text + selection for lightweight widgets. Uses the same Rope/Selection
/// model as the editor so intent handling is consistent everywhere.
#[derive(Debug, Clone)]
pub struct TextState {
    pub rope: Rope,
    pub selection: Selection,
}

impl Default for TextState {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for TextState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.rope)
    }
}

impl std::str::FromStr for TextState {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let rope = Rope::from_str(s);
        let selection = Selection::point(rope.len_chars());
        Ok(Self { rope, selection })
    }
}

impl TextState {
    pub fn new() -> Self {
        Self { rope: Rope::new(), selection: Selection::point(0) }
    }

    /// Apply an intent; returns true if it changed the buffer or selection.
    pub fn apply_intent(
        &mut self,
        intent: &TextIntent,
        text_insert_config: TextInsertConfig,
    ) -> bool {
        let Some(txn) = intent.to_transaction(&self.rope, &self.selection, text_insert_config)
        else {
            return false;
        };
        apply_transaction(&mut self.rope, &mut self.selection, &txn);
        true
    }
}

fn plan_backspace(doc: &Rope, selection: &Selection) -> Option<Transaction> {
    let slice = doc.slice(..);
    let deletions = selection
        .iter()
        .filter_map(|range| {
            let cursor = range.cursor(slice);
            if cursor == 0 {
                return None;
            }
            let from = prev_grapheme_boundary(slice, cursor);
            Some((from, cursor))
        })
        .collect::<Vec<_>>();

    if deletions.is_empty() {
        return None;
    }

    Some(Transaction::delete(doc, deletions.into_iter()))
}

fn plan_delete(doc: &Rope, selection: &Selection) -> Option<Transaction> {
    let slice = doc.slice(..);
    let len_chars = slice.len_chars();
    let deletions = selection
        .iter()
        .filter_map(|range| {
            let cursor = range.cursor(slice);
            if cursor >= len_chars {
                return None;
            }
            let to = next_grapheme_boundary(slice, cursor);
            Some((cursor, to))
        })
        .collect::<Vec<_>>();

    if deletions.is_empty() {
        return None;
    }

    Some(Transaction::delete(doc, deletions.into_iter()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EditorConfig;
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
            indentation: crate::indent::Indentation::spaces(
                crate::indent::IndentWidth::new(3).expect("1 to 16"),
            ),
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
}
