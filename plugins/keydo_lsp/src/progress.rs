//! `$/progress`: what a server reports while it is busy.
//!
//! rust-analyzer spends its first seconds fetching metadata, building, and indexing, and says
//! nothing about diagnostics until that finishes. Without this the editor looks broken for
//! however long the project takes to load.

use serde::Deserialize;
use serde_json::Value;

/// Correlates a progress stream with the `window/workDoneProgress/create` that opened it.
/// Servers pick the form; rust-analyzer uses strings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(untagged)]
pub enum ProgressToken {
    Number(i64),
    String(String),
}

/// A stream's `message` is deliberately not read: rust-analyzer's is a full path to the
/// proc-macro shared object it is loading, which is both unbounded and useless to a reader.
/// The title says what is happening and the percentage says how far along.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorkDone {
    Begin {
        title: String,
        #[serde(default)]
        percentage: Option<u32>,
    },
    Report {
        #[serde(default)]
        percentage: Option<u32>,
    },
    End {},
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ProgressParams {
    pub token: ProgressToken,
    pub value: Value,
}

impl ProgressParams {
    /// The work-done payload, or `None` for a progress kind we do not model (partial results
    /// share the `$/progress` channel).
    pub fn work_done(&self) -> Option<WorkDone> {
        serde_json::from_value(self.value.clone()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(json: serde_json::Value) -> ProgressParams {
        serde_json::from_value(json).expect("progress params")
    }

    #[test]
    fn a_begin_carries_its_title() {
        let progress = params(serde_json::json!({
            "token": "rustAnalyzer/Indexing",
            "value": { "kind": "begin", "title": "Indexing", "percentage": 0 },
        }));
        assert_eq!(progress.token, ProgressToken::String("rustAnalyzer/Indexing".into()));
        assert_eq!(
            progress.work_done(),
            Some(WorkDone::Begin { title: "Indexing".into(), percentage: Some(0) })
        );
    }

    #[test]
    fn a_report_updates_the_percentage() {
        let progress = params(serde_json::json!({
            "token": 1,
            "value": { "kind": "report", "message": "3/17 (keydo_core)", "percentage": 17 },
        }));
        assert_eq!(progress.token, ProgressToken::Number(1));
        assert_eq!(progress.work_done(), Some(WorkDone::Report { percentage: Some(17) }));
    }

    /// Servers end a stream with and without a closing message, and both are the same end.
    #[test]
    fn an_end_reads_whether_or_not_it_carries_a_message() {
        for value in [
            serde_json::json!({ "kind": "end" }),
            serde_json::json!({ "kind": "end", "message": "finished" }),
        ] {
            let progress = params(serde_json::json!({ "token": "t", "value": value }));
            assert_eq!(progress.work_done(), Some(WorkDone::End {}));
        }
    }

    #[test]
    fn a_partial_result_is_not_work_done() {
        // Partial results share `$/progress`; their value is the result, with no `kind`.
        let progress = params(serde_json::json!({ "token": "t", "value": [1, 2, 3] }));
        assert_eq!(progress.work_done(), None);
    }
}
