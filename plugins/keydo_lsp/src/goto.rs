//! Jumping to where something is defined.
//!
//! The shape every request/response feature uses. The action runs in a window and knows which
//! one; the answer arrives on the server's task, which knows no window at all. So the window
//! travels in the payload, is named explicitly when the answer comes back, and the jump is
//! simply dropped if that window has closed in the meantime.

use std::path::PathBuf;

use keydo_core::event::KeydoEvent;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde_json::Value;

use crate::position::Location;
use crate::position::Range;
use crate::position::approximate_column;
use crate::uri;

/// Where a server says something is defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub path: PathBuf,
    /// 1-based, because that is what the open-file action takes.
    pub line: usize,
    pub column: usize,
}

/// A server answered a goto request. Carries the window that asked, because the answer arrives
/// somewhere that has no window of its own.
pub(crate) struct DefinitionResolved;

impl KeydoEvent for DefinitionResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedDefinition;
}

pub(crate) struct ResolvedDefinition {
    pub window_id: WindowId,
    pub target: Target,
}

/// `LocationLink`, sent instead when the client asks for link support. We do not, but a server
/// may send it anyway, and the field that matters is in the same place.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocationLink {
    target_uri: String,
    target_selection_range: Range,
}

/// Every place an answer points at, in the order the server gave them.
///
/// The result is `Location | Location[] | LocationLink[] | null`, and an empty array means the
/// server looked and found nothing. `textDocument/references` answers in the same shape, which
/// is why this is not specific to definitions — and why goto can offer the same list when a
/// definition turns out to be several.
pub(crate) fn all_targets(result: &Value) -> Vec<Target> {
    if let Ok(location) = serde_json::from_value::<Location>(result.clone()) {
        return target_of(&location).into_iter().collect();
    }
    let Some(items) = result.as_array() else {
        return Vec::new();
    };
    items.iter().filter_map(one_of).collect()
}

/// One element of the array, read as either shape.
///
/// Per element rather than per array: the two shapes can be mixed in one answer, and an element
/// in neither — a URI with no range, a range with no end — then costs only itself. A list of
/// places to jump to is still useful when one of them was unreadable.
fn one_of(item: &Value) -> Option<Target> {
    if let Ok(location) = serde_json::from_value::<Location>(item.clone()) {
        return target_of(&location);
    }
    let link: LocationLink = serde_json::from_value(item.clone()).ok()?;
    Some(Target {
        path: uri::to_path(&link.target_uri)?,
        line: link.target_selection_range.start.line + 1,
        column: approximate_column(link.target_selection_range.start),
    })
}

fn target_of(location: &Location) -> Option<Target> {
    let start = location.range?.start;
    Some(Target {
        path: uri::to_path(&location.uri)?,
        line: start.line + 1,
        column: approximate_column(start),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn location(uri: &str, line: usize, character: usize) -> Value {
        json!({
            "uri": uri,
            "range": {
                "start": { "line": line, "character": character },
                "end": { "line": line, "character": character + 4 },
            }
        })
    }

    #[test]
    fn a_single_location_is_read() {
        let targets = all_targets(&location("file:///w/a.rs", 41, 8));
        let target = targets.first().expect("a target");

        assert_eq!(target.path, PathBuf::from("/w/a.rs"));
        assert_eq!((target.line, target.column), (42, 9), "the wire is 0-based, the action is 1");
    }

    /// A trait method or a macro has more than one definition, and references has many by
    /// nature. Keeping them all is what lets a picker offer them.
    #[test]
    fn every_location_is_kept_in_the_order_the_server_gave_them() {
        let many = json!([
            location("file:///w/a.rs", 0, 0),
            location("file:///w/b.rs", 7, 4),
            location("file:///w/c.rs", 2, 1),
        ]);

        let targets = all_targets(&many);

        assert_eq!(
            targets.iter().map(|target| (target.line, target.column)).collect::<Vec<_>>(),
            [(1, 1), (8, 5), (3, 2)]
        );
    }

    /// One unreadable entry does not cost the rest: a list of places to jump to is still
    /// useful when one of them was a URI we cannot open.
    #[test]
    fn an_unusable_location_is_dropped_rather_than_losing_the_others() {
        let mixed = json!([
            location("file:///w/a.rs", 0, 0),
            location("untitled:scratch", 1, 0),
            location("file:///w/c.rs", 2, 0),
        ]);

        let targets = all_targets(&mixed);

        assert_eq!(targets.len(), 2, "the two real files survived");
    }

    /// A malformed element is one row of many, not the whole answer. Reading the array as a
    /// `Vec` would lose the other two hundred and report "no definition found".
    #[test]
    fn a_malformed_element_is_dropped_rather_than_losing_the_others() {
        let mixed = json!([
            location("file:///w/a.rs", 0, 0),
            { "uri": "file:///w/b.rs" },
            { "uri": "file:///w/c.rs", "range": { "start": { "line": 1, "character": 0 } } },
            { "range": { "start": { "line": 1, "character": 0 },
                         "end": { "line": 1, "character": 1 } } },
            location("file:///w/d.rs", 2, 0),
        ]);

        let targets = all_targets(&mixed);

        assert_eq!(
            targets.iter().map(|target| target.path.clone()).collect::<Vec<_>>(),
            [PathBuf::from("/w/a.rs"), PathBuf::from("/w/d.rs")]
        );
    }

    /// Nothing stops a server mixing the two shapes, and reading the array as one or the other
    /// loses everything when it does.
    #[test]
    fn a_mixed_array_keeps_both_shapes() {
        let mixed = json!([
            location("file:///w/a.rs", 0, 0),
            {
                "targetUri": "file:///w/b.rs",
                "targetSelectionRange": {
                    "start": { "line": 3, "character": 2 },
                    "end": { "line": 3, "character": 6 },
                },
            },
        ]);

        let targets = all_targets(&mixed);

        assert_eq!(
            targets.iter().map(|target| (target.path.clone(), target.line)).collect::<Vec<_>>(),
            [(PathBuf::from("/w/a.rs"), 1), (PathBuf::from("/w/b.rs"), 4)]
        );
    }

    #[test]
    fn every_location_link_is_kept_too() {
        let links = json!([
            {
                "targetUri": "file:///w/a.rs",
                "targetSelectionRange": {
                    "start": { "line": 3, "character": 2 },
                    "end": { "line": 3, "character": 6 },
                },
            },
            {
                "targetUri": "file:///w/b.rs",
                "targetSelectionRange": {
                    "start": { "line": 9, "character": 0 },
                    "end": { "line": 9, "character": 4 },
                },
            },
        ]);

        assert_eq!(all_targets(&links).len(), 2);
    }

    /// Servers may answer with links even when link support was not asked for.
    #[test]
    fn a_location_link_is_read_from_its_selection_range() {
        let result = json!([{
            "targetUri": "file:///w/c.rs",
            "targetRange": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 9, "character": 0 },
            },
            "targetSelectionRange": {
                "start": { "line": 3, "character": 7 },
                "end": { "line": 3, "character": 12 },
            },
        }]);

        let targets = all_targets(&result);
        let target = targets.first().expect("a target");

        assert_eq!(target.path, PathBuf::from("/w/c.rs"));
        assert_eq!((target.line, target.column), (4, 8), "the selection range, not the whole item");
    }

    /// A server that looked and found nothing is not an error, and must not be read as one.
    #[test]
    fn nothing_found_is_no_targets() {
        assert!(all_targets(&Value::Null).is_empty());
        assert!(all_targets(&json!([])).is_empty());
    }

    #[test]
    fn a_definition_outside_the_filesystem_is_ignored() {
        let result = location("untitled:Untitled-1", 0, 0);

        assert!(all_targets(&result).is_empty());
    }
}

/// The action. Its handler is a method on the plugin, because it needs the running servers
/// and what each of them said it can do.
pub struct GotoDefinition;

impl keydo_core::action::KeydoAction for GotoDefinition {
    const ID: &'static str = "keydo_lsp.goto_definition";
    const TITLE: &'static str = "Goto Definition";
    const DESCRIPTION: &'static str = "Jump to where the symbol under the cursor is defined.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = keydo_core::action::PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(GotoDefinition, crate::LspPlugin::goto_definition);
