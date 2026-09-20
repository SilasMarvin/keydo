//! Formatting a document with a server's own formatter.

use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::config::EditorConfig;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::indent::IndentStyle;
use keydo_core::plugin::PluginResult;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::LspPlugin;
use crate::apply::ApplyEdits;
use crate::apply::ApplyEditsArgs;
use crate::apply::Origin;
use crate::servers::RequestFailed;
use crate::wire::capabilities::Feature;
use crate::wire::position::TextEdit;

/// A server answered a formatting request.
pub(crate) struct FormattingResolved;

impl KeydoEvent for FormattingResolved {
    type Payload = ResolvedFormatting;
}

pub(crate) struct ResolvedFormatting {
    pub(crate) window_id: WindowId,
    pub(crate) origin: Origin,
    pub(crate) edits: Vec<TextEdit>,
}

/// The edits out of a `textDocument/formatting` answer.
pub(crate) fn edits_of(result: &Value) -> Vec<TextEdit> {
    Vec::deserialize(result).unwrap_or_default()
}

/// The `FormattingOptions` to ask with, out of the editor's own indent settings.
fn options_of(editor: &EditorConfig) -> Value {
    json!({
        "tabSize": editor.indent_width as u64,
        "insertSpaces": !matches!(editor.indent_style, IndentStyle::Tabs),
    })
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

impl LspPlugin {
    pub(crate) fn format(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else { return Ok(PluginActionOutcome::Done) };
        let Some(buffer_id) = ctx.current_window().and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let options = options_of(&ctx.config().editor);
        let origin = Origin { buffer_id, epoch: buffer_arc.read().history.mutation_epoch() };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };

        let uri = tracked.uri.clone();
        let dispatch = ctx.dispatch().clone();
        // One formatter only.
        let Some(attached) = tracked
            .servers
            .iter()
            .find(|attached| self.server_offers(attached, Feature::Formatting))
            .cloned()
        else {
            return Err(crate::nobody_offers(Feature::Formatting));
        };
        let params = json!({ "textDocument": { "uri": uri }, "options": options });
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request(
            &attached,
            id,
            Feature::Formatting.method(),
            params,
            Box::new(move |answer| match answer {
                Ok(result) => {
                    let edits = edits_of(&result);
                    if !edits.is_empty() {
                        dispatch.dispatch_event::<FormattingResolved>(ResolvedFormatting {
                            window_id,
                            origin,
                            edits,
                        });
                    }
                }
                Err(RequestFailed::Cancelled) => {}
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(PluginActionOutcome::Done)
    }

    /// Hands formatting edits to the window that asked for them.
    pub(crate) fn on_formatting_resolved(
        &mut self,
        resolved: &ResolvedFormatting,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let request = ActionRequest::typed_widget::<ApplyEdits, _>(ApplyEditsArgs {
            buffer_id: resolved.origin.buffer_id,
            base_epoch: resolved.origin.epoch,
            edits: serde_json::to_string(&resolved.edits)?,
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
    use crate::wire::position;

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
    fn a_server_that_declines_parses_to_no_edits() {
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

    #[test]
    fn a_tab_indented_editor_asks_the_server_for_tabs() {
        let editor =
            EditorConfig { indent_style: IndentStyle::Tabs, indent_width: 8, ..Default::default() };

        assert_eq!(options_of(&editor), json!({ "tabSize": 8, "insertSpaces": false }));
    }

    #[test]
    fn a_space_indented_editor_asks_the_server_for_spaces() {
        let editor = EditorConfig {
            indent_style: IndentStyle::Spaces(2),
            indent_width: 2,
            ..Default::default()
        };

        assert_eq!(options_of(&editor), json!({ "tabSize": 2, "insertSpaces": true }));
    }
}
