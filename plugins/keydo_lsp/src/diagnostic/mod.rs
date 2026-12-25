//! Diagnostics: the mark namespace they live in, and the events that carry them from a server
//! task to the main loop.

pub mod decoration;
pub mod nav;

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;

use gen_lsp_types::Code;
use gen_lsp_types::DiagnosticSeverity;
use gen_lsp_types::DiagnosticTag;
use gen_lsp_types::DocumentDiagnosticParams;
use gen_lsp_types::DocumentDiagnosticRequest;
use gen_lsp_types::FullDocumentDiagnosticReport;
use gen_lsp_types::PartialResultParams;
use gen_lsp_types::Position;
use gen_lsp_types::Range;
use gen_lsp_types::UnchangedDocumentDiagnosticReport;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::buffer::core::Buffer;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::event::Event;
use keydo_core::mark::Mark;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::theme::StyleKey;
use keydo_core::theme::ui;
use keydo_types::BufferId;
use serde_json::Value;

use crate::LspPlugin;
use crate::servers::RequestFailed;
use crate::servers::status::ServerKey;
use crate::wire::decode;
use crate::wire::document_version;
use crate::wire::markup::message_text;
use crate::wire::position;

/// How bad a diagnostic is. Ordered worst-first, so `min` picks how a line is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

impl Severity {
    /// A server's severity; one it left out or that is past the spec is shown as an error.
    pub fn of(severity: Option<DiagnosticSeverity>) -> Self {
        match severity {
            Some(DiagnosticSeverity::Warning) => Self::Warning,
            Some(DiagnosticSeverity::Information) => Self::Information,
            Some(DiagnosticSeverity::Hint) => Self::Hint,
            Some(DiagnosticSeverity::Error | DiagnosticSeverity::Custom(_)) | None => Self::Error,
        }
    }

    /// The style this severity is colored in, everywhere but on the text it is about.
    pub fn style_key(self) -> StyleKey {
        match self {
            Self::Error => ui::ERROR,
            Self::Warning => ui::WARNING,
            Self::Information => ui::INFO,
            Self::Hint => ui::HINT,
        }
    }

    /// The style marking the text a diagnostic of this severity is about.
    pub fn underline_key(self) -> StyleKey {
        match self {
            Self::Error => ui::DIAGNOSTIC_ERROR,
            Self::Warning => ui::DIAGNOSTIC_WARNING,
            Self::Information => ui::DIAGNOSTIC_INFO,
            Self::Hint => ui::DIAGNOSTIC_HINT,
        }
    }
}

impl From<Severity> for u8 {
    fn from(severity: Severity) -> Self {
        match severity {
            Severity::Error => 1,
            Severity::Warning => 2,
            Severity::Information => 3,
            Severity::Hint => 4,
        }
    }
}

/// Which stream a set of diagnostics arrived on: a server, and the channel it used.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reporter {
    /// Two projects can run two servers under one name.
    pub server: ServerKey,
    pub channel: Channel,
}

/// The two ways diagnostics arrive from one server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Channel {
    Pushed,
    Pulled(Option<String>),
}

impl Reporter {
    /// The channel a server pushes on.
    pub fn pushed_by(server: ServerKey) -> Self {
        Self { server, channel: Channel::Pushed }
    }

    /// The channel a server answers `textDocument/diagnostic` on.
    pub fn pulled_from(server: ServerKey, identifier: Option<String>) -> Self {
        Self { server, channel: Channel::Pulled(identifier) }
    }
}

/// A diagnostic anchored in the buffer: the [`Mark`] carries the range, this carries the rest.
///
/// [`Mark`]: keydo_core::mark::Mark
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub message: String,
    /// Where it came from, so a republish replaces only that stream.
    pub reporter: Reporter,
    /// `source` and `code` joined for display, e.g. `rustc(E0308)`.
    pub origin: Option<String>,
    /// The code does nothing, and could be removed.
    pub unnecessary: bool,
    pub deprecated: bool,
}

impl Diagnostic {
    pub fn from_wire(wire: &gen_lsp_types::Diagnostic, reporter: &Reporter) -> Self {
        let code = wire.code.as_ref().map(|code| match code {
            Code::String(text) => text.clone(),
            Code::Int(number) => number.to_string(),
        });
        let origin = match (wire.source.clone(), code) {
            (Some(source), Some(code)) => Some(format!("{source}({code})")),
            (Some(source), None) => Some(source),
            (None, Some(code)) => Some(code),
            (None, None) => None,
        };
        let tagged = |tag| wire.tags.as_ref().is_some_and(|tags| tags.contains(&tag));
        Self {
            severity: Severity::of(wire.severity),
            message: message_text(&wire.message).to_string(),
            reporter: reporter.clone(),
            origin,
            unnecessary: tagged(DiagnosticTag::Unnecessary),
            deprecated: tagged(DiagnosticTag::Deprecated),
        }
    }

    /// The styles marking the text this is about. A hint or information that only says the code is
    /// unnecessary or deprecated is not underlined too.
    pub fn text_style_keys(&self) -> impl Iterator<Item = StyleKey> + use<> {
        let tagged = self.unnecessary || self.deprecated;
        let underlined = !tagged || self.severity <= Severity::Warning;
        [
            underlined.then(|| self.severity.underline_key()),
            self.unnecessary.then_some(ui::DIAGNOSTIC_UNNECESSARY),
            self.deprecated.then_some(ui::DIAGNOSTIC_DEPRECATED),
        ]
        .into_iter()
        .flatten()
    }

    /// The first line of the message with the origin appended.
    pub fn label(&self) -> String {
        let message = self.message.lines().next().unwrap_or_default();
        match &self.origin {
            Some(origin) => format!("{message} [{origin}]"),
            None => message.to_string(),
        }
    }
}

/// Diagnostics live in marks so they keep pointing at the right text between publishes.
pub struct Diagnostics;

impl MarkNamespace for Diagnostics {
    const NAME: &'static str = "lsp.diagnostics";
    type Payload = Diagnostic;

    fn defaults() -> MarkOptions {
        // Hide a diagnostic whose text was deleted.
        MarkOptions::new().with_invalidate(true)
    }
}

/// Diagnostics from one server for one file, dispatched from the server's task.
pub struct DiagnosticsPublished;

pub struct PublishedDiagnostics {
    /// A push names no channel of its own.
    pub server: ServerKey,
    pub path: PathBuf,
    pub diagnostics: Vec<gen_lsp_types::Diagnostic>,
    /// What the server had when it computed these, if it said.
    pub version: Option<i32>,
}

impl Event for DiagnosticsPublished {
    type Payload = PublishedDiagnostics;
    type Scope = Global;
}

/// A server said what it knows may have gone out of date, so it should be asked again.
pub struct DiagnosticsStale;

impl Event for DiagnosticsStale {
    type Payload = StaleDiagnostics;
    type Scope = Global;
}

pub struct StaleDiagnostics {
    pub server: ServerKey,
}

/// A server answered a `textDocument/diagnostic` request.
pub struct DiagnosticsReported;

impl Event for DiagnosticsReported {
    type Payload = ReportedDiagnostics;
    type Scope = Global;
}

pub struct ReportedDiagnostics {
    pub reporter: Reporter,
    pub path: PathBuf,
    pub buffer_id: BufferId,
    /// The request this answers; only the latest pull per server and buffer is folded.
    pub id: i64,
    /// The buffer's mutation epoch when the request went out.
    pub asked_at_epoch: i32,
    pub report: Report,
}

/// A `DocumentDiagnosticReport`, the answer to `textDocument/diagnostic`.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    Full { result_id: Option<String>, diagnostics: Vec<gen_lsp_types::Diagnostic> },
    Unchanged { result_id: String },
}

impl Report {
    pub fn from_wire(result: Value) -> Option<Self> {
        if result.is_null() {
            return None;
        }
        match result.get("kind").and_then(Value::as_str).unwrap_or_default() {
            "full" => {
                let (report, diagnostics) =
                    decode::with_items::<FullDocumentDiagnosticReport, _>(result, "items")?;
                Some(Self::Full { result_id: report.result_id, diagnostics })
            }
            "unchanged" => {
                let report: UnchangedDocumentDiagnosticReport = decode::read(result)?;
                Some(Self::Unchanged { result_id: report.result_id })
            }
            _ => {
                tracing::warn!("unreadable diagnostic report: no known `kind`");
                None
            }
        }
    }

    pub fn result_id(&self) -> Option<&str> {
        match self {
            Self::Full { result_id, .. } => result_id.as_deref(),
            Self::Unchanged { result_id } => Some(result_id),
        }
    }
}

/// What the client holds about diagnostics between a server and a buffer.
#[derive(Default, Debug)]
pub struct Tracker {
    /// The last thing each stream said about a file.
    published: HashMap<PathBuf, HashMap<Reporter, Vec<gen_lsp_types::Diagnostic>>>,
    /// Buffers waiting to be asked about: edited since the last quiet moment, opened before
    /// their server was ready, or holding an answer a later publish made stale.
    pulls_due: HashSet<BufferId>,
    /// The last `resultId` each server gave for a file, handed back on the next request.
    result_ids: HashMap<ServerKey, HashMap<PathBuf, String>>,
}

impl Tracker {
    /// What every stream last said about `path`, for a buffer that opens it later.
    pub fn stored(
        &self,
        path: &Path,
    ) -> impl Iterator<Item = (&Reporter, &[gen_lsp_types::Diagnostic])> {
        self.published
            .get(path)
            .into_iter()
            .flatten()
            .map(|(reporter, diagnostics)| (reporter, diagnostics.as_slice()))
    }

    /// The diagnostics held for `path` that touch `range`, to hand back to the server.
    pub fn over(&self, path: &Path, range: Range) -> Vec<gen_lsp_types::Diagnostic> {
        let Some(streams) = self.published.get(path) else {
            return Vec::new();
        };
        let at = |position: Position| (position.line, position.character);
        streams
            .values()
            .flatten()
            .filter(|diagnostic| {
                at(diagnostic.range.start) <= at(range.end)
                    && at(range.start) <= at(diagnostic.range.end)
            })
            .cloned()
            .collect()
    }

    /// Replaces what `reporter` last said about `path`, leaving every other stream alone.
    fn record(
        &mut self,
        path: &Path,
        reporter: &Reporter,
        diagnostics: &[gen_lsp_types::Diagnostic],
    ) {
        self.published
            .entry(path.to_path_buf())
            .or_default()
            .insert(reporter.clone(), diagnostics.to_vec());
    }

    /// Notes that this buffer should be asked about at the next quiet moment.
    pub fn due(&mut self, buffer_id: BufferId) {
        self.pulls_due.insert(buffer_id);
    }

    fn take_due(&mut self) -> HashSet<BufferId> {
        std::mem::take(&mut self.pulls_due)
    }

    fn result_id(&self, server: &ServerKey, path: &Path) -> Option<&str> {
        self.result_ids.get(server)?.get(path).map(String::as_str)
    }

    /// Records what a server's next answer about `path` will be compared against.
    fn compared_against(&mut self, server: &ServerKey, path: &Path, result_id: Option<&str>) {
        match result_id {
            Some(result_id) => {
                self.result_ids
                    .entry(server.clone())
                    .or_default()
                    .insert(path.to_path_buf(), result_id.to_string());
            }
            None => {
                if let Some(per_file) = self.result_ids.get_mut(server) {
                    per_file.remove(path);
                }
            }
        }
    }

    /// Lets go of a file no buffer holds any more, including what its servers compared against.
    pub fn forget_file(&mut self, path: &Path) {
        self.published.remove(path);
        for per_file in self.result_ids.values_mut() {
            per_file.remove(path);
        }
    }

    /// Lets go of what a server that has gone was comparing against.
    pub fn forget_comparisons(&mut self, server: &ServerKey) {
        self.result_ids.remove(server);
    }
}

impl LspPlugin {
    /// Replace this server's diagnostics for the named file, in every buffer holding it.
    pub(crate) fn on_diagnostics_published(
        &mut self,
        published: &PublishedDiagnostics,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let buffer_ids = self.buffers_for_path(&published.path);
        if buffer_ids.is_empty() {
            // Diagnostics for a file no buffer holds.
            tracing::debug!(
                server = %published.server.name,
                "diagnostics for an untracked file: {}",
                published.path.display()
            );
            return Ok(());
        }

        // Kept so a buffer that opens this file later starts out decorated.
        let reporter = Reporter::pushed_by(published.server.clone());
        self.diagnostics.record(&published.path, &reporter, &published.diagnostics);

        for buffer_id in buffer_ids {
            let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
                continue;
            };
            if is_stale(&buffer_arc.read(), published.version) {
                // The server already has the newer version and will publish against it.
                tracing::debug!(
                    server = %published.server.name,
                    "dropping diagnostics for version {:?}; the buffer has moved on",
                    published.version
                );
                continue;
            }
            let resolved = apply(&mut buffer_arc.write(), &reporter, &published.diagnostics);
            tracing::debug!(
                server = %published.server.name,
                "{} of {} diagnostics resolved into marks",
                resolved,
                published.diagnostics.len()
            );
        }
        Ok(())
    }

    /// Asks for diagnostics once the editing stops.
    pub(crate) fn pull_due_diagnostics(&mut self, ctx: &mut CtxMut<'_, Global>) {
        for buffer_id in self.diagnostics.take_due() {
            self.pull_diagnostics(buffer_id, ctx);
        }
    }

    /// Asks every attached server that serves diagnostics about one buffer.
    fn pull_diagnostics(&mut self, buffer_id: BufferId, ctx: &mut CtxMut<'_, Global>) {
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return;
        };
        let text_document = tracked.document();
        let path = tracked.path.clone();
        let servers = tracked.servers.clone();
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return;
        };
        let (rope, epoch) = {
            let buffer = buffer_arc.read();
            (buffer.rope().clone(), buffer.history().mutation_epoch())
        };
        // An edit the servers have not been told of yet; telling them marks this due again.
        if !self.servers_hold(&path, &rope) {
            self.diagnostics.due(buffer_id);
            return;
        }
        let asked_at_epoch = document_version(epoch);
        let dispatch = ctx.dispatch().clone();
        for attached in servers {
            let Some(caps) = self.capabilities.get(&attached).filter(|caps| caps.pull_diagnostics)
            else {
                continue;
            };
            let reporter =
                Reporter::pulled_from(attached.clone(), caps.diagnostic_identifier.clone());
            let params = DocumentDiagnosticParams {
                text_document: text_document.clone(),
                identifier: caps.diagnostic_identifier.clone(),
                previous_result_id: self
                    .diagnostics
                    .result_id(&attached, &path)
                    .map(str::to_string),
                work_done_progress_params: WorkDoneProgressParams::default(),
                partial_result_params: PartialResultParams::default(),
            };
            let dispatch = dispatch.clone();
            let server = attached.name.clone();
            let path = path.clone();
            let asking = (attached.clone(), buffer_id);
            if let Some(previous) = self.in_flight_diagnostics.remove(&asking) {
                self.servers.cancel(&attached, previous);
            }
            let id = self.servers.next_request_id();
            self.in_flight_diagnostics.insert(asking, id);
            self.servers.request::<DocumentDiagnosticRequest>(
                &attached,
                id,
                &params,
                Box::new(move |answer| {
                    let result = match answer {
                        Ok(result) => result,
                        // A busy server refuses until it is ready, and becoming ready
                        // queues its buffers.
                        Err(failure) if failure.worth_asking_again() => {
                            tracing::debug!(%server, "{failure}; asking again later");
                            return;
                        }
                        Err(RequestFailed::Cancelled) => return,
                        Err(failure) => {
                            // The failure names the diagnostic request that failed.
                            tracing::warn!(%server, "{failure}");
                            return;
                        }
                    };
                    let Some(report) = Report::from_wire(result) else { return };
                    dispatch.dispatch_event::<DiagnosticsReported>(ReportedDiagnostics {
                        reporter,
                        path,
                        buffer_id,
                        id,
                        asked_at_epoch,
                        report,
                    });
                }),
            );
        }
    }

    /// Folds a pulled report into the marks, the same as a pushed publish.
    pub(crate) fn on_diagnostics_reported(
        &mut self,
        reported: &ReportedDiagnostics,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let Some(buffer_arc) = ctx.buffers().get(reported.buffer_id) else {
            // The buffer that asked is gone, so nothing will draw this report.
            self.fold_report(reported, None);
            return Ok(());
        };
        // The read is let go of at the end of this statement, before the write below.
        let to_draw = self.fold_report(reported, Some(&buffer_arc.read()));
        let Some(diagnostics) = to_draw else {
            return Ok(());
        };
        let resolved = apply(&mut buffer_arc.write(), &reported.reporter, diagnostics);
        tracing::debug!(
            server = %reported.reporter.server.name,
            "{} of {} diagnostics resolved into marks",
            resolved,
            diagnostics.len()
        );
        Ok(())
    }

    /// Stores what a report changes and answers with the diagnostics to draw, if any.
    ///
    /// A report the buffer has moved past is never drawn, so it is not compared against either:
    /// its `resultId` would let the server answer `Unchanged` over older marks. The diagnostics
    /// are recorded whether or not they are drawn, as the server's latest word about the file.
    fn fold_report<'a>(
        &mut self,
        reported: &'a ReportedDiagnostics,
        buffer: Option<&Buffer>,
    ) -> Option<&'a [gen_lsp_types::Diagnostic]> {
        let asking = (reported.reporter.server.clone(), reported.buffer_id);
        if self.in_flight_diagnostics.get(&asking) != Some(&reported.id) {
            // A later pull superseded this one; its answer is the one to fold.
            return None;
        }
        self.in_flight_diagnostics.remove(&asking);
        if self.buffers_for_path(&reported.path).is_empty() {
            // The file closed while the server worked.
            return None;
        }
        let drawable = self
            .tracked
            .get(&reported.buffer_id)
            .is_some_and(|tracked| tracked.path == reported.path)
            && buffer.is_some_and(|buffer| !is_stale(buffer, Some(reported.asked_at_epoch)));
        if drawable {
            // A report with no id of its own supersedes the stored one.
            self.diagnostics.compared_against(
                &reported.reporter.server,
                &reported.path,
                reported.report.result_id(),
            );
        } else {
            tracing::debug!(
                server = %reported.reporter.server.name,
                "not comparing against diagnostics asked for at version {}; \
                 the buffer has moved on",
                reported.asked_at_epoch
            );
        }

        let Report::Full { diagnostics, .. } = &reported.report else {
            // "Unchanged": what is on screen is still right.
            return None;
        };
        self.diagnostics.record(&reported.path, &reported.reporter, diagnostics);
        drawable.then_some(diagnostics.as_slice())
    }

    /// Re-asks a server that said its answers may have gone stale.
    pub(crate) fn on_diagnostics_stale(
        &mut self,
        stale: &StaleDiagnostics,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let attached = stale.server.clone();
        // What the server compared against is gone, so ask for everything afresh.
        self.diagnostics.forget_comparisons(&attached);
        self.ask_again(&attached, ctx);
        Ok(())
    }

    /// Queues every buffer this server holds, at the next quiet moment.
    pub(crate) fn ask_again(&mut self, attached: &ServerKey, ctx: &mut CtxMut<'_, Global>) {
        let due = self.buffers_attached_to(attached);
        self.mark_due(due);
        self.settling.arm(ctx.dispatch());
    }
}

/// Whether a publish describes text the buffer no longer has; one with no version is believed.
pub fn is_stale(buffer: &Buffer, published: Option<i32>) -> bool {
    let Some(published) = published else {
        return false;
    };
    published < document_version(buffer.history().mutation_epoch())
}

/// Resolves `diagnostics` against the buffer's current text and replaces `reporter`'s marks
/// with them, leaving every other stream's marks alone.
pub fn apply(
    buffer: &mut Buffer,
    reporter: &Reporter,
    diagnostics: &[gen_lsp_types::Diagnostic],
) -> usize {
    let text = buffer.rope().slice(..);
    let resolved: Vec<_> = diagnostics
        .iter()
        .filter_map(|wire| {
            let chars = position::range_to_chars(text, wire.range)?;
            Some((
                // A mark's range is char offsets; the wire's `Range` is UTF-16 positions.
                keydo_stdx::range::Range { start: chars.start, end: chars.end },
                Diagnostic::from_wire(wire, reporter),
            ))
        })
        .collect();

    let count = resolved.len();
    let tree = buffer.marks_mut().get_mut::<Diagnostics>();
    tree.retain(|_, diagnostic| &diagnostic.reporter != reporter);
    tree.extend(resolved);
    count
}

/// How many diagnostics of each severity the focused buffer holds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
    pub hints: usize,
}

impl Counts {
    pub fn is_empty(&self) -> bool {
        self.errors + self.warnings + self.infos + self.hints == 0
    }
}

/// The focused buffer's diagnostic counts.
pub fn counts_for(ctx: Ctx<'_, InWindow>) -> Counts {
    let Some(buffer_arc) =
        ctx.active_buffer_id().and_then(|buffer_id| ctx.buffers().get(buffer_id))
    else {
        return Counts::default();
    };
    counts_in(&buffer_arc.read())
}

fn counts_in(buffer: &Buffer) -> Counts {
    let Some(tree) = buffer.marks().get::<Diagnostics>() else {
        return Counts::default();
    };
    counts_of(tree.iter().filter_map(|mark| Some((mark, tree.payload(mark.id)?))))
}

/// Adds up the severities of the diagnostics the buffer is actually showing.
fn counts_of<'a>(diagnostics: impl IntoIterator<Item = (Mark, &'a Diagnostic)>) -> Counts {
    let mut counts = Counts::default();
    for (mark, diagnostic) in diagnostics {
        if !mark.is_valid() {
            continue;
        }
        match diagnostic.severity {
            Severity::Error => counts.errors += 1,
            Severity::Warning => counts.warnings += 1,
            Severity::Information => counts.infos += 1,
            Severity::Hint => counts.hints += 1,
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use keydo_core::buffer::core::Buffer;
    use keydo_core::syntax::LanguageRegistry;
    use keydo_core::transaction::Transaction;
    use ropey::Rope;

    use super::*;

    fn named(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    fn wire(json: Value) -> gen_lsp_types::Diagnostic {
        serde_json::from_value(json).expect("a diagnostic")
    }

    /// An error over the first `len` characters of `line`.
    fn on_line(line: u32, len: u32) -> gen_lsp_types::Diagnostic {
        wire(serde_json::json!({
            "range": { "start": { "line": line, "character": 0 },
                       "end": { "line": line, "character": len } },
            "severity": 1,
            "message": "boom",
        }))
    }

    /// Marks a diagnostic over each range of chars.
    pub(super) fn mark(buffer: &mut Buffer, ranges: &[(usize, usize)]) {
        let position = |at: usize| {
            let line = buffer.rope().char_to_line(at);
            Position::new(line as u32, (at - buffer.rope().line_to_char(line)) as u32)
        };
        let diagnostics: Vec<_> = ranges
            .iter()
            .map(|&(start, end)| gen_lsp_types::Diagnostic {
                range: Range { start: position(start), end: position(end) },
                ..on_line(0, 0)
            })
            .collect();
        apply(buffer, &Reporter::pushed_by(named("test")), &diagnostics);
    }

    #[test]
    fn a_diagnostic_whose_text_was_deleted_is_not_counted() {
        let mut buffer = Buffer::builder()
            .from_rope("test", Rope::from_str("one\ntwo\n"))
            .build()
            .expect("buffer");
        apply(
            &mut buffer,
            &Reporter::pushed_by(named("rust-analyzer")),
            &[on_line(0, 3), on_line(1, 3)],
        );
        assert_eq!(counts_in(&buffer).errors, 2);

        let deleted = Transaction::change(buffer.rope(), [(0, 4, None)].into_iter());
        let base = buffer.history().mutation_epoch();
        buffer.apply(deleted.changes(), base, &LanguageRegistry::default()).expect("edit");

        assert_eq!(counts_in(&buffer).errors, 1);
    }

    #[test]
    fn severity_maps_from_its_wire_number() {
        for (number, severity) in [
            (1, Severity::Error),
            (2, Severity::Warning),
            (3, Severity::Information),
            (4, Severity::Hint),
        ] {
            let diagnostic = wire(serde_json::json!({
                "range": { "start": { "line": 0, "character": 0 },
                           "end": { "line": 0, "character": 1 } },
                "severity": number,
                "message": "unused",
            }));
            let shown = Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("x")));
            assert_eq!(shown.severity, severity, "{number}");
        }
    }

    #[test]
    fn a_hint_that_only_tags_the_code_is_drawn_as_the_tag_alone() {
        let keys = |severity: u8, tags: &[u8]| {
            let diagnostic = wire(serde_json::json!({
                "range": { "start": { "line": 0, "character": 0 },
                           "end": { "line": 0, "character": 1 } },
                "severity": severity,
                "tags": tags,
                "message": "unused",
            }));
            let shown = Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("x")));
            shown.text_style_keys().collect::<Vec<_>>()
        };

        assert_eq!(keys(4, &[]), [ui::DIAGNOSTIC_HINT]);
        assert_eq!(keys(4, &[1]), [ui::DIAGNOSTIC_UNNECESSARY]);
        assert_eq!(keys(3, &[1, 2]), [ui::DIAGNOSTIC_UNNECESSARY, ui::DIAGNOSTIC_DEPRECATED]);
        assert_eq!(keys(2, &[2]), [ui::DIAGNOSTIC_WARNING, ui::DIAGNOSTIC_DEPRECATED]);
    }

    #[test]
    fn a_missing_severity_is_treated_as_an_error() {
        let diagnostic = wire(serde_json::json!({
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 1 } },
            "message": "boom",
        }));
        assert_eq!(
            Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("rust-analyzer")))
                .severity,
            Severity::Error
        );
    }

    #[test]
    fn source_and_code_join_into_one_origin() {
        let diagnostic = wire(serde_json::json!({
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 1 } },
            "message": "mismatched types",
            "source": "rustc",
            "code": "E0308",
        }));
        let diagnostic =
            Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("rust-analyzer")));
        assert_eq!(diagnostic.origin.as_deref(), Some("rustc(E0308)"));
        assert_eq!(diagnostic.label(), "mismatched types [rustc(E0308)]");
    }

    #[test]
    fn a_numeric_code_renders_too() {
        let diagnostic = wire(serde_json::json!({
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 1 } },
            "message": "unused",
            "code": 42,
        }));
        assert_eq!(
            Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("x"))).origin.as_deref(),
            Some("42")
        );
    }

    #[test]
    fn a_multi_line_message_labels_with_its_first_line() {
        let diagnostic = wire(serde_json::json!({
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 1 } },
            "message": "expected `i32`\n   found `&str`",
        }));
        assert_eq!(
            Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("x"))).label(),
            "expected `i32`"
        );
    }
}

#[cfg(test)]
mod apply_tests {
    use gen_lsp_types::Message;
    use gen_lsp_types::Position;
    use keydo_core::buffer::core::Buffer;
    use ropey::Rope;

    use super::*;

    fn named(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    fn buffer(text: &str) -> Buffer {
        Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer")
    }

    fn wire(line: u32, message: &str) -> gen_lsp_types::Diagnostic {
        gen_lsp_types::Diagnostic {
            range: Range {
                start: Position { line, character: 0 },
                end: Position { line, character: 3 },
            },
            severity: Some(DiagnosticSeverity::Error),
            message: Message::String(message.to_string()),
            ..gen_lsp_types::Diagnostic::default()
        }
    }

    fn messages(buffer: &mut Buffer) -> Vec<String> {
        let tree = buffer.marks_mut().get_mut::<Diagnostics>();
        let ids: Vec<_> = tree.iter().map(|mark| mark.id).collect();
        ids.into_iter()
            .filter_map(|id| tree.payload(id).map(|diagnostic| diagnostic.message.clone()))
            .collect()
    }

    #[test]
    fn diagnostics_for_a_version_the_buffer_has_passed_are_dropped() {
        let buffer = buffer("one\n");
        let epoch = document_version(buffer.history().mutation_epoch());

        assert!(is_stale(&buffer, Some(epoch - 1)), "older than the buffer");
        assert!(!is_stale(&buffer, Some(epoch)), "exactly what the buffer has");
        assert!(!is_stale(&buffer, Some(epoch + 1)), "newer than we know about, so not stale");
    }

    #[test]
    fn a_server_that_names_no_version_is_believed() {
        let buffer = buffer("one\n");

        assert!(!is_stale(&buffer, None));
    }

    #[test]
    fn one_name_at_two_roots_is_two_providers() {
        let mut buffer = buffer("one\ntwo\n");
        let here = ServerKey { name: "rust-analyzer".into(), root: PathBuf::from("/a") };
        let there = ServerKey { name: "rust-analyzer".into(), root: PathBuf::from("/b") };

        apply(&mut buffer, &Reporter::pushed_by(here), &[wire(0, "from /a")]);
        apply(&mut buffer, &Reporter::pushed_by(there), &[wire(1, "from /b")]);

        let mut held = messages(&mut buffer);
        held.sort();
        assert_eq!(held, ["from /a", "from /b"]);
    }

    #[test]
    fn a_stored_publish_decorates_a_buffer_that_opens_later() {
        let path = Path::new("/w/a.rs");
        let server = named("rust-analyzer");
        let mut tracker = Tracker::default();
        tracker.record(path, &Reporter::pushed_by(server.clone()), &[wire(0, "pushed")]);
        tracker.record(path, &Reporter::pulled_from(server, None), &[wire(1, "pulled")]);

        let mut buffer = buffer("one\ntwo\n");
        for (reporter, held) in tracker.stored(path) {
            apply(&mut buffer, reporter, held);
        }

        let mut found = messages(&mut buffer);
        found.sort();
        assert_eq!(found, ["pulled", "pushed"], "one server's two streams are held apart");
    }

    #[test]
    fn a_publish_replaces_only_its_own_servers_marks() {
        let mut buffer = buffer("one\ntwo\n");
        apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[wire(0, "rust")]);
        apply(&mut buffer, &Reporter::pushed_by(named("typos")), &[wire(1, "typo")]);

        apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[wire(0, "rust again")]);

        let mut found = messages(&mut buffer);
        found.sort();
        assert_eq!(found, ["rust again", "typo"]);
    }

    #[test]
    fn an_empty_publish_clears_what_that_server_said_and_nothing_else() {
        let mut buffer = buffer("one\ntwo\n");
        apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[wire(0, "rust")]);
        apply(&mut buffer, &Reporter::pushed_by(named("typos")), &[wire(1, "typo")]);

        apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[]);

        assert_eq!(messages(&mut buffer), ["typo"]);
    }

    #[test]
    fn a_pull_and_a_push_from_one_server_do_not_erase_each_other() {
        for identifier in [Some("rust-analyzer".to_string()), None] {
            let mut buffer = buffer("one\ntwo\n");
            let pushed = Reporter::pushed_by(named("rust-analyzer"));
            let pulled = Reporter::pulled_from(named("rust-analyzer"), identifier.clone());

            apply(&mut buffer, &pushed, &[wire(0, "mismatched types")]);
            apply(&mut buffer, &pulled, &[wire(1, "expected i32")]);

            let mut found = messages(&mut buffer);
            found.sort();
            assert_eq!(found, ["expected i32", "mismatched types"], "{identifier:?}");

            // And each still replaces its own.
            apply(&mut buffer, &pulled, &[wire(1, "expected u32")]);
            let mut found = messages(&mut buffer);
            found.sort();
            assert_eq!(found, ["expected u32", "mismatched types"], "{identifier:?}");
        }
    }

    #[test]
    fn a_range_past_the_end_of_the_buffer_is_dropped() {
        let mut buffer = buffer("one\n");
        assert_eq!(
            apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[wire(9, "gone")]),
            0
        );
        assert!(messages(&mut buffer).is_empty());
    }
}

#[cfg(test)]
mod tolerance_tests {
    use gen_lsp_types::PublishDiagnosticsParams;
    use serde_json::json;

    use super::*;

    fn item(message: &str, severity: i32) -> Value {
        json!({
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 1 },
            },
            "message": message,
            "severity": severity,
        })
    }

    #[test]
    fn an_unreadable_diagnostic_does_not_discard_the_readable_ones() {
        let mut unreadable = item("nonsense", 1);
        unreadable["severity"] = json!("bad");
        let items = vec![item("first", 1), unreadable, item("third", 2)];

        let kept: Vec<gen_lsp_types::Diagnostic> =
            decode::items(Value::Array(items)).expect("a list");

        let messages: Vec<&str> = kept.iter().map(|d| message_text(&d.message)).collect();
        assert_eq!(messages, ["first", "third"]);
    }

    #[test]
    fn a_severity_past_the_spec_is_shown_as_an_error() {
        let wire: gen_lsp_types::Diagnostic = decode::item(item("odd", 99)).expect("readable");

        let shown = Diagnostic::from_wire(
            &wire,
            &Reporter::pushed_by(ServerKey { name: "x".into(), root: PathBuf::from("/w") }),
        );

        assert_eq!(shown.severity, Severity::Error);
    }

    #[test]
    fn a_publish_reads_the_diagnostics_it_can() {
        let publish = json!({
            "uri": "file:///w/a.rs",
            "diagnostics": [item("kept", 1), { "message": "dropped" }],
        });

        let (params, diagnostics): (PublishDiagnosticsParams, Vec<gen_lsp_types::Diagnostic>) =
            decode::with_items(publish, "diagnostics").expect("the publish itself is readable");

        assert_eq!(params.uri.0, "file:///w/a.rs");
        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn a_pulled_report_reads_the_diagnostics_it_can() {
        let result =
            json!({ "kind": "full", "items": [item("kept", 1), { "message": "dropped" }] });

        let Some(Report::Full { diagnostics, .. }) = Report::from_wire(result) else {
            panic!("expected a full report");
        };

        assert_eq!(diagnostics.len(), 1);
    }
}

#[cfg(test)]
mod report_tests {
    use serde_json::json;

    use super::*;

    fn item(message: &str) -> Value {
        json!({
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 1 },
            },
            "message": message,
        })
    }

    #[test]
    fn a_full_report_carries_its_diagnostics() {
        let result = json!({ "kind": "full", "resultId": "r1", "items": [item("bad")] });

        let Some(Report::Full { result_id, diagnostics }) = Report::from_wire(result) else {
            panic!("expected a full report");
        };
        assert_eq!(result_id.as_deref(), Some("r1"));
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(message_text(&diagnostics[0].message), "bad");
    }

    #[test]
    fn a_report_with_no_kind_is_not_read() {
        assert_eq!(Report::from_wire(json!({ "items": [item("bad")] })), None);
    }

    #[test]
    fn an_unchanged_report_carries_only_its_id() {
        let result = json!({ "kind": "unchanged", "resultId": "r2" });

        let report = Report::from_wire(result).expect("a report");

        assert_eq!(report, Report::Unchanged { result_id: "r2".into() });
        assert_eq!(report.result_id(), Some("r2"));
    }

    #[test]
    fn something_that_is_not_a_report_is_not_read_as_one() {
        assert_eq!(Report::from_wire(Value::Null), None);
        assert_eq!(Report::from_wire(json!({ "kind": "unchanged" })), None);
        assert_eq!(Report::from_wire(json!({ "kind": "full" })), None);
    }
}

#[cfg(test)]
mod report_folding_tests {
    use gen_lsp_types::Message;
    use gen_lsp_types::Position;
    use keydo_core::buffer::core::Buffer;
    use ropey::Rope;

    use super::*;
    use crate::tests::key;
    use crate::tests::track;

    const PATH: &str = "/work/a.rs";
    const BUFFER: BufferId = BufferId::new(1);
    /// The pull the fixture is waiting on.
    const ASKED: i64 = 7;

    fn buffer(text: &str) -> Buffer {
        Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer")
    }

    fn wire(message: &str) -> gen_lsp_types::Diagnostic {
        gen_lsp_types::Diagnostic {
            range: Range {
                start: Position { line: 0, character: 0 },
                end: Position { line: 0, character: 3 },
            },
            severity: Some(DiagnosticSeverity::Error),
            message: Message::String(message.to_string()),
            ..gen_lsp_types::Diagnostic::default()
        }
    }

    /// A plugin holding `/work/a.rs` in one buffer, having already been told `r1` is what
    /// rust-analyzer's next answer about that file is compared against.
    fn plugin() -> LspPlugin {
        let mut plugin = LspPlugin::default();
        track(&mut plugin, BUFFER, PATH, vec![key("rust-analyzer")]);
        plugin.diagnostics.compared_against(&key("rust-analyzer"), Path::new(PATH), Some("r1"));
        plugin.diagnostics.record(
            Path::new(PATH),
            &Reporter::pulled_from(key("rust-analyzer"), None),
            &[wire("what r1 said")],
        );
        plugin.in_flight_diagnostics.insert((key("rust-analyzer"), BUFFER), ASKED);
        plugin
    }

    fn reported(asked_at: i32, report: Report) -> ReportedDiagnostics {
        ReportedDiagnostics {
            reporter: Reporter::pulled_from(key("rust-analyzer"), None),
            path: PathBuf::from(PATH),
            buffer_id: BUFFER,
            id: ASKED,
            asked_at_epoch: asked_at,
            report,
        }
    }

    fn full(result_id: &str, message: &str) -> Report {
        Report::Full { result_id: Some(result_id.into()), diagnostics: vec![wire(message)] }
    }

    /// What this server's next answer about the file will be compared against.
    fn compared_against(plugin: &LspPlugin) -> Option<String> {
        plugin
            .diagnostics
            .result_id(&key("rust-analyzer"), Path::new(PATH))
            .map(ToString::to_string)
    }

    /// The messages a buffer opening this path later would be decorated with.
    fn replayed(plugin: &LspPlugin) -> Vec<String> {
        let mut messages: Vec<String> = plugin
            .diagnostics
            .stored(Path::new(PATH))
            .flat_map(|(_, held)| held.iter().map(|diagnostic| message_text(&diagnostic.message)))
            .map(str::to_string)
            .collect();
        messages.sort();
        messages
    }

    fn drawn(diagnostics: Option<&[gen_lsp_types::Diagnostic]>) -> Vec<&str> {
        diagnostics
            .unwrap_or_default()
            .iter()
            .map(|diagnostic| message_text(&diagnostic.message))
            .collect()
    }

    #[test]
    fn a_superseded_pull_is_neither_drawn_nor_stored_nor_compared_against() {
        let mut plugin = plugin();
        let buffer = buffer("one\n");
        let asked_at = document_version(buffer.history().mutation_epoch());
        let mut earlier = reported(asked_at, full("r2", "superseded"));
        earlier.id = ASKED - 1;

        assert_eq!(drawn(plugin.fold_report(&earlier, Some(&buffer))), Vec::<&str>::new());

        assert_eq!(compared_against(&plugin).as_deref(), Some("r1"));
        assert_eq!(replayed(&plugin), ["what r1 said"]);
        assert_eq!(
            drawn(plugin.fold_report(&reported(asked_at, full("r3", "latest")), Some(&buffer))),
            ["latest"],
            "the pull still waited on is folded"
        );
        assert!(plugin.in_flight_diagnostics.is_empty(), "and stops being waited on");
    }

    #[test]
    fn a_stale_report_leaves_the_stored_result_id_as_it_was() {
        let mut plugin = plugin();
        let buffer = buffer("one\n");
        let asked_at = document_version(buffer.history().mutation_epoch()) - 1;

        plugin.fold_report(&reported(asked_at, full("r2", "stale")), Some(&buffer));

        assert_eq!(
            compared_against(&plugin).as_deref(),
            Some("r1"),
            "r2 was never drawn, so the server must not be allowed to answer `Unchanged` about it"
        );
    }

    #[test]
    fn an_unchanged_report_the_buffer_has_moved_past_is_not_compared_against_either() {
        let mut plugin = plugin();
        let buffer = buffer("one\n");
        let asked_at = document_version(buffer.history().mutation_epoch()) - 1;
        let report = Report::Unchanged { result_id: "r2".into() };

        assert_eq!(plugin.fold_report(&reported(asked_at, report), Some(&buffer)), None);

        assert_eq!(compared_against(&plugin).as_deref(), Some("r1"));
    }

    #[test]
    fn a_report_for_a_buffer_that_has_gone_leaves_the_stored_result_id_as_it_was() {
        let mut plugin = plugin();

        // Another buffer still holds the path, so the report is not dropped outright.
        track(&mut plugin, BufferId::new(2), PATH, vec![key("rust-analyzer")]);
        assert_eq!(
            drawn(plugin.fold_report(&reported(0, full("r2", "orphaned")), None)),
            [] as [&str; 0]
        );

        assert_eq!(compared_against(&plugin).as_deref(), Some("r1"), "nothing drew r2");
    }

    #[test]
    fn a_report_for_a_file_no_buffer_holds_any_more_is_dropped_whole() {
        let mut plugin = plugin();
        let buffer = buffer("one\n");
        let asked_at = document_version(buffer.history().mutation_epoch());
        // The last buffer on this path closed while the server worked.
        plugin.tracked.remove(&BUFFER);

        let report = reported(asked_at, full("r2", "too late"));
        let to_draw = plugin.fold_report(&report, Some(&buffer));

        assert_eq!(to_draw, None);
        assert_eq!(compared_against(&plugin).as_deref(), Some("r1"), "nothing drew r2");
        assert_eq!(replayed(&plugin), ["what r1 said"], "and nothing stored it");
    }

    #[test]
    fn a_stale_report_is_not_drawn_on_the_buffer_that_asked() {
        let mut plugin = plugin();
        let buffer = buffer("one\n");
        let asked_at = document_version(buffer.history().mutation_epoch()) - 1;

        let report = reported(asked_at, full("r2", "stale"));
        let to_draw = plugin.fold_report(&report, Some(&buffer));

        assert_eq!(to_draw, None, "the buffer has text this report never saw");
    }

    #[test]
    fn a_stale_report_is_still_the_servers_latest_word_about_the_file() {
        let mut plugin = plugin();
        let buffer = buffer("one\n");
        let asked_at = document_version(buffer.history().mutation_epoch()) - 1;

        plugin.fold_report(&reported(asked_at, full("r2", "stale")), Some(&buffer));

        assert_eq!(
            replayed(&plugin),
            ["stale"],
            "nearer the truth than what it replaces, and another buffer on this path may be at \
             the older text"
        );
    }

    #[test]
    fn a_fresh_report_is_drawn_and_recorded_both_ways() {
        let mut plugin = plugin();
        let buffer = buffer("one\n");
        let asked_at = document_version(buffer.history().mutation_epoch());

        let report = reported(asked_at, full("r2", "fresh"));
        let to_draw = plugin.fold_report(&report, Some(&buffer));

        assert_eq!(drawn(to_draw), ["fresh"]);
        assert_eq!(compared_against(&plugin).as_deref(), Some("r2"));
        assert_eq!(replayed(&plugin), ["fresh"]);
    }
}

#[cfg(test)]
mod tracker_tests {
    use gen_lsp_types::Message;
    use gen_lsp_types::Position;

    use super::*;

    fn named(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    fn at(line: u32, from: u32, to: u32) -> Range {
        Range { start: Position { line, character: from }, end: Position { line, character: to } }
    }

    fn wire(range: Range, message: &str) -> gen_lsp_types::Diagnostic {
        gen_lsp_types::Diagnostic {
            range,
            severity: Some(DiagnosticSeverity::Error),
            message: Message::String(message.to_string()),
            ..gen_lsp_types::Diagnostic::default()
        }
    }

    #[test]
    fn a_diagnostic_goes_back_to_its_server_as_it_was_published() {
        let published = serde_json::json!({
            "range": { "start": { "line": 0, "character": 7 }, "end": { "line": 0, "character": 9 } },
            "message": "`os` imported but unused",
            "data": { "fix": "remove" },
            "tags": [1],
            "codeDescription": { "href": "https://docs.astral.sh/ruff/rules/unused-import" },
            "relatedInformation": [{
                "location": {
                    "uri": "file:///w/a.py",
                    "range": { "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 2 } },
                },
                "message": "also here",
            }],
        });
        let diagnostic: gen_lsp_types::Diagnostic =
            serde_json::from_value(published.clone()).expect("read");

        assert_eq!(serde_json::to_value(&diagnostic).expect("written"), published);
    }

    /// A range that runs from one line to another.
    fn span(from: (u32, u32), to: (u32, u32)) -> Range {
        Range {
            start: Position { line: from.0, character: from.1 },
            end: Position { line: to.0, character: to.1 },
        }
    }

    fn holding(diagnostics: &[gen_lsp_types::Diagnostic]) -> Tracker {
        let mut tracker = Tracker::default();
        tracker.record(Path::new("/w/a.rs"), &Reporter::pushed_by(named("rustc")), diagnostics);
        tracker
    }

    fn over(tracker: &Tracker, range: Range) -> Vec<String> {
        tracker
            .over(Path::new("/w/a.rs"), range)
            .into_iter()
            .map(|diagnostic| message_text(&diagnostic.message).to_string())
            .collect()
    }

    #[test]
    fn a_range_picks_up_the_diagnostics_it_touches() {
        let tracker = holding(&[
            wire(at(0, 0, 3), "ending just before"),
            wire(at(0, 0, 4), "ending exactly at the start"),
            wire(at(0, 6, 10), "overlapping"),
            wire(at(0, 12, 16), "starting exactly at the end"),
            wire(at(0, 13, 20), "starting just after"),
        ]);

        let mut found = over(&tracker, at(0, 4, 12));
        found.sort();
        assert_eq!(
            found,
            ["ending exactly at the start", "overlapping", "starting exactly at the end"]
        );
    }

    #[test]
    fn an_empty_range_still_finds_what_it_sits_inside() {
        let tracker = holding(&[wire(at(3, 2, 9), "here"), wire(at(4, 2, 9), "next line")]);

        assert_eq!(over(&tracker, at(3, 5, 5)), ["here"]);
        assert!(over(&tracker, at(9, 0, 0)).is_empty());
    }

    #[test]
    fn a_range_spanning_lines_is_not_compared_by_character() {
        let tracker = holding(&[wire(at(1, 40, 50), "late on line one")]);

        assert_eq!(over(&tracker, span((1, 45), (2, 2))), ["late on line one"]);
        assert!(over(&tracker, span((2, 0), (3, 90))).is_empty());
    }

    #[test]
    fn a_closed_file_is_forgotten_along_with_what_its_servers_compared_against() {
        let mut tracker = holding(&[wire(at(0, 0, 1), "boom")]);
        let server = ServerKey { name: "rustc".into(), root: PathBuf::from("/w") };
        tracker.compared_against(&server, Path::new("/w/a.rs"), Some("r1"));
        tracker.compared_against(&server, Path::new("/w/b.rs"), Some("r2"));

        tracker.forget_file(Path::new("/w/a.rs"));

        assert_eq!(tracker.stored(Path::new("/w/a.rs")).count(), 0);
        assert_eq!(tracker.result_id(&server, Path::new("/w/a.rs")), None);
        assert_eq!(tracker.result_id(&server, Path::new("/w/b.rs")), Some("r2"));
    }
}

#[cfg(test)]
mod pull_tests {
    use keydo_core::buffer::events::BufferOpened;
    use ropey::Rope;

    use crate::Held;
    use crate::servers::Outbound;
    use crate::sync_tests::Serving;
    use crate::wire::capabilities::Capabilities;

    #[test]
    fn a_pull_names_the_registered_identifier_and_the_last_result() {
        let mut serving = Serving::new("fn main() {}\n");
        let (server, buffer_id) = (serving.server.clone(), serving.buffer_id());
        let caps = Capabilities {
            pull_diagnostics: true,
            diagnostic_identifier: Some("rust-analyzer".into()),
            ..Capabilities::default()
        };
        serving.plugged.plugin().capabilities.insert(server.clone(), caps);
        serving.deliver::<BufferOpened>(buffer_id);
        while serving.received.try_recv().is_ok() {}
        let plugin = serving.plugged.plugin();
        let path = plugin.tracked[&buffer_id].path.clone();
        plugin.diagnostics.compared_against(&server, &path, Some("r1"));

        serving.stage.handle_windowless(|ctx| plugin.pull_diagnostics(buffer_id, ctx));

        let Ok(Outbound::Request { method, params, .. }) = serving.received.try_recv() else {
            panic!("a pull went out");
        };
        assert_eq!(method, "textDocument/diagnostic");
        assert_eq!(params["identifier"], "rust-analyzer");
        assert_eq!(params["previousResultId"], "r1");
    }

    #[test]
    fn diagnostics_are_not_asked_for_text_the_servers_have_not_been_told_of() {
        let mut serving = Serving::new("fn main() {}\n");
        let (server, buffer_id) = (serving.server.clone(), serving.buffer_id());
        let caps = Capabilities { pull_diagnostics: true, ..Capabilities::default() };
        serving.plugged.plugin().capabilities.insert(server, caps);
        serving.deliver::<BufferOpened>(buffer_id);
        while serving.received.try_recv().is_ok() {}
        let plugin = serving.plugged.plugin();
        let path = plugin.tracked[&buffer_id].path.clone();
        let behind = Held { text: Rope::from_str("fn mai() {}\n"), version: 0 };
        plugin.sent.insert(path, behind);

        serving.stage.handle_windowless(|ctx| plugin.pull_diagnostics(buffer_id, ctx));

        assert!(serving.received.try_recv().is_err(), "nothing asked");
        assert!(plugin.diagnostics.take_due().contains(&buffer_id), "asked once told");
    }
}
