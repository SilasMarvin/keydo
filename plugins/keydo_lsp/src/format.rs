//! Formatting a document with a server's own formatter.
//!
//! The answer is a `TextEdit[]`, applied like any other server edit.

use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::event::Global;
use keydo_core::event::KeydoEvent;
use keydo_core::indent::IndentStyle;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::LspPlugin;
use crate::apply::ApplyEdits;
use crate::apply::ApplyEditsArgs;
use crate::apply::Origin;
use crate::apply::TextEdit;
use crate::servers::RequestFailed;
use crate::wire::capabilities::Feature;

/// A server answered a formatting request.
pub(crate) struct FormattingResolved;

impl KeydoEvent for FormattingResolved {
    type Scope = Global;
    type Payload = ResolvedFormatting;
}

pub(crate) struct ResolvedFormatting {
    pub(crate) window_id: WindowId,
    /// The buffer that asked, and the epoch the edits describe. Dropped if it has moved on.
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

impl LspPlugin {
    /// Asks the server to reformat this document.
    pub(crate) fn format(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.window_id() else { return Ok(PluginActionOutcome::Done) };
        let Some(buffer_id) = ctx.current_window().and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let editor_config = &ctx.config().editor;
        let indent_width = editor_config.indent_width as u64;
        let insert_spaces = !matches!(editor_config.indent_style, IndentStyle::Tabs);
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
            .find(|attached| self.offers(attached, Feature::Formatting))
            .cloned()
        else {
            return Err(anyhow::anyhow!(
                "No language server here offers {}",
                Feature::Formatting.label()
            ));
        };
        let params = json!({
            "textDocument": { "uri": uri },
            "options": { "tabSize": indent_width, "insertSpaces": insert_spaces },
        });
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request(
            &attached,
            id,
            "textDocument/formatting",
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
