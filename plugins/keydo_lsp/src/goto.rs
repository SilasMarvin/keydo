//! Jumping to where a symbol is defined, declared or implemented, or to its type.

use std::collections::HashSet;
use std::path::PathBuf;

use gen_lsp_types::DeclarationParams;
use gen_lsp_types::DeclarationRequest;
use gen_lsp_types::DefinitionParams;
use gen_lsp_types::DefinitionRequest;
use gen_lsp_types::ImplementationParams;
use gen_lsp_types::ImplementationRequest;
use gen_lsp_types::Location;
use gen_lsp_types::LocationLink;
use gen_lsp_types::PartialResultParams;
use gen_lsp_types::TextDocumentPositionParams;
use gen_lsp_types::TypeDefinitionParams;
use gen_lsp_types::TypeDefinitionRequest;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::event::Event;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use serde::Deserialize;
use serde_json::Value;

use crate::Gathered;
use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::wire::capabilities::Feature;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::decode;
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

/// Every server asked has answered a goto request.
pub(crate) struct GotoResolved;

impl Event for GotoResolved {
    type Payload = ResolvedGoto;
    type Scope = InWindow;
}

pub(crate) struct ResolvedGoto {
    feature: Feature,
    names: PlaceNames,
    gathered: Gathered<Vec<Target>>,
}

/// What a goto request finds, as the user is told of it.
#[derive(Clone, Copy)]
pub(crate) struct PlaceNames {
    none_found: &'static str,
    /// Titles the picker of several.
    title: &'static str,
}

/// A request for the places something about the symbol under the cursor is.
pub(crate) trait PlaceRequest: FeatureRequest {
    const NAMES: PlaceNames;

    fn params(at: TextDocumentPositionParams) -> Self::Params;
}

macro_rules! place_requests {
    ($($request:ty, $params:ident, $none_found:literal, $title:literal;)+) => {
        /// The goto features. A window has at most one of them outstanding.
        const PLACE_FEATURES: &[Feature] = &[$(<$request>::FEATURE),+];

        $(impl PlaceRequest for $request {
            const NAMES: PlaceNames = PlaceNames { none_found: $none_found, title: $title };

            fn params(at: TextDocumentPositionParams) -> $params {
                $params {
                    text_document_position_params: at,
                    work_done_progress_params: WorkDoneProgressParams::default(),
                    partial_result_params: PartialResultParams::default(),
                }
            }
        })+
    };
}

place_requests! {
    DefinitionRequest, DefinitionParams, "No definition found", "Definitions";
    DeclarationRequest, DeclarationParams, "No declaration found", "Declarations";
    TypeDefinitionRequest, TypeDefinitionParams, "No type definition found", "Type Definitions";
    ImplementationRequest, ImplementationParams, "No implementation found", "Implementations";
}

/// One place a location answer points at, in either shape it may take.
#[derive(Deserialize)]
#[serde(untagged)]
enum Place {
    Location(Location),
    Link(LocationLink),
}

/// Every place an answer points at, in the order the server gave them.
pub(crate) fn all_targets(result: Value) -> Vec<Target> {
    let places: Vec<Place> = match result {
        items @ Value::Array(_) => decode::items(items).unwrap_or_default(),
        place => decode::read(place).into_iter().collect(),
    };
    places.iter().filter_map(target_of).collect()
}

/// Every server's targets in turn, less any on a line an earlier server already named: two
/// servers can place the same definition at different columns.
fn merged(answers: &[(ServerKey, Vec<Target>)]) -> Vec<Target> {
    let mut named_earlier = HashSet::new();
    let mut merged = Vec::new();
    for (_, targets) in answers {
        let new =
            targets.iter().filter(|target| !named_earlier.contains(&(&target.path, target.line)));
        merged.extend(new.cloned());
        named_earlier.extend(targets.iter().map(|target| (&target.path, target.line)));
    }
    merged
}

fn target_of(place: &Place) -> Option<Target> {
    let (uri, start) = match place {
        Place::Location(location) => (&location.uri, location.range.start),
        Place::Link(link) => (&link.target_uri, link.target_selection_range.start),
    };
    Some(Target {
        path: uri::to_path(&uri.0)?,
        line: start.line as usize + 1,
        column: approximate_column(start),
    })
}

pub struct GotoDefinition;

impl Action for GotoDefinition {
    const ID: &'static str = "keydo_lsp.goto_definition";
    const TITLE: &'static str = "Go to Definition";
    const DESCRIPTION: &'static str = "Jump to where the symbol under the cursor is defined.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(GotoDefinition, crate::LspPlugin::goto::<DefinitionRequest>);

pub struct GotoDeclaration;

impl Action for GotoDeclaration {
    const ID: &'static str = "keydo_lsp.goto_declaration";
    const TITLE: &'static str = "Go to Declaration";
    const DESCRIPTION: &'static str = "Jump to where the symbol under the cursor is declared.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(GotoDeclaration, crate::LspPlugin::goto::<DeclarationRequest>);

pub struct GotoTypeDefinition;

impl Action for GotoTypeDefinition {
    const ID: &'static str = "keydo_lsp.goto_type_definition";
    const TITLE: &'static str = "Go to Type Definition";
    const DESCRIPTION: &'static str =
        "Jump to where the type of the symbol under the cursor is defined.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(GotoTypeDefinition, crate::LspPlugin::goto::<TypeDefinitionRequest>);

pub struct GotoImplementation;

impl Action for GotoImplementation {
    const ID: &'static str = "keydo_lsp.goto_implementation";
    const TITLE: &'static str = "Go to Implementation";
    const DESCRIPTION: &'static str = "Jump to where the symbol under the cursor is implemented.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(GotoImplementation, crate::LspPlugin::goto::<ImplementationRequest>);

/// A list of places waiting to be chosen from.
pub(crate) struct ParkedLocations {
    pub title: String,
    pub targets: Vec<Target>,
}

impl LspPlugin {
    /// Asks `R` about the symbol under the cursor of every attached server that offers it.
    pub(crate) fn goto<R: PlaceRequest>(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        // Even when there turns out to be nothing to ask, the last question's answer is not wanted.
        for &feature in PLACE_FEATURES {
            self.supersede(feature, window_id);
        }
        let Some(buffer_id) = ctx.active_buffer_id() else {
            return Ok(());
        };
        let Some(at) = self.selected(buffer_id, ctx.read_only()) else {
            return Ok(());
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            self.say_unwatched(buffer_id, ctx.dispatch());
            return Ok(());
        };
        let params = R::params(tracked.at(at.position));
        let dispatch = ctx.dispatch().clone();
        self.ask_all::<R, _>(
            window_id,
            buffer_id,
            params,
            |_, result| all_targets(result),
            move |gathered| {
                dispatch.dispatch_event_in::<GotoResolved>(
                    window_id,
                    ResolvedGoto { feature: R::FEATURE, names: R::NAMES, gathered },
                );
            },
        )
    }

    /// Jumps to the one place the servers named, or offers the several, in the window that asked.
    pub(crate) fn on_goto_resolved(
        &mut self,
        resolved: &ResolvedGoto,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let ResolvedGoto { feature, names, gathered } = resolved;
        if !self.take_gathered(*feature, ctx.window_id(), gathered.id) {
            return Ok(());
        }
        gathered.log_failures();
        let mut targets = merged(&gathered.answers);
        match targets.len() {
            0 => {
                if let Some(notification) = gathered.why_empty(names.none_found) {
                    ctx.dispatch().dispatch_event::<UserNotification>(notification);
                }
                Ok(())
            }
            1 => jump(&targets.remove(0), ctx),
            _ => self.offer_locations(names.title.into(), targets, ctx),
        }
    }
}

/// Opens `target` in this window.
fn jump(target: &Target, ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
    // Opening a path that is not there makes an empty buffer and takes the one it replaces
    // with it, unsaved edits included.
    if !target.path.is_file() {
        let path = target.path.display();
        ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(format!(
            "{path} is not a file on disk"
        )));
        return Ok(());
    }
    ctx.dispatch_action_here::<OpenFile>(OpenFileArgs {
        path: target.path.clone(),
        position: Some(FilePosition { line: target.line, column: Some(target.column) }),
    });
    Ok(())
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
        let targets = all_targets(location("file:///w/a.rs", 41, 8));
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

        let targets = all_targets(many);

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

        let targets = all_targets(mixed);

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

        let targets = all_targets(mixed);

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
                "targetRange": {
                    "start": { "line": 3, "character": 0 },
                    "end": { "line": 5, "character": 1 },
                },
                "targetSelectionRange": {
                    "start": { "line": 3, "character": 2 },
                    "end": { "line": 3, "character": 6 },
                },
            },
        ]);

        let targets = all_targets(mixed);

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
                "targetRange": {
                    "start": { "line": 3, "character": 0 },
                    "end": { "line": 5, "character": 1 },
                },
                "targetSelectionRange": {
                    "start": { "line": 3, "character": 2 },
                    "end": { "line": 3, "character": 6 },
                },
            },
            {
                "targetUri": "file:///w/b.rs",
                "targetRange": {
                    "start": { "line": 9, "character": 0 },
                    "end": { "line": 9, "character": 4 },
                },
                "targetSelectionRange": {
                    "start": { "line": 9, "character": 0 },
                    "end": { "line": 9, "character": 4 },
                },
            },
        ]);

        assert_eq!(all_targets(links).len(), 2);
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

        let targets = all_targets(result);
        let target = targets.first().expect("a target");

        assert_eq!(target.path, PathBuf::from("/w/c.rs"));
        assert_eq!((target.line, target.column), (4, 8), "the selection range, not the whole item");
    }

    fn target(path: &str, line: usize, column: usize) -> Target {
        Target { path: PathBuf::from(path), line, column }
    }

    fn server(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    #[test]
    fn the_same_line_from_two_servers_is_one_place_to_jump_to() {
        let answers = [
            (server("pyright"), vec![target("/w/a.py", 3, 5)]),
            (server("ruff"), vec![target("/w/a.py", 3, 1)]),
        ];

        assert_eq!(merged(&answers), [target("/w/a.py", 3, 5)], "the first server's column");
    }

    #[test]
    fn one_server_s_two_places_on_one_line_are_both_offered() {
        let answers = [
            (server("pyright"), vec![target("/w/a.py", 3, 5), target("/w/a.py", 3, 20)]),
            (server("ruff"), vec![target("/w/a.py", 3, 1)]),
        ];

        assert_eq!(
            merged(&answers),
            [target("/w/a.py", 3, 5), target("/w/a.py", 3, 20)],
            "a picker of both, and nothing from the second server"
        );
    }

    #[test]
    fn two_different_places_from_two_servers_are_both_offered() {
        let answers = [
            (server("pyright"), vec![target("/w/a.py", 3, 5)]),
            (server("ruff"), vec![target("/w/b.py", 3, 5)]),
        ];

        assert_eq!(merged(&answers), [target("/w/a.py", 3, 5), target("/w/b.py", 3, 5)]);
    }

    #[test]
    fn nothing_found_is_no_targets() {
        assert!(all_targets(Value::Null).is_empty());
        assert!(all_targets(json!([])).is_empty());
    }
}
