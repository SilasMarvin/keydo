use gen_lsp_types::ProgressToken;
use serde_json::json;

use super::*;

fn params(json: Value) -> ProgressParams {
    serde_json::from_value(json).expect("progress params")
}

#[test]
fn a_begin_carries_its_title() {
    let progress = params(json!({
        "token": "rustAnalyzer/Indexing",
        "value": { "kind": "begin", "title": "Indexing", "percentage": 0 },
    }));

    assert_eq!(progress.token, ProgressToken::String("rustAnalyzer/Indexing".into()));
    let Some(WorkDone::Begin(begin)) = work_done(&progress) else { panic!("a begin") };
    assert_eq!((begin.title.as_str(), begin.percentage), ("Indexing", Some(0)));
}

#[test]
fn a_report_updates_the_percentage() {
    let progress = params(json!({
        "token": 1,
        "value": { "kind": "report", "message": "3/17 (keydo_core)", "percentage": 17 },
    }));

    assert_eq!(progress.token, ProgressToken::Int(1));
    let Some(WorkDone::Report(report)) = work_done(&progress) else { panic!("a report") };
    assert_eq!(report.percentage, Some(17));
}

#[test]
fn an_end_reads_whatever_else_it_carries() {
    for value in [
        json!({ "kind": "end" }),
        json!({ "kind": "end", "message": "finished" }),
        json!({ "kind": "end", "message": 42 }),
    ] {
        let progress = params(json!({ "token": "t", "value": value }));
        assert_eq!(work_done(&progress), Some(WorkDone::End), "{value}");
    }
}

#[test]
fn a_partial_result_is_not_work_done() {
    // Partial results share `$/progress`; their value is the result, with no `kind`.
    let progress = params(json!({ "token": "t", "value": [1, 2, 3] }));

    assert_eq!(work_done(&progress), None);
}
