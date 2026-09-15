//! Formatting a document with a server's own formatter.
//!
//! What comes back is a `TextEdit[]` like any other, and it goes into the buffer the same way
//! every server edit does — see [`crate::apply`]. What is particular to formatting is that the
//! whole document is the subject, so a server is free to answer with one edit covering all of
//! it, and that the request is worth sending only for the buffer the user is looking at.

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginTarget;
use keydo_core::event::Global;
use keydo_core::event::KeydoEvent;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde_json::Value;

use crate::apply::Origin;
use crate::apply::TextEdit;

/// A server answered a formatting request.
pub(crate) struct FormattingResolved;

impl KeydoEvent for FormattingResolved {
    type Scope = Global;
    type Payload = ResolvedFormatting;
}

pub(crate) struct ResolvedFormatting {
    pub(crate) window_id: WindowId,
    /// The buffer that asked, and the version of it the edits describe. They are refused if it
    /// has moved on: these are coordinates into text that no longer exists.
    pub(crate) origin: Origin,
    pub(crate) edits: Vec<TextEdit>,
}

/// The edits out of a `textDocument/formatting` answer. `null` means the server declined.
pub(crate) fn edits_of(result: &Value) -> Vec<TextEdit> {
    Vec::deserialize(result).unwrap_or_default()
}

/// Asks the server to format, and applies what comes back.
pub struct Format;

impl KeydoAction for Format {
    const ID: &'static str = "keydo_lsp.format";
    const TITLE: &'static str = "Format Document";
    const DESCRIPTION: &'static str = "Reformat this document with the language server.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(Format, crate::LspPlugin::format);

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::position;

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
