//! `$/progress`: what a server reports while it is busy.

use gen_lsp_types::ProgressParams;
use gen_lsp_types::WorkDoneProgressBegin;
use gen_lsp_types::WorkDoneProgressReport;
use serde::Deserialize;
use serde_json::Value;

/// One step of a work-done stream.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkDone {
    Begin(WorkDoneProgressBegin),
    Report(WorkDoneProgressReport),
    /// Known by its `kind` alone, so nothing else it carries can leave the work running.
    End,
}

/// The work-done step `progress` carries, or `None` for a progress kind we do not model.
pub fn work_done(progress: &ProgressParams) -> Option<WorkDone> {
    let value = &progress.value;
    match value.get("kind").and_then(Value::as_str)? {
        "begin" => WorkDoneProgressBegin::deserialize(value).ok().map(WorkDone::Begin),
        "report" => WorkDoneProgressReport::deserialize(value).ok().map(WorkDone::Report),
        "end" => Some(WorkDone::End),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use gen_lsp_types::ProgressToken;
    use serde_json::json;

    use super::*;

    fn params(json: serde_json::Value) -> ProgressParams {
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
    fn a_report_is_not_mistaken_for_an_end() {
        let progress = params(json!({ "token": "t", "value": { "kind": "report" } }));

        assert!(matches!(work_done(&progress), Some(WorkDone::Report(_))));
    }

    #[test]
    fn a_partial_result_is_not_work_done() {
        // Partial results share `$/progress`; their value is the result, with no `kind`.
        let progress = params(json!({ "token": "t", "value": [1, 2, 3] }));

        assert_eq!(work_done(&progress), None);
    }
}
