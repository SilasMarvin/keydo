//! Formatting a document, or the selection, with a server's own formatter.

use gen_lsp_types::DocumentFormattingParams;
use gen_lsp_types::DocumentFormattingRequest;
use gen_lsp_types::DocumentRangeFormattingParams;
use gen_lsp_types::DocumentRangeFormattingRequest;
use gen_lsp_types::FormattingOptions;
use gen_lsp_types::TextEdit;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::indent::IndentStyle;
use keydo_core::indent::Indentation;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::WindowId;
use keydo_core_actions::indent::ReindentSelection;
use serde_json::Value;

use crate::LspPlugin;
use crate::apply::ApplyEdits;
use crate::apply::ApplyEditsArgs;
use crate::apply::Origin;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::workspace::Unusable;

/// A server answered a formatting request.
pub(crate) struct FormattingResolved;

impl Event for FormattingResolved {
    type Payload = ResolvedFormatting;
    type Scope = InWindow;
}

pub(crate) struct ResolvedFormatting {
    pub(crate) origin: Origin,
    pub(crate) edits: Vec<TextEdit>,
}

/// The edits in a `textDocument/formatting` or `rangeFormatting` answer, `null` being none; one bad
/// edit refuses all.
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
            dispatch.dispatch_event_in::<FormattingResolved>(
                window_id,
                ResolvedFormatting { origin, edits },
            );
        }
        Err(unusable) => {
            dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                "Formatting failed: {unusable}"
            )));
        }
    }
}

/// The `FormattingOptions` to ask with, out of the buffer's indentation.
fn options_of(indentation: Indentation) -> FormattingOptions {
    FormattingOptions {
        tab_size: indentation.level_width() as u32,
        insert_spaces: !matches!(indentation.style(), IndentStyle::Tabs),
        ..FormattingOptions::default()
    }
}

/// Asks the server to format, and applies what comes back.
pub struct Format;

impl Action for Format {
    const ID: &'static str = "keydo_lsp.format";
    const TITLE: &'static str = "Format Document";
    const DESCRIPTION: &'static str = "Reformat this document with the language server.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(Format, crate::LspPlugin::format);

/// Formats the selection with the language server, or reindents its lines without one.
pub struct FormatSelections;

impl Action for FormatSelections {
    const ID: &'static str = "keydo_lsp.format_selections";
    const TITLE: &'static str = "Format Selections";
    const DESCRIPTION: &'static str = "Reformat the selection with the language server, or \
                                       reindent its lines when no server formats selections.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(FormatSelections, crate::LspPlugin::format_selections);

impl LspPlugin {
    pub(crate) fn format(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        let Some(buffer_id) = ctx.active_buffer_id() else {
            return Ok(());
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(());
        };
        let (options, origin) = {
            let buffer = buffer_arc.read();
            let options = options_of(buffer.indentation(&ctx.config().editor));
            (options, Origin { buffer_id, epoch: buffer.history().mutation_epoch() })
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(());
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
        Ok(())
    }

    /// Asks the server that formats selections to format the one selection, or, with none
    /// attached that does, reindents the selected lines by the language's indent query.
    pub(crate) fn format_selections(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        let Some(buffer_id) = ctx.active_buffer_id() else {
            return Ok(());
        };
        let formatter = self.tracked.get(&buffer_id).and_then(|tracked| {
            tracked
                .servers
                .iter()
                .find(|attached| {
                    self.server_offers(attached, DocumentRangeFormattingRequest::FEATURE)
                })
                .cloned()
                .map(|attached| (attached, tracked.document()))
        });
        let Some((attached, text_document)) = formatter else {
            ctx.dispatch_action_here::<ReindentSelection>(());
            return Ok(());
        };
        let selections =
            ctx.read_main::<Editor>().map(|editor| editor.document().selection().len());
        if selections != Some(1) {
            anyhow::bail!("A language server formats one selection at a time");
        }
        let Some(at) = self.selected(buffer_id, ctx.read_only()) else {
            return Ok(());
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(());
        };
        let (options, origin) = {
            let buffer = buffer_arc.read();
            let options = options_of(buffer.indentation(&ctx.config().editor));
            (options, Origin { buffer_id, epoch: buffer.history().mutation_epoch() })
        };
        let params = DocumentRangeFormattingParams {
            text_document,
            range: at.range,
            options,
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let dispatch = ctx.dispatch().clone();
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request::<DocumentRangeFormattingRequest>(
            &attached,
            id,
            &params,
            Box::new(move |answer| match answer {
                Ok(result) => deliver(&dispatch, window_id, origin, result),
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(())
    }

    /// Hands formatting edits to the window that asked for them.
    pub(crate) fn on_formatting_resolved(
        &mut self,
        resolved: &ResolvedFormatting,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        ctx.dispatch_action_here::<ApplyEdits>(ApplyEditsArgs {
            buffer_id: resolved.origin.buffer_id,
            base_epoch: resolved.origin.epoch,
            edits: serde_json::to_string(&resolved.edits)?,
            snippet: false,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;

    use gen_lsp_types::Position;
    use gen_lsp_types::Range;
    use keydo_core::buffer::events::BufferOpened;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::indent::IndentWidth;
    use keydo_core::indent::TabWidth;
    use keydo_core::selection::Range as SelRange;
    use keydo_core::selection::Selection;
    use serde_json::json;

    use super::*;
    use crate::servers::Outbound;
    use crate::sync_tests::Serving;
    use crate::tests;
    use crate::wire::capabilities::Capabilities;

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
            if let Some(resolved) = event.payload::<FormattingResolved>() {
                self.edits.lock().expect("not poisoned").push(resolved.edits.clone());
            } else if let Some(notification) = event.payload::<UserNotification>() {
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

    /// A stage over `text`, its server offering to format selections if `ranges`.
    fn formatting(text: &str, ranges: bool) -> Serving {
        let mut serving = Serving::new(text);
        let caps = Capabilities { range_formatting: ranges, ..Capabilities::default() };
        serving.plugged.plugin().capabilities.insert(serving.server.clone(), caps);
        serving.deliver::<BufferOpened>(serving.buffer_id());
        let _opened = tests::sent(&mut serving.received);
        serving
    }

    fn format_selections_in(serving: &mut Serving) -> anyhow::Result<()> {
        let plugin = serving.plugged.plugin();
        serving.stage.handle(|ctx| plugin.format_selections(&(), ctx))
    }

    fn range_formatting_asked(serving: &mut Serving) -> Vec<Value> {
        tests::sent(&mut serving.received)
            .into_iter()
            .filter_map(|outbound| match outbound {
                Outbound::Request { method, params, .. }
                    if method == "textDocument/rangeFormatting" =>
                {
                    Some(params)
                }
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_server_that_formats_selections_is_asked_for_the_selection() {
        let mut serving = formatting(
            "fn main() {
let x = 1;
}
",
            true,
        );
        serving.stage.act::<Editor, _>(|editor, _| editor.set_selection(Selection::single(12, 22)));

        format_selections_in(&mut serving).expect("asked");

        let asked = range_formatting_asked(&mut serving);
        assert_eq!(asked.len(), 1);
        assert_eq!(
            asked[0]["range"],
            json!({ "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 10 } })
        );
        assert_eq!(asked[0]["options"], json!({ "tabSize": 4, "insertSpaces": true }));
        assert!(serving.actions().is_empty(), "nothing is reindented");
    }

    #[tokio::test]
    async fn a_server_formats_only_one_selection() {
        let mut serving = formatting(
            "fn main() {
let x = 1;
}
",
            true,
        );
        let two = Selection::point(0).push(SelRange::point(12));
        serving.stage.act::<Editor, _>(|editor, _| editor.set_selection(two));

        assert!(format_selections_in(&mut serving).is_err());
        assert!(range_formatting_asked(&mut serving).is_empty());
    }

    #[tokio::test]
    async fn without_a_server_that_formats_selections_the_lines_are_reindented() {
        let mut serving = formatting(
            "fn main() {
let x = 1;
}
",
            false,
        );

        format_selections_in(&mut serving).expect("reindents");

        assert!(range_formatting_asked(&mut serving).is_empty());
        let reindents: Vec<_> = serving
            .actions()
            .into_iter()
            .filter(|invocation| invocation.params_of::<ReindentSelection>().is_some())
            .collect();
        assert_eq!(reindents.len(), 1);
    }

    #[test]
    fn a_tab_indented_buffer_asks_the_server_for_tabs() {
        let indentation = Indentation::tabs(TabWidth::new(8).unwrap());

        assert_eq!(json!(options_of(indentation)), json!({ "tabSize": 8, "insertSpaces": false }));
    }

    #[test]
    fn a_space_indented_buffer_asks_the_server_for_its_level_width() {
        let indentation = Indentation::spaces(IndentWidth::new(2).unwrap())
            .with_tab_width(TabWidth::new(8).unwrap());

        assert_eq!(json!(options_of(indentation)), json!({ "tabSize": 2, "insertSpaces": true }));
    }
}
