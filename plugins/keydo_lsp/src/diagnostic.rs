//! Diagnostics: the wire shapes, the mark namespace they live in, the events that carry them
//! from a server task to the main loop, and everything the client holds between them.
//!
//! Servers say what is wrong with a file two ways — pushing when they feel like it, and
//! answering when asked — and both end up in the same marks. [`Tracker`] is what the hub holds:
//! the last thing each stream said, what each server compared against, and which buffers are
//! waiting to be asked at the next quiet moment.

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
    /// Themes style `diagnostic.*` for inline use, which means a curl under the text and no
    /// foreground at all, so the underline's colour stands in when that is all one said. A
    /// theme that defines the key at all falls back to the severity's own colour, without
    /// which an error and a hint draw identically.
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

/// Back to the wire, so a diagnostic can be handed to a server as the context for a code
/// action: the protocol asks for the diagnostics the client already has, in the shape it sent
/// them.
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
/// Serializable as well as deserializable because a code action request carries the
/// diagnostics the client already holds, and the server expects them back as it sent them.
/// The absent fields are left out rather than sent as null: they are optional on the wire,
/// and a null is a different thing from a key that is not there.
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
    /// Read one at a time. A whole-collection deserialize means one item the client cannot
    /// read — an unknown severity, a `code` in a shape serde does not expect — discards every
    /// other diagnostic in the file, and the user sees a clean file that is not clean.
    #[serde(deserialize_with = "each_readable")]
    pub diagnostics: Vec<WireDiagnostic>,
    /// The document version these were computed against, when the server echoes it back.
    /// Optional in the protocol and not sent by every server, so its absence means "no idea",
    /// not "current".
    #[serde(default)]
    pub version: Option<i64>,
}

/// Which stream a set of diagnostics arrived on: a server, and the channel it used.
///
/// A server can answer on both channels at once, with different things. rust-analyzer pushes
/// what `cargo check` found — rustc's own wording, borrows, clippy — and serves its own
/// analysis of the unsaved buffer when asked. Each set is complete for its channel and says
/// nothing about the other, so replacing one must not touch the other.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Provider {
    pub server: String,
    pub channel: Channel,
}

/// The two ways diagnostics arrive from one server.
///
/// The channel is what keeps them apart, rather than the `identifier` a server declares for
/// `textDocument/diagnostic`: that is optional, and a server serving diagnostics without one
/// would otherwise be indistinguishable from itself pushing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Channel {
    Pushed,
    Pulled(Option<String>),
}

impl Provider {
    /// The channel a server pushes on, which the protocol leaves unnamed.
    pub fn pushed_by(server: &str) -> Self {
        Self { server: server.to_string(), channel: Channel::Pushed }
    }

    /// The channel a server answers `textDocument/diagnostic` on, under whatever namespace it
    /// declared for it.
    pub fn pulled_from(server: &str, identifier: Option<String>) -> Self {
        Self { server: server.to_string(), channel: Channel::Pulled(identifier) }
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
        let code = wire.code.as_ref().map(|code| match code {
            Value::String(text) => text.clone(),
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

    /// One line: what to show when there is room for a single row.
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
            // A diagnostic describes text. Delete all of it and the diagnostic no longer has
            // anything to point at, so hide it rather than let it collapse to a point and
            // re-widen onto whatever is adjacent. Undo brings both the text and it back.
            invalidate: true,
            // The rest of the defaults suit a diagnostic as they are: typing at either edge
            // does not widen the mark, and text typed inside it stays covered.
            ..MarkOptions::default()
        }
    }
}

/// Diagnostics from one server for one file, dispatched from the server's task.
pub struct DiagnosticsPublished;

pub struct PublishedDiagnostics {
    /// A push names no channel of its own; [`Provider::pushed_by`] is what makes it one.
    pub server: String,
    pub path: PathBuf,
    pub diagnostics: Vec<WireDiagnostic>,
    /// What the server had when it computed these, if it said.
    pub version: Option<i64>,
}

impl KeydoEvent for DiagnosticsPublished {
    type Scope = keydo_core::event::Global;
    type Payload = PublishedDiagnostics;
}

/// Keeps the diagnostics that can be read and drops the ones that cannot, one by one.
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
    /// The buffer this was asked about. A pull is a question about one buffer's text, so the
    /// answer belongs to that buffer and not to every buffer that happens to share its path —
    /// two views of one file do not have to hold the same text.
    pub buffer_id: BufferId,
    /// The version that buffer was at when the question went out. A report carries none of its
    /// own, so this is what tells an answer computed against text the buffer has left behind.
    pub asked_at: i64,
    pub report: Report,
}

/// A `DocumentDiagnosticReport`, the answer to `textDocument/diagnostic`.
///
/// Two shapes: `full`, which carries the diagnostics, and `unchanged`, which says "the same as
/// last time you asked" and carries none. The result id identifies what the server compared
/// against, and is handed back on the next request so it can answer `unchanged` again.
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
    /// The last thing each stream said about a file, by path then provider. A server publishes
    /// once per change, not once per reader, so a buffer that opens a file the server has
    /// already diagnosed would otherwise sit undecorated until the next edit.
    ///
    /// Keyed by provider rather than by server name because one server answers on two channels
    /// with different things, and each channel's set is complete only for itself.
    published: HashMap<PathBuf, HashMap<Provider, Vec<WireDiagnostic>>>,
    /// Buffers edited since the last quiet moment, waiting to be asked about. Only servers that
    /// serve `textDocument/diagnostic` use this; the rest push without being asked.
    pulls_due: HashSet<BufferId>,
    /// The last `resultId` each server gave for a file, handed back so it can answer
    /// "unchanged" rather than resending a whole file's diagnostics.
    result_ids: HashMap<(ServerKey, PathBuf), String>,
}

impl Tracker {
    /// What every stream last said about `path`, so a buffer that opens it starts out
    /// decorated: nothing on the wire would prompt another publish.
    pub fn stored(&self, path: &Path) -> impl Iterator<Item = (&Provider, &Vec<WireDiagnostic>)> {
        self.published.get(path).into_iter().flatten()
    }

    /// The diagnostics held for `path` that touch `range`.
    ///
    /// Read from the last publish rather than from the buffer's marks: what the server wants
    /// back is what it sent, and the marks have been through `Diagnostic::from_wire`. A buffer
    /// edited since then has moved the text under these ranges, which is the same staleness
    /// every client has here.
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
        self.result_ids.get(&(server.clone(), path.to_path_buf())).map(String::as_str)
    }

    /// Records what a server's next answer about `path` will be compared against.
    fn compared_against(&mut self, server: &ServerKey, path: &Path, result_id: Option<&str>) {
        let key = (server.clone(), path.to_path_buf());
        match result_id {
            Some(result_id) => self.result_ids.insert(key, result_id.to_string()),
            None => self.result_ids.remove(&key),
        };
    }

    /// Lets go of a file no buffer holds any more. What a result id described belongs to the
    /// server that minted it, and this file is not something either side is looking at.
    pub fn forget_file(&mut self, path: &Path) {
        self.published.remove(path);
        self.result_ids.retain(|(_, held), _| held != path);
    }

    /// Lets go of what a server that has gone was comparing against.
    pub fn forget_comparisons(&mut self, server: &ServerKey) {
        self.result_ids.retain(|(held, _), _| held != server);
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
                server = %published.server,
                "diagnostics for an untracked file: {}",
                published.path.display()
            );
            return Ok(());
        }

        // Kept so a buffer opened on this file later starts out decorated. Only for paths
        // something is tracking: the empty check above is what bounds this map.
        let provider = Provider::pushed_by(&published.server);
        self.diagnostics.record(&published.path, &provider, &published.diagnostics);

        for buffer_id in buffer_ids {
            let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
                continue;
            };
            if is_stale(&buffer_arc.read(), published.version) {
                // Computed against text the buffer has moved on from. Resolving it now would
                // put the squiggles at coordinates that mean something else; the server has
                // our newer version already and will say so again.
                tracing::debug!(
                    server = %published.server,
                    "dropping diagnostics for version {:?}; the buffer has moved on",
                    published.version
                );
                continue;
            }
            let resolved = apply(&mut buffer_arc.write(), &provider, &published.diagnostics);
            tracing::debug!(
                server = %published.server,
                "{} of {} diagnostics resolved into marks",
                resolved,
                published.diagnostics.len()
            );
        }
        Ok(())
    }

    /// Asks for diagnostics once the editing stops.
    ///
    /// A server that serves them on request is not told to work on every keystroke: it is
    /// asked once the user pauses, which is the difference between a responsive editor and one
    /// that recomputes a file's analysis per character.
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
        let servers: Vec<ServerKey> = tracked.servers.clone();
        // What the buffer holds as the question goes out. A report names no version on the
        // wire, so this is the only thing an answer can be measured against.
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return;
        };
        let asked_at = buffer_arc.read().history.mutation_epoch() as i64;
        let dispatch = ctx.dispatch().clone();
        for attached in servers {
            if !self.capabilities.get(&attached).is_some_and(|caps| caps.pull_diagnostics) {
                continue;
            }
            // The namespace this server files pulled diagnostics under, so its own analysis
            // and the `cargo check` output it pushes stay two sets rather than one that keeps
            // overwriting itself.
            let provider = Provider::pulled_from(
                &attached.name,
                self.capabilities
                    .get(&attached)
                    .and_then(|caps| caps.diagnostic_identifier.clone()),
            );
            let previous = self.diagnostics.result_id(&attached, &path).map(str::to_string);
            let mut params = serde_json::json!({ "textDocument": { "uri": uri } });
            if let Some(previous) = previous {
                params["previousResultId"] = Value::String(previous);
            }
            let dispatch = dispatch.clone();
            let server = attached.name.clone();
            let root = attached.root.clone();
            let path = path.clone();
            self.servers.request(
                &attached.name,
                &attached.root,
                "textDocument/diagnostic",
                params,
                Box::new(move |answer| {
                    let result = match answer {
                        Ok(result) => result,
                        // Asked again at the next quiet moment. A server busy indexing
                        // refuses like this for as long as it is busy, and the buffer was
                        // taken off the due list to ask — so dropping it here is how an edit
                        // made during a load ends up with no diagnostics at all.
                        Err(failure) if failure.worth_asking_again() => {
                            tracing::debug!(%server, "diagnostics refused for now: {failure}");
                            dispatch.dispatch_event::<DiagnosticsStale>(StaleDiagnostics {
                                server,
                                root,
                            });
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
            // The buffer closed while the server worked. Keeping the report would leave an
            // entry nothing will ever remove, and replay it the next time the file is opened.
            return Ok(());
        }
        let attached = self
            .tracked
            .values()
            .filter(|tracked| tracked.path == reported.path)
            .flat_map(|tracked| tracked.servers.iter())
            .find(|attached| attached.name == reported.provider.server)
            .cloned();
        if let Some(attached) = attached {
            // A report with no id of its own supersedes whatever the stored one described, and
            // naming that again would ask the server to compare against something it replaced.
            self.diagnostics.compared_against(
                &attached,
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
        // A report carries no version on the wire, but the client knows the epoch it asked at
        // — and the buffer may have moved on while the server worked.
        if is_stale(&buffer_arc.read(), Some(reported.asked_at)) {
            tracing::debug!(
                server = %reported.provider.server,
                "dropping diagnostics asked for at version {}; the buffer has moved on",
                reported.asked_at
            );
            return Ok(());
        }
        let resolved = apply(&mut buffer_arc.write(), &reported.provider, diagnostics);
        tracing::debug!(
            server = %reported.provider.server,
            "{} of {} diagnostics resolved into marks",
            resolved,
            diagnostics.len()
        );
        Ok(())
    }

    /// Re-asks a server that said its answers may have gone stale.
    pub(crate) fn on_diagnostics_stale(&mut self, stale: &StaleDiagnostics) -> PluginResult {
        let attached = ServerKey { name: stale.server.clone(), root: stale.root.clone() };
        // Every buffer this server holds, at the next quiet moment rather than right now: a
        // refresh often arrives in a burst as a build finishes.
        let due: Vec<BufferId> = self
            .tracked
            .iter()
            .filter(|(_, tracked)| tracked.servers.contains(&attached))
            .map(|(buffer_id, _)| *buffer_id)
            .collect();
        // What the server compared against is gone, so ask for everything afresh.
        self.diagnostics.forget_comparisons(&attached);
        self.diagnostics.extend_due(due);
        Ok(())
    }
}

/// Whether a publish describes text the buffer no longer has.
///
/// A server that does not echo the version leaves nothing to compare, and its answer is taken:
/// refusing everything from such a server would mean showing nothing at all.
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
    let rope = buffer.rope.clone();
    let text = rope.slice(..);

    let mut resolved = Vec::with_capacity(diagnostics.len());
    for wire in diagnostics {
        let Some(chars) = position::range_to_chars(text, wire.range) else {
            continue;
        };
        resolved.push((
            // A mark's range is char offsets; the bare `Range` here is the wire's positions.
            keydo_stdx::range::Range { start: chars.start, end: chars.end },
            Diagnostic::from_wire(wire.clone(), provider),
        ));
    }

    let count = resolved.len();
    let tree = buffer.marks.get_mut::<Diagnostics>();
    tree.retain(|_, diagnostic| &diagnostic.provider != provider);
    tree.extend(resolved);
    count
}

#[cfg(test)]
mod tests {
    use super::*;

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
            Diagnostic::from_wire(diagnostic, &Provider::pushed_by("rust-analyzer")).severity,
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
        let diagnostic = Diagnostic::from_wire(diagnostic, &Provider::pushed_by("rust-analyzer"));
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
            Diagnostic::from_wire(diagnostic, &Provider::pushed_by("x")).origin.as_deref(),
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
            Diagnostic::from_wire(diagnostic, &Provider::pushed_by("x")).label(),
            "expected `i32`"
        );
    }

    #[test]
    fn a_diagnostic_hides_when_its_text_is_deleted_but_survives_undo() {
        // `invalidate` is what stops a diagnostic whose span was deleted from collapsing to a
        // point and re-widening onto whatever is now adjacent; `undo_restore` is what brings
        // it back with the text. The marktree's own tests cover how the two behave.
        let options = Diagnostics::defaults();
        assert!(options.invalidate);
        assert!(options.undo_restore);
    }

    /// The two channels have to stay two sets even for a server that serves diagnostics and
    /// declares no namespace for them — the case a name-derived key cannot tell apart, where
    /// each arrival wiped the other.
    #[test]
    fn a_push_and_a_nameless_pull_from_one_server_are_different_channels() {
        let server = "gopls";

        assert_ne!(Provider::pushed_by(server), Provider::pulled_from(server, None));
        assert_ne!(
            Provider::pulled_from(server, None),
            Provider::pulled_from(server, Some("gopls".into()))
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

    /// A publish computed against text the buffer has moved on from would land its squiggles
    /// at coordinates that now mean something else.
    #[test]
    fn diagnostics_for_a_version_the_buffer_has_passed_are_dropped() {
        let buffer = buffer("one\n");
        let epoch = buffer.history.mutation_epoch() as i64;

        assert!(is_stale(&buffer, Some(epoch - 1)), "older than the buffer");
        assert!(!is_stale(&buffer, Some(epoch)), "exactly what the buffer has");
        assert!(!is_stale(&buffer, Some(epoch + 1)), "newer than we know about, so not stale");
    }

    /// Plenty of servers never echo a version. Refusing everything from one would mean showing
    /// nothing at all.
    #[test]
    fn a_server_that_names_no_version_is_believed() {
        let buffer = buffer("one\n");

        assert!(!is_stale(&buffer, None));
    }

    /// The reopen case: a buffer that opens a file the server already diagnosed is handed the
    /// stored publish, because nothing on the wire will prompt another one.
    #[test]
    fn a_stored_publish_decorates_a_buffer_that_opens_later() {
        let mut buffer = buffer("one\ntwo\n");
        let stored = vec![wire(0, "first"), wire(1, "second")];

        assert_eq!(apply(&mut buffer, &Provider::pushed_by("rust-analyzer"), &stored), 2);
        assert_eq!(messages(&mut buffer), ["first", "second"]);
    }

    #[test]
    fn a_publish_replaces_only_its_own_servers_marks() {
        let mut buffer = buffer("one\ntwo\n");
        apply(&mut buffer, &Provider::pushed_by("rust-analyzer"), &[wire(0, "rust")]);
        apply(&mut buffer, &Provider::pushed_by("typos"), &[wire(1, "typo")]);

        apply(&mut buffer, &Provider::pushed_by("rust-analyzer"), &[wire(0, "rust again")]);

        let mut found = messages(&mut buffer);
        found.sort();
        assert_eq!(found, ["rust again", "typo"]);
    }

    /// The bug this key exists for. rust-analyzer answers a pull with its own analysis and
    /// pushes what `cargo check` found, both under its own name; keyed by name alone, each
    /// arrival wiped the other and a saved file's errors lasted until the next idle pull.
    #[test]
    fn a_pull_and_a_push_from_one_server_do_not_erase_each_other() {
        // The identifier is optional, and a server that declares none is the case a key made
        // out of the server's name alone cannot tell apart from its own pushes.
        for identifier in [Some("rust-analyzer".to_string()), None] {
            let mut buffer = buffer("one\ntwo\n");
            let pushed = Provider::pushed_by("rust-analyzer");
            let pulled = Provider::pulled_from("rust-analyzer", identifier.clone());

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

    /// A publish naming a line the buffer no longer has is stale past saving. Dropping it is
    /// what keeps a diagnostic from landing on unrelated text.
    #[test]
    fn a_range_past_the_end_of_the_buffer_is_dropped() {
        let mut buffer = buffer("one\n");
        assert_eq!(
            apply(&mut buffer, &Provider::pushed_by("rust-analyzer"), &[wire(9, "gone")]),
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

    /// One item the client cannot read must not take the rest of the file's errors with it.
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

    /// Servers may omit the kind, and `full` is what that means.
    #[test]
    fn a_report_with_no_kind_is_full() {
        let result = json!({ "items": [item("bad")] });

        assert!(matches!(Report::from_wire(&result), Some(Report::Full { .. })));
    }

    /// The point of the pull model: the server says "nothing changed" instead of resending.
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
        tracker.record(Path::new("/w/a.rs"), &Provider::pushed_by("rustc"), diagnostics);
        tracker
    }

    fn over(tracker: &Tracker, range: Range) -> Vec<String> {
        tracker
            .over(Path::new("/w/a.rs"), range)
            .into_iter()
            .map(|diagnostic| diagnostic.message)
            .collect()
    }

    /// A quickfix is a fix *for* a diagnostic, and the server has no other way to know which.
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

    /// A cursor with nothing selected is an empty range, and a diagnostic it sits inside is
    /// exactly the one the user pressed the key for.
    #[test]
    fn an_empty_range_still_finds_what_it_sits_inside() {
        let tracker = holding(&[wire(at(3, 2, 9), "here"), wire(at(4, 2, 9), "next line")]);

        assert_eq!(over(&tracker, at(3, 5, 5)), ["here"]);
        assert!(over(&tracker, at(9, 0, 0)).is_empty());
    }

    /// Lines are compared before characters: a range ending early on a later line still covers
    /// a diagnostic that started late on an earlier one.
    #[test]
    fn a_range_spanning_lines_is_not_compared_by_character() {
        let tracker = holding(&[wire(at(1, 40, 50), "late on line one")]);

        assert_eq!(over(&tracker, span((1, 45), (2, 2))), ["late on line one"]);
        assert!(over(&tracker, span((2, 0), (3, 90))).is_empty());
    }

    /// A file no buffer holds any more must not replay its diagnostics when it is reopened.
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
