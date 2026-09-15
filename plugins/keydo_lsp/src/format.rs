//! Formatting a document with a server's own formatter.
//!
//! The answer is a `TextEdit[]`, applied like any other server edit (see [`crate::apply`]).
//! What is particular to formatting is that the whole document is the subject, so a server is
//! free to answer with a single edit covering all of it.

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
    /// The buffer that asked, and the epoch the edits describe. They are dropped if it has
    /// moved on since: they are coordinates into text that no longer exists.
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
