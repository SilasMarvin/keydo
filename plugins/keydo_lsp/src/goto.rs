//! Jumping to where something is defined.

use std::path::PathBuf;

use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::LspPlugin;
use crate::references::ReferencesResolved;
use crate::references::ResolvedReferences;
use crate::wire::capabilities::Feature;
use crate::wire::position::Location;
use crate::wire::position::Range;
use crate::wire::position::approximate_column;
use crate::wire::uri;

/// Where a server says something is defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub path: PathBuf,
    /// 1-based.
    pub line: usize,
    pub column: usize,
}

/// A server answered a goto request.
pub(crate) struct DefinitionResolved;

impl KeydoEvent for DefinitionResolved {
    type Payload = ResolvedDefinition;
}

pub(crate) struct ResolvedDefinition {
    pub window_id: WindowId,
    pub target: Target,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocationLink {
    target_uri: String,
    target_selection_range: Range,
}

/// Every place an answer points at, in the order the server gave them.
pub(crate) fn all_targets(result: &Value) -> Vec<Target> {
    if let Ok(location) = Location::deserialize(result) {
        return target_of(&location).into_iter().collect();
    }
    let Some(items) = result.as_array() else {
        return Vec::new();
    };
    items.iter().filter_map(one_of).collect()
}

/// One element of the array, read as either shape.
fn one_of(item: &Value) -> Option<Target> {
    if let Ok(location) = Location::deserialize(item) {
        return target_of(&location);
    }
    let link = LocationLink::deserialize(item).ok()?;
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

pub struct GotoDefinition;

impl KeydoAction for GotoDefinition {
    const ID: &'static str = "keydo_lsp.goto_definition";
    const TITLE: &'static str = "Goto Definition";
    const DESCRIPTION: &'static str = "Jump to where the symbol under the cursor is defined.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(GotoDefinition, crate::LspPlugin::goto_definition);

/// A list of places waiting to be chosen from.
pub(crate) struct ParkedLocations {
    pub title: String,
    pub targets: Vec<Target>,
}

impl LspPlugin {
    /// Asks every attached server that offers it where the symbol under the cursor is defined.
    pub(crate) fn goto_definition(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.window_id() else { return Ok(PluginActionOutcome::Done) };
        let Some(buffer_id) = ctx.current_window().and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let params = json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
        });
        let dispatch = ctx.dispatch().clone();
        self.ask(ctx, buffer_id, Feature::Definition, "textDocument/definition", params, |_| {
            let dispatch = dispatch.clone();
            Box::new(move |result| {
                let mut targets = all_targets(&result);
                match targets.len() {
                    0 => dispatch.dispatch_event::<UserNotification>(Notification::error(
                        "No definition found",
                    )),
                    1 => dispatch.dispatch_event::<DefinitionResolved>(ResolvedDefinition {
                        window_id,
                        target: targets.remove(0),
                    }),
                    _ => dispatch.dispatch_event::<ReferencesResolved>(ResolvedReferences {
                        window_id,
                        title: "Definitions".into(),
                        targets,
                    }),
                }
            })
        })
    }

    /// Opens what a server pointed at, in the window that asked.
    pub(crate) fn on_definition_resolved(
        &mut self,
        resolved: &ResolvedDefinition,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        // Opening a path that is not there makes an empty buffer and takes the one it replaces
        // with it, unsaved edits included.
        if !resolved.target.path.is_file() {
            let path = resolved.target.path.display();
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(format!(
                "{path} is not a file on disk"
            )));
            return Ok(());
        }
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: resolved.target.path.clone(),
            position: Some(FilePosition {
                line: resolved.target.line,
                column: Some(resolved.target.column),
            }),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }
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
