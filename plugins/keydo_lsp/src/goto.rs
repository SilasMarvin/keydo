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

use crate::position::Position;
use crate::uri;

/// Where a server says something is defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    /// 1-based, because that is what the open-file action takes.
    pub line: usize,
    pub column: usize,
}

/// A server answered a goto request. Carries the window that asked, because the answer arrives
/// somewhere that has no window of its own.
pub struct DefinitionResolved;

impl KeydoEvent for DefinitionResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedDefinition;
}

pub struct ResolvedDefinition {
    pub window_id: WindowId,
    pub target: Target,
}

/// `Location`, as sent for a plain definition result.
#[derive(Debug, Deserialize)]
struct Location {
    uri: String,
    range: crate::position::Range,
}

/// `LocationLink`, sent instead when the client asks for link support. We do not, but a server
/// may send it anyway, and the field that matters is in the same place.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocationLink {
    target_uri: String,
    target_selection_range: crate::position::Range,
}

/// The first place a `textDocument/definition` answer points at.
///
/// The result is `Location | Location[] | LocationLink[] | null`, and an empty array means the
/// server looked and found nothing. Taking the first of several is what an editor without a
/// picker can do with them; when there is a picker to show, this is where it would go.
pub fn first_target(result: &Value) -> Option<Target> {
    let single = |location: Location| {
        Some(Target {
            path: uri::to_path(&location.uri)?,
            line: location.range.start.line + 1,
            column: column_of(location.range.start),
        })
    };
    if let Ok(location) = serde_json::from_value::<Location>(result.clone()) {
        return single(location);
    }
    if let Ok(locations) = serde_json::from_value::<Vec<Location>>(result.clone()) {
        return locations.into_iter().next().and_then(single);
    }
    let links = serde_json::from_value::<Vec<LocationLink>>(result.clone()).ok()?;
    let link = links.into_iter().next()?;
    Some(Target {
        path: uri::to_path(&link.target_uri)?,
        line: link.target_selection_range.start.line + 1,
        column: column_of(link.target_selection_range.start),
    })
}

/// A column for the open-file action, which is 1-based and counts characters.
///
/// The server's column is in UTF-16 units and cannot be converted without the target file's
/// text, which is not open yet. They agree for ASCII, which is where definitions overwhelmingly
/// land; a wrong column on a line with an emoji before the definition puts the cursor a column
/// or two off, on the right line.
fn column_of(position: Position) -> usize {
    position.character + 1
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
        let target = first_target(&location("file:///w/a.rs", 41, 8)).expect("a target");

        assert_eq!(target.path, PathBuf::from("/w/a.rs"));
        assert_eq!((target.line, target.column), (42, 9), "the wire is 0-based, the action is 1");
    }

    #[test]
    fn the_first_of_several_locations_is_taken() {
        let result = json!([location("file:///w/a.rs", 1, 0), location("file:///w/b.rs", 2, 0)]);

        let target = first_target(&result).expect("a target");

        assert_eq!(target.path, PathBuf::from("/w/a.rs"));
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

        let target = first_target(&result).expect("a target");

        assert_eq!(target.path, PathBuf::from("/w/c.rs"));
        assert_eq!((target.line, target.column), (4, 8), "the selection range, not the whole item");
    }

    /// A server that looked and found nothing is not an error, and must not be read as one.
    #[test]
    fn nothing_found_is_not_a_target() {
        assert_eq!(first_target(&Value::Null), None);
        assert_eq!(first_target(&json!([])), None);
    }

    #[test]
    fn a_definition_outside_the_filesystem_is_ignored() {
        let result = location("untitled:Untitled-1", 0, 0);

        assert_eq!(first_target(&result), None);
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
