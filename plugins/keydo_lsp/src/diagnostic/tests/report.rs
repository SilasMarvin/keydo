use serde_json::json;

use super::super::*;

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
