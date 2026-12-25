use gen_lsp_types::PublishDiagnosticsParams;
use serde_json::json;

use super::super::*;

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

    let kept: Vec<gen_lsp_types::Diagnostic> = decode::items(Value::Array(items)).expect("a list");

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
    let result = json!({ "kind": "full", "items": [item("kept", 1), { "message": "dropped" }] });

    let Some(Report::Full { diagnostics, .. }) = Report::from_wire(result) else {
        panic!("expected a full report");
    };

    assert_eq!(diagnostics.len(), 1);
}
