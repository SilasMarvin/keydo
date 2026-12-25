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
mod tests;
