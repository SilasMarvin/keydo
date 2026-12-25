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
mod tests;
