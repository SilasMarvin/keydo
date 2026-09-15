//! Diagnostics: the wire shapes, the mark namespace they live in, the events that carry them
//! from a server task to the main loop, and everything the client holds between them.
//!
//! Servers both push diagnostics and answer `textDocument/diagnostic` when asked; both end up
//! in the same marks. [`Tracker`] is what the hub holds: the last thing each stream said, what
//! each server compared against, and which buffers are waiting to be asked at the next quiet
//! moment.

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::Buffer;
use keydo_core::context::KeydoContext;
use keydo_core::event::KeydoEvent;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::theme::Theme;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::LspPlugin;
use crate::position;
use crate::position::Range;
use crate::server::RequestFailed;
use crate::status::ServerKey;

/// LSP `DiagnosticSeverity`. Ordered by how loudly it should be shown, so `min` picks the
/// severity a line is reported at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

impl Severity {
    /// The theme key for this severity's inline style.
    pub fn theme_key(self) -> &'static str {
        match self {
            Self::Error => "diagnostic.error",
            Self::Warning => "diagnostic.warning",
            Self::Information => "diagnostic.info",
            Self::Hint => "diagnostic.hint",
        }
    }

    /// The colour to draw this severity in where a foreground is what is wanted — a gutter
    /// sign, a message line.
    ///
    /// Themes style `diagnostic.*` for inline use: a curl under the text, often with no
    /// foreground at all, so the underline's colour stands in before the severity's own.
    pub fn color(self, theme: &Theme) -> Color {
        theme
            .try_get(self.theme_key())
            .and_then(|style| style.fg.or(style.underline_color))
            .unwrap_or(match self {
                Self::Error => Color::Red,
                Self::Warning => Color::Yellow,
                Self::Information => Color::Blue,
                Self::Hint => Color::Cyan,
            })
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

impl TryFrom<u8> for Severity {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, String> {
        match value {
            1 => Ok(Self::Error),
            2 => Ok(Self::Warning),
            3 => Ok(Self::Information),
            4 => Ok(Self::Hint),
            other => Err(format!("{other} is not a diagnostic severity")),
        }
    }
}

/// One diagnostic as it arrives, positions still in LSP coordinates.
///
/// Serializable too: a code action request carries back the diagnostics the client already
/// holds, and the server expects them in the shape it sent. Absent optional fields are left out
/// rather than sent as null, which on the wire is a different thing.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WireDiagnostic {
    pub range: Range,
    /// Absent means "the client decides"; the spec's own fallback is an error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// A number for rustc lints, a string for clippy's. Rendered, never matched on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishDiagnosticsParams {
    pub uri: String,
    /// Read one at a time: one item the client cannot read — an unknown severity, a `code` in
    /// a shape serde does not expect — must not discard every other diagnostic in the file and
    /// leave the user looking at a clean file that is not clean.
    #[serde(deserialize_with = "each_readable")]
    pub diagnostics: Vec<WireDiagnostic>,
    /// The document version these were computed against, when the server echoes it back.
    /// Optional in the protocol, so its absence means "no idea", not "current".
    #[serde(default)]
    pub version: Option<i64>,
}

/// Which stream a set of diagnostics arrived on: a server, and the channel it used.
///
/// One server answers on both channels with different things — rust-analyzer pushes what
/// `cargo check` found and serves its own analysis of the unsaved buffer when asked. Each set
/// is complete only for its own channel, so replacing one must not touch the other.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Provider {
    /// The whole identity, not the name: two projects open at once run two servers under one
    /// name, and each would otherwise clear the other's diagnostics for a file they share.
    pub server: ServerKey,
    pub channel: Channel,
}

/// The two ways diagnostics arrive from one server.
///
/// The channel keeps them apart rather than the `identifier` a server declares for
/// `textDocument/diagnostic`: that is optional, and a server serving diagnostics without one
/// would otherwise be indistinguishable from itself pushing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Channel {
    Pushed,
    Pulled(Option<String>),
}

impl Provider {
    /// The channel a server pushes on, which the protocol leaves unnamed.
    pub fn pushed_by(server: ServerKey) -> Self {
        Self { server, channel: Channel::Pushed }
    }

    /// The channel a server answers `textDocument/diagnostic` on, under whatever namespace it
    /// declared for it.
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
    /// Where it came from, so a republish replaces that stream and leaves every other alone.
    pub provider: Provider,
    /// `source` and `code` joined for display, e.g. `rustc(E0308)`.
    pub origin: Option<String>,
}

impl Diagnostic {
    pub fn from_wire(wire: WireDiagnostic, provider: &Provider) -> Self {
        let code = wire.code.map(|code| match code {
            Value::String(text) => text,
            other => other.to_string(),
        });
        let origin = match (wire.source, code) {
            (Some(source), Some(code)) => Some(format!("{source}({code})")),
            (Some(source), None) => Some(source),
            (None, Some(code)) => Some(code),
            (None, None) => None,
        };
        Self {
            severity: wire.severity.unwrap_or(Severity::Error),
            message: wire.message,
            provider: provider.clone(),
            origin,
        }
    }

    /// The first line of the message with the origin appended, for where there is room for one
    /// row.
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
        MarkOptions {
            // Delete a diagnostic's text and it has nothing left to point at: hide it rather
            // than let it collapse to a point and re-widen onto whatever is now adjacent. Undo
            // brings the text and the diagnostic back together.
            invalidate: true,
            ..MarkOptions::default()
        }
    }
}

/// Diagnostics from one server for one file, dispatched from the server's task.
pub struct DiagnosticsPublished;

pub struct PublishedDiagnostics {
    /// A push names no channel of its own; [`Provider::pushed_by`] is what makes it one.
    pub server: ServerKey,
    pub path: PathBuf,
    pub diagnostics: Vec<WireDiagnostic>,
    /// What the server had when it computed these, if it said.
    pub version: Option<i64>,
}

impl KeydoEvent for DiagnosticsPublished {
    type Scope = keydo_core::event::Global;
    type Payload = PublishedDiagnostics;
}

/// Drops the items that cannot be read rather than failing the whole list.
fn each_readable<'de, D>(deserializer: D) -> Result<Vec<WireDiagnostic>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let items = Vec::<Value>::deserialize(deserializer)?;
    Ok(readable(items))
}

/// The diagnostics in `items` this client understands.
pub fn readable(items: Vec<Value>) -> Vec<WireDiagnostic> {
    items
        .into_iter()
        .filter_map(|item| match serde_json::from_value::<WireDiagnostic>(item) {
            Ok(diagnostic) => Some(diagnostic),
            Err(source) => {
                tracing::debug!("skipping an unreadable diagnostic: {source}");
                None
            }
        })
        .collect()
}

/// A server said what it knows may have gone out of date, so it should be asked again.
pub struct DiagnosticsStale;

impl KeydoEvent for DiagnosticsStale {
    type Scope = keydo_core::event::Global;
    type Payload = StaleDiagnostics;
}

pub struct StaleDiagnostics {
    pub server: String,
    pub root: PathBuf,
}

/// A server answered a `textDocument/diagnostic` request.
pub struct DiagnosticsReported;

impl KeydoEvent for DiagnosticsReported {
    type Scope = keydo_core::event::Global;
    type Payload = ReportedDiagnostics;
}

pub struct ReportedDiagnostics {
    /// The pull channel, which is a different set from what the same server pushes.
    pub provider: Provider,
    pub path: PathBuf,
    /// The buffer this was asked about: a pull is a question about one buffer's text, and two
    /// views of one path do not have to hold the same text.
    pub buffer_id: BufferId,
    /// The mutation epoch that buffer was at when the question went out. A report carries no
    /// version of its own, so this is the only thing a stale answer can be caught by.
    pub asked_at: i64,
    pub report: Report,
}

/// A `DocumentDiagnosticReport`, the answer to `textDocument/diagnostic`.
///
/// Two shapes: `full`, which carries the diagnostics, and `unchanged`, which says "the same as
/// last time you asked". The result id names what the server compared against, and is handed
/// back on the next request so it can answer `unchanged` again.
#[derive(Debug, Clone, PartialEq)]
pub enum Report {
    Full { result_id: Option<String>, diagnostics: Vec<WireDiagnostic> },
    Unchanged { result_id: String },
}

impl Report {
    pub fn from_wire(result: &Value) -> Option<Self> {
        let result_id = result.get("resultId").and_then(Value::as_str).map(ToString::to_string);
        match result.get("kind").and_then(Value::as_str) {
            Some("unchanged") => Some(Self::Unchanged { result_id: result_id? }),
            // `full` is the default when a server omits the kind.
            _ => {
                let Some(Value::Array(items)) = result.get("items") else {
                    return None;
                };
                Some(Self::Full { result_id, diagnostics: readable(items.clone()) })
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

/// What the client holds about diagnostics between a server saying something and a buffer
/// showing it.
#[derive(Default)]
pub struct Tracker {
    /// The last thing each stream said about a file. A server publishes once per change, not
    /// once per reader, so without this a buffer that opens an already-diagnosed file sits
    /// undecorated until the next edit. Keyed by provider, not by server name: one server's two
    /// channels are two sets, each complete only for itself.
    published: HashMap<PathBuf, HashMap<Provider, Vec<WireDiagnostic>>>,
    /// Buffers edited since the last quiet moment, waiting to be asked about. Only servers that
    /// serve `textDocument/diagnostic` use this; the rest push without being asked.
    pulls_due: HashSet<BufferId>,
    /// The last `resultId` each server gave for a file, handed back so it can answer
    /// "unchanged" rather than resending a whole file's diagnostics.
    result_ids: HashMap<ServerKey, HashMap<PathBuf, String>>,
}

impl Tracker {
    /// What every stream last said about `path`, for a buffer that opens it later.
    pub fn stored(&self, path: &Path) -> impl Iterator<Item = (&Provider, &[WireDiagnostic])> {
        self.published
            .get(path)
            .into_iter()
            .flatten()
            .map(|(provider, diagnostics)| (provider, diagnostics.as_slice()))
    }

    /// The diagnostics held for `path` that touch `range`.
    ///
    /// Read from the last publish rather than from the buffer's marks: a code action has to
    /// hand the server back what it sent, and the marks have been through
    /// `Diagnostic::from_wire`.
    pub fn over(&self, path: &Path, range: position::Range) -> Vec<WireDiagnostic> {
        let Some(streams) = self.published.get(path) else {
            return Vec::new();
        };
        let at = |position: position::Position| (position.line, position.character);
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

    /// Replaces what `provider` last said about `path`, leaving every other stream alone.
    fn record(&mut self, path: &Path, provider: &Provider, diagnostics: &[WireDiagnostic]) {
        self.published
            .entry(path.to_path_buf())
            .or_default()
            .insert(provider.clone(), diagnostics.to_vec());
    }

    /// Notes that this buffer should be asked about at the next quiet moment.
    pub fn due(&mut self, buffer_id: BufferId) {
        self.pulls_due.insert(buffer_id);
    }

    fn extend_due(&mut self, buffer_ids: impl IntoIterator<Item = BufferId>) {
        self.pulls_due.extend(buffer_ids);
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
    /// Positions resolve against each rope as it is *now*: a buffer may have moved on since
    /// the server diagnosed it, and marks take it from there.
    pub(crate) fn on_diagnostics_published(
        &mut self,
        published: &PublishedDiagnostics,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let buffer_ids = self.buffers_for_path(&published.path);
        if buffer_ids.is_empty() {
            // Diagnostics for a file no buffer holds — a dependency, or a closed tab.
            tracing::debug!(
                server = %published.server.name,
                "diagnostics for an untracked file: {}",
                published.path.display()
            );
            return Ok(());
        }

        // Kept so a buffer that opens this file later starts out decorated. Only for paths a
        // buffer holds, which is what bounds this map.
        let provider = Provider::pushed_by(published.server.clone());
        self.diagnostics.record(&published.path, &provider, &published.diagnostics);

        for buffer_id in buffer_ids {
            let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
                continue;
            };
            if is_stale(&buffer_arc.read(), published.version) {
                // These coordinates mean something else now. The server already has the newer
                // version and will publish against it.
                tracing::debug!(
                    server = %published.server.name,
                    "dropping diagnostics for version {:?}; the buffer has moved on",
                    published.version
                );
                continue;
            }
            let resolved = apply(&mut buffer_arc.write(), &provider, &published.diagnostics);
            tracing::debug!(
                server = %published.server.name,
                "{} of {} diagnostics resolved into marks",
                resolved,
                published.diagnostics.len()
            );
        }
        Ok(())
    }

    /// Asks for diagnostics once the editing stops, rather than on every keystroke.
    pub(crate) fn on_idle(&mut self, _payload: &(), ctx: &mut dyn KeydoContext) -> PluginResult {
        for buffer_id in self.diagnostics.take_due() {
            self.pull_diagnostics(buffer_id, ctx);
        }
        Ok(())
    }

    /// Asks every attached server that serves diagnostics about one buffer.
    fn pull_diagnostics(&mut self, buffer_id: BufferId, ctx: &mut dyn KeydoContext) {
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return;
        };
        let uri = tracked.uri.clone();
        let path = tracked.path.clone();
        let servers = tracked.servers.clone();
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return;
        };
        let asked_at = buffer_arc.read().history.mutation_epoch() as i64;
        let dispatch = ctx.dispatch().clone();
        for attached in servers {
            let Some(caps) = self.capabilities.get(&attached).filter(|caps| caps.pull_diagnostics)
            else {
                continue;
            };
            let provider =
                Provider::pulled_from(attached.clone(), caps.diagnostic_identifier.clone());
            let mut params = serde_json::json!({ "textDocument": { "uri": uri } });
            if let Some(previous) = self.diagnostics.result_id(&attached, &path) {
                params["previousResultId"] = Value::String(previous.to_string());
            }
            let dispatch = dispatch.clone();
            let server = attached.name.clone();
            let path = path.clone();
            let id = self.servers.next_request_id();
            self.servers.request(
                &attached,
                id,
                "textDocument/diagnostic",
                params,
                Box::new(move |answer| {
                    let result = match answer {
                        Ok(result) => result,
                        // Left alone, deliberately. A server busy indexing refuses for as
                        // long as it is busy, and asking again on the next quiet moment is
                        // asking four times a second for a minute — each refusal re-queueing
                        // every buffer it holds. Becoming ready is what queues them instead.
                        Err(failure) if failure.worth_asking_again() => {
                            tracing::debug!(%server, "diagnostics refused for now: {failure}");
                            return;
                        }
                        Err(RequestFailed::Cancelled) => return,
                        Err(failure) => {
                            tracing::warn!(%server, "diagnostics failed: {failure}");
                            return;
                        }
                    };
                    let Some(report) = Report::from_wire(&result) else { return };
                    dispatch.dispatch_event::<DiagnosticsReported>(ReportedDiagnostics {
                        provider,
                        path,
                        buffer_id,
                        asked_at,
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
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        if self.buffers_for_path(&reported.path).is_empty() {
            // The buffer closed while the server worked. Recording it would leave an entry
            // nothing removes, and replay it the next time the file is opened.
            return Ok(());
        }
        {
            // A report with no id of its own supersedes whatever the stored one described:
            // handing that back would ask the server to compare against something it replaced.
            self.diagnostics.compared_against(
                &reported.provider.server,
                &reported.path,
                reported.report.result_id(),
            );
        }

        let Report::Full { diagnostics, .. } = &reported.report else {
            // "Unchanged": what is on screen is still right.
            return Ok(());
        };
        self.diagnostics.record(&reported.path, &reported.provider, diagnostics);
        let Some(buffer_arc) = ctx.buffers().get(reported.buffer_id) else {
            return Ok(());
        };
        if is_stale(&buffer_arc.read(), Some(reported.asked_at)) {
            tracing::debug!(
                server = %reported.provider.server.name,
                "dropping diagnostics asked for at version {}; the buffer has moved on",
                reported.asked_at
            );
            return Ok(());
        }
        let resolved = apply(&mut buffer_arc.write(), &reported.provider, diagnostics);
        tracing::debug!(
            server = %reported.provider.server.name,
            "{} of {} diagnostics resolved into marks",
            resolved,
            diagnostics.len()
        );
        Ok(())
    }

    /// Re-asks a server that said its answers may have gone stale.
    pub(crate) fn on_diagnostics_stale(&mut self, stale: &StaleDiagnostics) -> PluginResult {
        let attached = ServerKey { name: stale.server.clone(), root: stale.root.clone() };
        // What the server compared against is gone, so ask for everything afresh.
        self.diagnostics.forget_comparisons(&attached);
        self.ask_again(&attached);
        Ok(())
    }

    /// Queues every buffer this server holds, at the next quiet moment rather than right now:
    /// whatever prompted this — a build finishing, a server finally becoming ready — arrives
    /// in a burst.
    pub(crate) fn ask_again(&mut self, attached: &ServerKey) {
        let due: Vec<BufferId> = self
            .tracked
            .iter()
            .filter(|(_, tracked)| tracked.servers.contains(attached))
            .map(|(buffer_id, _)| *buffer_id)
            .collect();
        self.diagnostics.extend_due(due);
    }
}

/// Whether a publish describes text the buffer no longer has.
///
/// A server that does not echo the version leaves nothing to compare and is believed: refusing
/// everything from one would mean showing nothing at all.
pub fn is_stale(buffer: &Buffer, published: Option<i64>) -> bool {
    let Some(published) = published else {
        return false;
    };
    published < buffer.history.mutation_epoch() as i64
}

/// Resolves `diagnostics` against the buffer's current text and replaces `provider`'s marks
/// with them, leaving every other stream's marks alone. Returns how many resolved: a range
/// naming a line the buffer no longer has is stale past saving, and is dropped rather than
/// clamped.
pub fn apply(buffer: &mut Buffer, provider: &Provider, diagnostics: &[WireDiagnostic]) -> usize {
    let text = buffer.rope.slice(..);
    let resolved: Vec<_> = diagnostics
        .iter()
        .filter_map(|wire| {
            let chars = position::range_to_chars(text, wire.range)?;
            Some((
                // A mark's range is char offsets; the wire's `Range` is UTF-16 positions.
                keydo_stdx::range::Range { start: chars.start, end: chars.end },
                Diagnostic::from_wire(wire.clone(), provider),
            ))
        })
        .collect();

    let count = resolved.len();
    let tree = buffer.marks.get_mut::<Diagnostics>();
    tree.retain(|_, diagnostic| &diagnostic.provider != provider);
    tree.extend(resolved);
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server key for a name, where the root is not what the test is about.
    fn named(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    fn wire(json: Value) -> WireDiagnostic {
        serde_json::from_value(json).expect("a diagnostic")
    }

    #[test]
    fn severity_maps_from_its_wire_number() {
        let diagnostic = wire(serde_json::json!({
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 1 } },
            "severity": 2,
            "message": "unused",
        }));
        assert_eq!(diagnostic.severity, Some(Severity::Warning));
    }

    #[test]
    fn a_missing_severity_is_treated_as_an_error() {
        let diagnostic = wire(serde_json::json!({
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 1 } },
            "message": "boom",
        }));
        assert_eq!(
            Diagnostic::from_wire(diagnostic, &Provider::pushed_by(named("rust-analyzer")))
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
            Diagnostic::from_wire(diagnostic, &Provider::pushed_by(named("rust-analyzer")));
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
            Diagnostic::from_wire(diagnostic, &Provider::pushed_by(named("x"))).origin.as_deref(),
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
            Diagnostic::from_wire(diagnostic, &Provider::pushed_by(named("x"))).label(),
            "expected `i32`"
        );
    }

    #[test]
    fn a_diagnostic_hides_when_its_text_is_deleted_but_survives_undo() {
        // `invalidate` stops a diagnostic whose span was deleted from collapsing to a point
        // and re-widening; `undo_restore` brings it back with the text.
        let options = Diagnostics::defaults();
        assert!(options.invalidate);
        assert!(options.undo_restore);
    }

    #[test]
    fn a_push_and_a_nameless_pull_from_one_server_are_different_channels() {
        let server = "gopls";

        assert_ne!(Provider::pushed_by(named(server)), Provider::pulled_from(named(server), None));
        assert_ne!(
            Provider::pulled_from(named(server), None),
            Provider::pulled_from(named(server), Some("gopls".into()))
        );
    }

    #[test]
    fn unpublishing_a_file_parses_as_an_empty_list() {
        let params: PublishDiagnosticsParams = serde_json::from_value(serde_json::json!({
            "uri": "file:///tmp/a.rs",
            "diagnostics": [],
        }))
        .expect("params");
        assert!(params.diagnostics.is_empty());
    }
}

#[cfg(test)]
mod apply_tests {
    use keydo_core::buffer::core::Buffer;
    use ropey::Rope;

    use super::*;
    use crate::position::Position;

    /// A server key for a name, where the root is not what the test is about.
    fn named(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    fn buffer(text: &str) -> Buffer {
        Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer")
    }

    fn wire(line: usize, message: &str) -> WireDiagnostic {
        WireDiagnostic {
            range: Range {
                start: Position { line, character: 0 },
                end: Position { line, character: 3 },
            },
            severity: Some(Severity::Error),
            message: message.to_string(),
            source: None,
            code: None,
        }
    }

    fn messages(buffer: &mut Buffer) -> Vec<String> {
        let tree = buffer.marks.get_mut::<Diagnostics>();
        let ids: Vec<_> = tree.iter().map(|mark| mark.id).collect();
        ids.into_iter()
            .filter_map(|id| tree.payload(id).map(|diagnostic| diagnostic.message.clone()))
            .collect()
    }

    #[test]
    fn diagnostics_for_a_version_the_buffer_has_passed_are_dropped() {
        let buffer = buffer("one\n");
        let epoch = buffer.history.mutation_epoch() as i64;

        assert!(is_stale(&buffer, Some(epoch - 1)), "older than the buffer");
        assert!(!is_stale(&buffer, Some(epoch)), "exactly what the buffer has");
        assert!(!is_stale(&buffer, Some(epoch + 1)), "newer than we know about, so not stale");
    }

    #[test]
    fn a_server_that_names_no_version_is_believed() {
        let buffer = buffer("one\n");

        assert!(!is_stale(&buffer, None));
    }

    /// Two projects open at once run two servers under one name. A file both have something
    /// to say about must not have one of them clear the other's marks.
    #[test]
    fn one_name_at_two_roots_is_two_providers() {
        let mut buffer = buffer("one\ntwo\n");
        let here = ServerKey { name: "rust-analyzer".into(), root: PathBuf::from("/a") };
        let there = ServerKey { name: "rust-analyzer".into(), root: PathBuf::from("/b") };

        apply(&mut buffer, &Provider::pushed_by(here), &[wire(0, "from /a")]);
        apply(&mut buffer, &Provider::pushed_by(there), &[wire(1, "from /b")]);

        let mut held = messages(&mut buffer);
        held.sort();
        assert_eq!(held, ["from /a", "from /b"]);
    }

    #[test]
    fn a_stored_publish_decorates_a_buffer_that_opens_later() {
        let mut buffer = buffer("one\ntwo\n");
        let stored = vec![wire(0, "first"), wire(1, "second")];

        assert_eq!(apply(&mut buffer, &Provider::pushed_by(named("rust-analyzer")), &stored), 2);
        assert_eq!(messages(&mut buffer), ["first", "second"]);
    }

    #[test]
    fn a_publish_replaces_only_its_own_servers_marks() {
        let mut buffer = buffer("one\ntwo\n");
        apply(&mut buffer, &Provider::pushed_by(named("rust-analyzer")), &[wire(0, "rust")]);
        apply(&mut buffer, &Provider::pushed_by(named("typos")), &[wire(1, "typo")]);

        apply(&mut buffer, &Provider::pushed_by(named("rust-analyzer")), &[wire(0, "rust again")]);

        let mut found = messages(&mut buffer);
        found.sort();
        assert_eq!(found, ["rust again", "typo"]);
    }

    /// rust-analyzer answers a pull with its own analysis and pushes what `cargo check` found,
    /// both under its own name.
    #[test]
    fn a_pull_and_a_push_from_one_server_do_not_erase_each_other() {
        // A server that declares no identifier is the case a name-only key cannot tell apart
        // from that server's own pushes.
        for identifier in [Some("rust-analyzer".to_string()), None] {
            let mut buffer = buffer("one\ntwo\n");
            let pushed = Provider::pushed_by(named("rust-analyzer"));
            let pulled = Provider::pulled_from(named("rust-analyzer"), identifier.clone());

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
            apply(&mut buffer, &Provider::pushed_by(named("rust-analyzer")), &[wire(9, "gone")]),
            0
        );
        assert!(messages(&mut buffer).is_empty());
    }
}

#[cfg(test)]
mod readable_tests {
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
        // Severity 0 is not a severity; 1 and 2 are error and warning.
        let items = vec![item("first", 1), item("nonsense", 0), item("third", 2)];

        let kept = readable(items);

        let messages: Vec<&str> = kept.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(messages, ["first", "third"]);
    }

    #[test]
    fn a_publish_reads_the_diagnostics_it_can() {
        let params: PublishDiagnosticsParams = serde_json::from_value(json!({
            "uri": "file:///w/a.rs",
            "diagnostics": [item("kept", 1), item("dropped", 99)],
        }))
        .expect("the publish itself is readable");

        assert_eq!(params.diagnostics.len(), 1);
        assert_eq!(params.diagnostics[0].message, "kept");
    }

    #[test]
    fn a_pulled_report_reads_the_diagnostics_it_can() {
        let result = json!({ "kind": "full", "items": [item("kept", 1), item("dropped", 0)] });

        let Some(Report::Full { diagnostics, .. }) = Report::from_wire(&result) else {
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

        let Some(Report::Full { result_id, diagnostics }) = Report::from_wire(&result) else {
            panic!("expected a full report");
        };
        assert_eq!(result_id.as_deref(), Some("r1"));
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "bad");
    }

    #[test]
    fn a_report_with_no_kind_is_full() {
        let result = json!({ "items": [item("bad")] });

        assert!(matches!(Report::from_wire(&result), Some(Report::Full { .. })));
    }

    #[test]
    fn an_unchanged_report_carries_only_its_id() {
        let result = json!({ "kind": "unchanged", "resultId": "r2" });

        let report = Report::from_wire(&result).expect("a report");

        assert_eq!(report, Report::Unchanged { result_id: "r2".into() });
        assert_eq!(report.result_id(), Some("r2"));
    }

    #[test]
    fn something_that_is_not_a_report_is_not_read_as_one() {
        assert_eq!(Report::from_wire(&Value::Null), None);
        assert_eq!(Report::from_wire(&json!({ "kind": "unchanged" })), None);
    }
}

#[cfg(test)]
mod tracker_tests {
    use super::*;
    use crate::position::Position;

    /// A server key for a name, where the root is not what the test is about.
    fn named(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    fn at(line: usize, from: usize, to: usize) -> Range {
        Range { start: Position { line, character: from }, end: Position { line, character: to } }
    }

    fn wire(range: Range, message: &str) -> WireDiagnostic {
        WireDiagnostic {
            range,
            severity: Some(Severity::Error),
            message: message.to_string(),
            source: None,
            code: None,
        }
    }

    /// A range that runs from one line to another, which `at` cannot spell.
    fn span(from: (usize, usize), to: (usize, usize)) -> Range {
        Range {
            start: Position { line: from.0, character: from.1 },
            end: Position { line: to.0, character: to.1 },
        }
    }

    fn holding(diagnostics: &[WireDiagnostic]) -> Tracker {
        let mut tracker = Tracker::default();
        tracker.record(Path::new("/w/a.rs"), &Provider::pushed_by(named("rustc")), diagnostics);
        tracker
    }

    fn over(tracker: &Tracker, range: Range) -> Vec<String> {
        tracker
            .over(Path::new("/w/a.rs"), range)
            .into_iter()
            .map(|diagnostic| diagnostic.message)
            .collect()
    }

    /// Touching at an edge counts; sitting next to it does not.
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

    /// A cursor with nothing selected is an empty range.
    #[test]
    fn an_empty_range_still_finds_what_it_sits_inside() {
        let tracker = holding(&[wire(at(3, 2, 9), "here"), wire(at(4, 2, 9), "next line")]);

        assert_eq!(over(&tracker, at(3, 5, 5)), ["here"]);
        assert!(over(&tracker, at(9, 0, 0)).is_empty());
    }

    /// Positions compare line first: a range ending early on a later line still covers a
    /// diagnostic that started late on an earlier one.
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
