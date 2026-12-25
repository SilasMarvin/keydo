use gen_lsp_types::Position;
use gen_lsp_types::PublishDiagnosticsParams;
use serde_json::json;

use super::*;

#[test]
fn a_list_that_is_not_one_is_left_to_refuse_the_message() {
    let read = with_items::<PublishDiagnosticsParams, Position>(
        json!({ "uri": "file:///w/a.rs", "diagnostics": null }),
        "diagnostics",
    );

    assert!(read.is_none(), "not read as a publish of nothing");
}
