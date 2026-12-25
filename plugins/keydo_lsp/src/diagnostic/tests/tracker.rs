use gen_lsp_types::Message;
use gen_lsp_types::Position;

use super::super::*;

fn named(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/w") }
}

fn at(line: u32, from: u32, to: u32) -> Range {
    Range { start: Position { line, character: from }, end: Position { line, character: to } }
}

fn wire(range: Range, message: &str) -> gen_lsp_types::Diagnostic {
    gen_lsp_types::Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::Error),
        message: Message::String(message.to_string()),
        ..gen_lsp_types::Diagnostic::default()
    }
}

#[test]
fn a_diagnostic_goes_back_to_its_server_as_it_was_published() {
    let published = serde_json::json!({
        "range": { "start": { "line": 0, "character": 7 }, "end": { "line": 0, "character": 9 } },
        "message": "`os` imported but unused",
        "data": { "fix": "remove" },
        "tags": [1],
        "codeDescription": { "href": "https://docs.astral.sh/ruff/rules/unused-import" },
        "relatedInformation": [{
            "location": {
                "uri": "file:///w/a.py",
                "range": { "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 2 } },
            },
            "message": "also here",
        }],
    });
    let diagnostic: gen_lsp_types::Diagnostic =
        serde_json::from_value(published.clone()).expect("read");

    assert_eq!(serde_json::to_value(&diagnostic).expect("written"), published);
}

/// A range that runs from one line to another.
fn span(from: (u32, u32), to: (u32, u32)) -> Range {
    Range {
        start: Position { line: from.0, character: from.1 },
        end: Position { line: to.0, character: to.1 },
    }
}

fn holding(diagnostics: &[gen_lsp_types::Diagnostic]) -> Tracker {
    let mut tracker = Tracker::default();
    tracker.record(Path::new("/w/a.rs"), &Reporter::pushed_by(named("rustc")), diagnostics);
    tracker
}

fn over(tracker: &Tracker, range: Range) -> Vec<String> {
    tracker
        .over(Path::new("/w/a.rs"), range)
        .into_iter()
        .map(|diagnostic| message_text(&diagnostic.message).to_string())
        .collect()
}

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

#[test]
fn an_empty_range_still_finds_what_it_sits_inside() {
    let tracker = holding(&[wire(at(3, 2, 9), "here"), wire(at(4, 2, 9), "next line")]);

    assert_eq!(over(&tracker, at(3, 5, 5)), ["here"]);
    assert!(over(&tracker, at(9, 0, 0)).is_empty());
}

#[test]
fn a_range_spanning_lines_is_not_compared_by_character() {
    let tracker = holding(&[wire(at(1, 40, 50), "late on line one")]);

    assert_eq!(over(&tracker, span((1, 45), (2, 2))), ["late on line one"]);
    assert!(over(&tracker, span((2, 0), (3, 90))).is_empty());
}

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
