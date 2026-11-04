//! Formatting a document with a server's own formatter.

use gen_lsp_types::DocumentFormattingParams;
use gen_lsp_types::DocumentFormattingRequest;
use gen_lsp_types::FormattingOptions;
use gen_lsp_types::TextEdit;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::config::EditorConfig;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
use keydo_core::indent::IndentStyle;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde_json::Value;

use crate::LspPlugin;
use crate::apply::ApplyEdits;
use crate::apply::ApplyEditsArgs;
use crate::apply::Origin;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::workspace::Unusable;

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

/// The edits out of a `textDocument/formatting` answer, `null` being none to make. One that
/// does not read refuses them all, rather than formatting in part.
pub(crate) fn edits_of(result: Value) -> Result<Vec<TextEdit>, Unusable> {
    serde_json::from_value::<Option<Vec<TextEdit>>>(result).map(Option::unwrap_or_default).map_err(
        |err| {
            tracing::warn!("unreadable formatting answer: {err}");
            Unusable::Unreadable("a formatting answer keydo could not read")
        },
    )
}

/// Sends a formatting answer on to the window that asked, or tells the user why it cannot be.
fn deliver(dispatch: &DispatchBus, window_id: WindowId, origin: Origin, result: Value) {
    match edits_of(result) {
        Ok(edits) if edits.is_empty() => {}
        Ok(edits) => {
            dispatch.dispatch_event::<FormattingResolved>(ResolvedFormatting {
                window_id,
                origin,
                edits,
            });
        }
        Err(unusable) => {
            dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                "Formatting failed: {unusable}"
            )));
        }
    }
}

/// The `FormattingOptions` to ask with, out of the editor's own indent settings.
fn options_of(editor: &EditorConfig) -> FormattingOptions {
    FormattingOptions {
        tab_size: u32::from(editor.indent_width),
        insert_spaces: !matches!(editor.indent_style, IndentStyle::Tabs),
        ..FormattingOptions::default()
    }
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

        let text_document = tracked.document();
        let dispatch = ctx.dispatch().clone();
        // One formatter only.
        let Some(attached) = tracked
            .servers
            .iter()
            .find(|attached| self.server_offers(attached, DocumentFormattingRequest::FEATURE))
            .cloned()
        else {
            return Err(crate::nobody_offers(DocumentFormattingRequest::FEATURE));
        };
        let params = DocumentFormattingParams {
            text_document,
            options,
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request::<DocumentFormattingRequest>(
            &attached,
            id,
            &params,
            Box::new(move |answer| match answer {
                Ok(result) => deliver(&dispatch, window_id, origin, result),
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
            snippet: false,
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;

    use gen_lsp_types::Position;
    use gen_lsp_types::Range;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use serde_json::json;

    use super::*;

    fn edit(line: u32, from: u32, to: u32, text: &str) -> TextEdit {
        TextEdit {
            range: Range {
                start: Position { line, character: from },
                end: Position { line, character: to },
            },
            new_text: text.to_string(),
        }
    }

    /// What a formatting answer became: the edits sent on, and anything shown to the user.
    #[derive(Default)]
    struct Delivered {
        edits: Mutex<Vec<Vec<TextEdit>>>,
        shown: Mutex<Vec<String>>,
    }

    impl DispatchSink for Delivered {
        fn dispatch(&self, message: DispatchMessage) {
            let DispatchMessage::Event(event) = message else { return };
            if let Some(resolved) = event.payload.downcast_ref::<ResolvedFormatting>() {
                self.edits.lock().expect("not poisoned").push(resolved.edits.clone());
            } else if let Some(notification) = event.payload.downcast_ref::<Notification>() {
                self.shown.lock().expect("not poisoned").push(notification.message.clone());
            }
        }
    }

    fn delivered(result: Value) -> Arc<Delivered> {
        let sink = Arc::new(Delivered::default());
        let dispatch = DispatchBus::new(Arc::clone(&sink) as Arc<dyn DispatchSink>);
        deliver(&dispatch, 1, Origin { buffer_id: 1, epoch: 0 }, result);
        sink
    }

    fn wire_edit(line: usize, text: &str) -> Value {
        json!({
            "range": {
                "start": { "line": line, "character": 0 },
                "end": { "line": line, "character": 1 },
            },
            "newText": text,
        })
    }

    #[test]
    fn a_server_that_declines_parses_to_no_edits() {
        assert_eq!(edits_of(Value::Null), Ok(Vec::new()));
        assert_eq!(edits_of(json!([])), Ok(Vec::new()));
    }

    #[test]
    fn a_server_that_declines_is_neither_applied_nor_reported() {
        for result in [Value::Null, json!([])] {
            let sink = delivered(result.clone());

            assert!(sink.edits.lock().expect("not poisoned").is_empty(), "{result}");
            assert!(sink.shown.lock().expect("not poisoned").is_empty(), "{result}");
        }
    }

    #[test]
    fn one_unreadable_edit_applies_none_and_says_why() {
        let result = json!([wire_edit(0, "a"), { "range": 7, "newText": "b" }, wire_edit(2, "c")]);

        let sink = delivered(result);

        assert!(sink.edits.lock().expect("not poisoned").is_empty());
        assert_eq!(
            *sink.shown.lock().expect("not poisoned"),
            ["Formatting failed: the server sent a formatting answer keydo could not read"]
        );
    }

    #[test]
    fn a_readable_answer_is_sent_on_unreported() {
        let sink = delivered(json!([wire_edit(0, "a")]));

        assert_eq!(*sink.edits.lock().expect("not poisoned"), [vec![edit(0, 0, 1, "a")]]);
        assert!(sink.shown.lock().expect("not poisoned").is_empty());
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

        assert_eq!(edits_of(result), Ok(vec![edit(0, 2, 4, " ")]));
    }

    #[test]
    fn a_tab_indented_editor_asks_the_server_for_tabs() {
        let editor =
            EditorConfig { indent_style: IndentStyle::Tabs, indent_width: 8, ..Default::default() };

        assert_eq!(json!(options_of(&editor)), json!({ "tabSize": 8, "insertSpaces": false }));
    }

    #[test]
    fn a_space_indented_editor_asks_the_server_for_spaces() {
        let editor = EditorConfig {
            indent_style: IndentStyle::Spaces(2),
            indent_width: 2,
            ..Default::default()
        };

        assert_eq!(json!(options_of(&editor)), json!({ "tabSize": 2, "insertSpaces": true }));
    }
}
