//! Diagnostics: the wire shapes, the mark namespace they live in, and the event that carries
//! them from a server task to the main loop.

use std::path::PathBuf;

use keydo_core::buffer::BufferId;
use keydo_core::event::KeydoEvent;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::theme::Theme;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::position::Range;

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

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(json: serde_json::Value) -> WireDiagnostic {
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
