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
mod tests;
