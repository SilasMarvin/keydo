//! The `lsp` formatter: a document formatted with a server's own formatter.

use gen_lsp_types::DocumentFormattingParams;
use gen_lsp_types::DocumentFormattingRequest;
use gen_lsp_types::FormattingOptions;
use gen_lsp_types::TextDocumentIdentifier;
use gen_lsp_types::TextEdit;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::format::FormatReply;
use keydo_core::format::FormatRequest;
use keydo_core::format::Formatter;
use keydo_core::indent::IndentStyle;
use keydo_core::indent::Indentation;
use keydo_core::line_ending::LineEnding;
use keydo_stdx::error::with_causes;
use keydo_types::BufferId;
use ropey::Rope;
use serde_json::Value;

use crate::LspPlugin;
use crate::apply;
use crate::servers::RequestFailed;
use crate::servers::status::ServerKey;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::document_version;
use crate::wire::workspace::Unusable;

/// The name a language gives in `editor.format.formatter` to format with its language server.
pub(crate) const FORMATTER: &str = "lsp";

/// The edits in a `textDocument/formatting` answer, `null` being none; one bad edit refuses all.
pub(crate) fn edits_of(result: Value) -> Result<Vec<TextEdit>, Unusable> {
    serde_json::from_value::<Option<Vec<TextEdit>>>(result).map(Option::unwrap_or_default).map_err(
        |err| {
            tracing::warn!("Could not read the formatting answer: {}", with_causes(&err));
            Unusable::Unreadable("a formatting answer Keydo could not read")
        },
    )
}

/// `text` with a formatting answer's edits applied.
fn formatted(text: Rope, line_ending: LineEnding, result: Value) -> Result<Rope, String> {
    let unreadable = |_| "The server sent a formatting answer Keydo could not read".to_string();
    let edits = edits_of(result).map_err(unreadable)?;
    apply::edited(text, line_ending, &edits).ok_or_else(|| "The server's edits do not fit".into())
}

/// Why `server` did not format, in one line and without the operation, which the notice that
/// shows it names: busy, or the first line of what it said, or the connection ending.
fn failure_reason(server: &str, failure: &RequestFailed) -> String {
    if failure.worth_asking_again() {
        return format!("{server} is busy; try again in a moment");
    }
    let reason = match failure {
        RequestFailed::Server { message, .. } => message.lines().next().unwrap_or_default(),
        RequestFailed::Disconnected { .. } => "The server connection ended",
        RequestFailed::Cancelled => "A newer request superseded this one",
    };
    format!("{server}: {reason}")
}

/// The `FormattingOptions` to ask with, out of the buffer's indentation.
fn options_of(indentation: Indentation) -> FormattingOptions {
    FormattingOptions {
        tab_size: u32::from(indentation.level_width().get()),
        insert_spaces: !matches!(indentation.style(), IndentStyle::Tabs),
        ..FormattingOptions::default()
    }
}

impl Formatter for LspPlugin {
    /// Asks a server to format the request's text, failing unless the servers hold that version.
    fn format(
        &mut self,
        request: FormatRequest,
        reply: FormatReply,
        _ctx: &mut CtxMut<'_, Global>,
    ) {
        let (text_document, attached) =
            match self.formatting_server(request.buffer_id, request.version) {
                Ok(found) => found,
                Err(reason) => {
                    reply.failed(reason);
                    return;
                }
            };
        let params = DocumentFormattingParams {
            text_document,
            options: options_of(request.indentation),
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let id = self.servers.next_request_id();
        let FormatRequest { text, line_ending, .. } = request;
        let server = attached.name.clone();
        self.servers.request::<DocumentFormattingRequest>(
            &attached,
            id,
            &params,
            Box::new(move |answer| match answer {
                Ok(result) => match formatted(text, line_ending, result) {
                    Ok(text) => reply.formatted(text),
                    Err(reason) => reply.failed(reason),
                },
                Err(failure) => reply.failed(failure_reason(&server, &failure)),
            }),
        );
    }
}

impl LspPlugin {
    /// The document and the server to format it with, if the servers hold it at `version`.
    fn formatting_server(
        &self,
        buffer_id: BufferId,
        version: u64,
    ) -> Result<(TextDocumentIdentifier, ServerKey), String> {
        let tracked = self.tracked.get(&buffer_id).ok_or_else(|| self.why_unwatched(buffer_id))?;
        let held = self.sent.get(&tracked.path).map(|held| held.version);
        if held != Some(document_version(version)) {
            return Err("The language server had not caught up with the latest edit".into());
        }
        let feature = DocumentFormattingRequest::FEATURE;
        let attached = tracked
            .servers
            .iter()
            .find(|attached| self.server_offers(attached, feature))
            .ok_or_else(|| self.why_not(&tracked.servers, feature).to_string())?;
        Ok((tracked.document(), attached.clone()))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use gen_lsp_types::Position;
    use gen_lsp_types::Range;
    use keydo_core::buffer::core::Buffer;
    use keydo_core::buffer::core::BufferSource;
    use keydo_core::config::EditorConfig;
    use keydo_core::indent::IndentWidth;
    use keydo_core::indent::TabWidth;
    use keydo_core::test::engine;
    use keydo_core::test::engine::NoopDispatchSink;
    use keydo_core::test::engine::Stage;
    use serde_json::json;
    use tokio::sync::oneshot;

    use super::*;
    use crate::Held;
    use crate::servers::OnAnswer;
    use crate::servers::Outbound;
    use crate::servers::status;
    use crate::tests::key;
    use crate::tests::track;
    use crate::wire::capabilities::Capabilities;

    const BUFFER: BufferId = BufferId::new(1);

    fn edit(line: u32, from: u32, to: u32, text: &str) -> TextEdit {
        TextEdit {
            range: Range {
                start: Position { line, character: from },
                end: Position { line, character: to },
            },
            new_text: text.to_string(),
        }
    }

    #[test]
    fn a_server_that_declines_parses_to_no_edits() {
        assert_eq!(edits_of(Value::Null), Ok(Vec::new()));
        assert_eq!(edits_of(json!([])), Ok(Vec::new()));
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
    fn the_answer_is_applied_to_the_requested_text_in_its_line_ending() {
        let text = Rope::from_str("fn  main(){}\r\n");
        let result = json!([edit(0, 2, 4, " "), edit(0, 11, 11, "\n")]);

        let formatted = formatted(text, LineEnding::Crlf, result).expect("the edits fit");

        assert_eq!(formatted, "fn main(){\r\n}\r\n");
    }

    #[test]
    fn edits_that_do_not_fit_or_cannot_be_read_fail_the_format() {
        let text = || Rope::from_str("short\n");

        assert!(formatted(text(), LineEnding::LF, json!([edit(9, 0, 1, "?")])).is_err());
        assert!(formatted(text(), LineEnding::LF, json!([{ "range": 7 }])).is_err());
    }

    #[test]
    fn only_the_version_the_servers_hold_is_formatted() {
        let mut plugin = LspPlugin::default();
        let server = key("rust-analyzer");
        let capabilities = Capabilities { document_formatting: true, ..Capabilities::default() };
        plugin.capabilities.insert(server.clone(), capabilities);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![server.clone()]);
        plugin.sent.insert(PathBuf::from("/work/a.rs"), Held { text: Rope::new(), version: 4 });

        assert_eq!(plugin.formatting_server(BUFFER, 4).map(|(_, attached)| attached), Ok(server));
        assert!(plugin.formatting_server(BUFFER, 3).is_err(), "the servers hold a later text");
        assert!(plugin.formatting_server(BUFFER, 5).is_err(), "the servers have yet to hear of it");
        assert!(
            plugin.formatting_server(BufferId::new(2), 4).is_err(),
            "nothing tracks that buffer"
        );
    }

    /// Asks `plugin` to format `text`, as buffer 1 at `version`, on the loop; returns the answer.
    fn format(
        plugin: &mut LspPlugin,
        version: u64,
        text: &str,
    ) -> oneshot::Receiver<Result<Rope, String>> {
        let indentation = Indentation::spaces(IndentWidth::new(4).unwrap());
        let text = Rope::from_str(text);
        let request = FormatRequest::new("lsp", BUFFER, version, text, indentation, LineEnding::LF);
        let (reply, answer) = FormatReply::channel();
        let scratch = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "scratch".into() },
            Rope::new(),
            None,
        );
        let env = engine::env(EditorConfig::default());
        let mut stage = Stage::new(env, scratch, Arc::new(NoopDispatchSink));
        stage.handle_windowless(|ctx| plugin.format(request, reply, ctx));
        answer
    }

    #[test]
    fn a_format_of_an_edit_the_servers_have_not_heard_fails_through_the_reply() {
        let mut plugin = LspPlugin::default();
        track(&mut plugin, BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
        plugin.sent.insert(PathBuf::from("/work/a.rs"), Held { text: Rope::new(), version: 4 });

        let mut answer = format(&mut plugin, 5, "");

        let caught_up = "The language server had not caught up with the latest edit";
        assert_eq!(answer.try_recv(), Ok(Err(caught_up.into())));
    }

    /// Asks rust-analyzer, connected and formatting buffer 1 at version 4, to format `text`;
    /// returns how to answer it and the reply's answer.
    fn ask_server(text: &str) -> (OnAnswer, oneshot::Receiver<Result<Rope, String>>) {
        let mut plugin = LspPlugin::default();
        let server = key("rust-analyzer");
        let mut received = plugin.servers.connect(server.clone());
        let capabilities = Capabilities { document_formatting: true, ..Capabilities::default() };
        plugin.capabilities.insert(server.clone(), capabilities);
        track(&mut plugin, BUFFER, "/work/a.rs", vec![server]);
        plugin.sent.insert(PathBuf::from("/work/a.rs"), Held { text: Rope::new(), version: 4 });
        let answer = format(&mut plugin, 4, text);
        let Ok(Outbound::Request { reply, .. }) = received.try_recv() else {
            panic!("the server is asked to format");
        };
        (reply, answer)
    }

    #[test]
    fn a_format_the_server_answers_replies_with_its_edits_applied() {
        let (server, mut answer) = ask_server("a  b\n");

        server(Ok(json!([edit(0, 1, 3, " ")])));

        let formatted = answer.try_recv().map(|answer| answer.map(String::from));
        assert_eq!(formatted, Ok(Ok("a b\n".into())));
    }

    #[test]
    fn a_format_the_server_refuses_fails_the_reply_with_what_it_said() {
        let (server, mut answer) = ask_server("a");

        server(Err(RequestFailed::Server {
            method: "textDocument/formatting".into(),
            code: -32603,
            message: "rustfmt failed".into(),
        }));

        let refused = "rust-analyzer: rustfmt failed";
        assert_eq!(answer.try_recv(), Ok(Err(refused.into())));
    }

    #[test]
    fn a_format_with_no_connection_to_its_server_says_it_is_not_running() {
        let mut plugin = LspPlugin::default();
        track(&mut plugin, BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
        plugin.sent.insert(PathBuf::from("/work/a.rs"), Held { text: Rope::new(), version: 4 });

        let refused = plugin.formatting_server(BUFFER, 4).map(|_| ());

        assert_eq!(refused, Err("rust-analyzer is not running".into()));
    }

    #[test]
    fn a_running_server_without_formatting_outranks_a_stopped_one() {
        let (stopped, running) = (key("ruff"), key("pyright"));
        let mut plugin = LspPlugin::default();
        let _received = plugin.servers.connect(running.clone());
        plugin.capabilities.insert(running.clone(), Capabilities::default());
        track(&mut plugin, BUFFER, "/work/a.py", vec![stopped, running]);
        plugin.sent.insert(PathBuf::from("/work/a.py"), Held { text: Rope::new(), version: 4 });

        let Err(refused) = plugin.formatting_server(BUFFER, 4).map(|_| ()) else {
            panic!("nobody formats")
        };

        assert_eq!(refused, "No language server here offers formatting");
    }

    /// Forgets its server's state when dropped, so a failing test leaves the shared states clean.
    struct Forget(ServerKey);

    impl Drop for Forget {
        fn drop(&mut self) {
            status::server_states().remove(&self.0, status::SessionId(0));
        }
    }

    #[test]
    fn a_server_that_failed_to_start_is_not_running() {
        // Named for this test alone: server states are shared by every test.
        let failed = Forget(key("format-failed-to-start"));
        let state = status::State::Failed("no manifest".into());
        status::server_states().set(failed.0.clone(), status::SessionId(0), state);
        let mut plugin = LspPlugin::default();
        track(&mut plugin, BUFFER, "/work/a.rs", vec![failed.0.clone()]);
        plugin.sent.insert(PathBuf::from("/work/a.rs"), Held { text: Rope::new(), version: 4 });

        let refused = plugin.formatting_server(BUFFER, 4).map(|_| ());

        assert_eq!(refused, Err("format-failed-to-start is not running".into()));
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

    #[test]
    fn a_failed_format_says_busy_or_the_first_line_of_what_the_server_said() {
        let failure = |code, message: &str| RequestFailed::Server {
            method: "textDocument/formatting".into(),
            code,
            message: message.into(),
        };

        let busy = failure_reason("rust-analyzer", &failure(-32801, "content modified"));
        let refused = failure_reason("rust-analyzer", &failure(-32603, "rustfmt failed\nline 2"));

        assert_eq!(busy, "rust-analyzer is busy; try again in a moment");
        assert_eq!(refused, "rust-analyzer: rustfmt failed");
    }
}
