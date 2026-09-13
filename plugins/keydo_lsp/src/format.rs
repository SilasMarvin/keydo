//! Formatting a document with a server's own formatter.
//!
//! A `TextEdit[]` is a set of replacements over the document *as the server last saw it*, all
//! stated in the original coordinates rather than applied in sequence. So they are converted
//! together against one rope, and refused outright if the buffer has changed since the request
//! went out — half of a formatting run is worse than none of it.

use keydo_core::Tendril;
use keydo_core::event::KeydoEvent;
// The derive expands to `clap::` paths, so the crate has to be nameable here.
use keydo_core::plugin::deps::clap;
use keydo_core::window::WindowId;
use ropey::RopeSlice;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::position;

/// One replacement, in the server's coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEdit {
    pub range: position::Range,
    #[serde(rename = "newText")]
    pub new_text: String,
}

/// A server answered a formatting request.
pub struct FormattingResolved;

impl KeydoEvent for FormattingResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedFormatting;
}

pub struct ResolvedFormatting {
    pub window_id: WindowId,
    /// The document version the edits were computed against. They are refused if the buffer
    /// has moved on: these are coordinates into text that no longer exists.
    pub base_epoch: u64,
    pub edits: Vec<TextEdit>,
}

/// The edits out of a `textDocument/formatting` answer. `null` means the server declined.
pub fn edits_of(result: &Value) -> Vec<TextEdit> {
    serde_json::from_value(result.clone()).unwrap_or_default()
}

/// Turns server edits into char-range changes against `text`, in ascending order.
///
/// `None` if any edit names a position the text does not have, because a formatting run that
/// applies some of its edits and skips others leaves the file worse than it found it.
pub fn changes(
    text: RopeSlice,
    edits: &[TextEdit],
) -> Option<Vec<(usize, usize, Option<Tendril>)>> {
    let mut changes: Vec<(usize, usize, Option<Tendril>)> = Vec::with_capacity(edits.len());
    for edit in edits {
        let range = position::range_to_chars(text, edit.range)?;
        let replacement =
            (!edit.new_text.is_empty()).then(|| Tendril::from(edit.new_text.as_str()));
        changes.push((range.start, range.end, replacement));
    }
    // The protocol says edits never overlap but does not say they arrive sorted, and a
    // changeset has to be built in document order.
    changes.sort_by_key(|(start, end, _)| (*start, *end));
    if changes.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        tracing::warn!("refusing overlapping formatting edits");
        return None;
    }
    Some(changes)
}

#[cfg(test)]
mod tests {
    use ropey::Rope;
    use serde_json::json;

    use super::*;

    fn edit(line: usize, from: usize, to: usize, text: &str) -> TextEdit {
        TextEdit {
            range: position::Range {
                start: position::Position { line, character: from },
                end: position::Position { line, character: to },
            },
            new_text: text.to_string(),
        }
    }

    #[test]
    fn edits_become_char_ranges_in_document_order() {
        let rope = Rope::from_str("fn  a() {}\nfn  b() {}\n");
        let out_of_order = vec![edit(1, 2, 4, " "), edit(0, 2, 4, " ")];

        let changes = changes(rope.slice(..), &out_of_order).expect("convertible");

        assert_eq!(changes.len(), 2);
        assert!(changes[0].0 < changes[1].0, "sorted by position, not by arrival");
        assert_eq!(changes[0], (2, 4, Some(Tendril::from(" "))));
    }

    #[test]
    fn an_empty_replacement_is_a_deletion() {
        let rope = Rope::from_str("a  b\n");

        let changes = changes(rope.slice(..), &[edit(0, 1, 3, "")]).expect("convertible");

        assert_eq!(changes[0], (1, 3, None));
    }

    /// Half a formatting run leaves the file worse than not running it.
    #[test]
    fn one_unusable_edit_refuses_the_whole_set() {
        let rope = Rope::from_str("one line\n");

        let mixed = vec![edit(0, 0, 3, "ONE"), edit(99, 0, 1, "?")];

        assert_eq!(changes(rope.slice(..), &mixed), None);
    }

    #[test]
    fn overlapping_edits_are_refused() {
        let rope = Rope::from_str("abcdef\n");

        let overlapping = vec![edit(0, 0, 4, "x"), edit(0, 2, 6, "y")];

        assert_eq!(changes(rope.slice(..), &overlapping), None);
    }

    #[test]
    fn a_server_that_declines_sends_nothing_to_apply() {
        assert!(edits_of(&Value::Null).is_empty());
        assert!(edits_of(&json!([])).is_empty());
    }

    #[test]
    fn edits_are_read_from_the_wire_shape() {
        let result = json!([{
            "range": {
                "start": { "line": 0, "character": 2 },
                "end": { "line": 0, "character": 4 },
            },
            "newText": " ",
        }]);

        assert_eq!(edits_of(&result), vec![edit(0, 2, 4, " ")]);
    }
}

/// Asks the server to format, and applies what comes back.
pub struct Format;

impl keydo_core::action::KeydoAction for Format {
    const ID: &'static str = "keydo_lsp.format";
    const TITLE: &'static str = "Format Document";
    const DESCRIPTION: &'static str = "Reformat this document with the language server.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = keydo_core::action::PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(Format, crate::LspPlugin::format);

/// Internal: applies edits in the window that asked, against the editor there.
pub struct ApplyFormatting;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub struct ApplyFormattingArgs {
    /// The document version the edits describe. Anything else and they are dropped.
    pub base_epoch: u64,
    /// JSON, because action params travel as a command line and a `TextEdit[]` has no sensible
    /// flag spelling.
    pub edits: String,
}

impl keydo_core::action::KeydoAction for ApplyFormatting {
    const ID: &'static str = "keydo_lsp.apply_formatting";
    const TITLE: &'static str = "Apply Formatting";
    const DESCRIPTION: &'static str = "Apply formatting edits to the focused editor.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = keydo_core::action::ParsedActionParams<ApplyFormattingArgs>;
    type Target = keydo_core::action::WidgetTarget<keydo_core::tui::widget::editor::Editor>;
}

keydo_core::register_widget_action_in!(ApplyFormatting, *, apply_formatting);

fn apply_formatting(
    editor: &mut keydo_core::tui::widget::editor::Editor,
    _widget_id: keydo_core::tui::widget::WidgetId,
    payload: &keydo_core::action::ParsedActionParams<ApplyFormattingArgs>,
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> keydo_core::action::WidgetActionResult<keydo_core::tui::widget::editor::Editor> {
    let edits: Vec<TextEdit> = serde_json::from_str(&payload.params.edits).unwrap_or_default();
    if edits.is_empty() {
        return Ok(keydo_core::action::WidgetActionOutcome::Done);
    }
    // Built under a read lock and applied after it drops: `apply_change` takes a write lock.
    let txn = {
        let guard = editor.document.buffer.read();
        if guard.history.mutation_epoch() != payload.params.base_epoch {
            tracing::debug!("dropping formatting: the buffer moved on while the server worked");
            return Ok(keydo_core::action::WidgetActionOutcome::Done);
        }
        let Some(changes) = changes(guard.rope.slice(..), &edits) else {
            return Ok(keydo_core::action::WidgetActionOutcome::Done);
        };
        keydo_core::transaction::Transaction::change(&guard.rope, changes.into_iter())
    };
    editor.apply_change(txn, false, ctx.runtime());
    Ok(keydo_core::action::WidgetActionOutcome::Done)
}
