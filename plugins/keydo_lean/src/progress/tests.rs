use ropey::Rope;
use serde_json::json;

use super::*;

fn lines(text: &str, params: Value) -> Vec<(String, Kind)> {
    let rope = Rope::from_str(text);
    processing(&params, rope.slice(..))
        .into_iter()
        .map(|(range, kind)| (rope.slice(range.start..range.end).to_string(), kind))
        .collect()
}

fn range(start: (u64, u64), end: (u64, u64), kind: u64) -> Value {
    json!({
        "range": {
            "start": { "line": start.0, "character": start.1 },
            "end": { "line": end.0, "character": end.1 },
        },
        "kind": kind,
    })
}

#[test]
fn a_range_covers_whole_lines_and_stops_before_a_line_it_ends_at_the_start_of() {
    let text = "a\nb\nc\nd\n";
    let params = json!({ "processing": [range((0, 0), (2, 0), 1), range((2, 0), (2, 1), 2)] });

    assert_eq!(
        lines(text, params),
        [("a\nb\n".to_string(), Kind::Checking), ("c\n".to_string(), Kind::Stopped)]
    );
}

#[test]
fn a_range_past_the_end_stops_at_the_end_and_nothing_left_is_no_marks() {
    let params = json!({ "processing": [range((1, 0), (9, 0), 1)] });
    assert_eq!(lines("a\nb\n", params), [("b\n".to_string(), Kind::Checking)]);

    assert_eq!(lines("a\n", json!({ "processing": [] })), []);
}
