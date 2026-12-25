use keydo_core::buffer::core::Buffer;
use keydo_core::syntax::LanguageRegistry;
use keydo_core::transaction::Transaction;
use ropey::Rope;

use super::*;

fn named(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/w") }
}

fn wire(json: Value) -> gen_lsp_types::Diagnostic {
    serde_json::from_value(json).expect("a diagnostic")
}

/// An error over the first `len` characters of `line`.
fn on_line(line: u32, len: u32) -> gen_lsp_types::Diagnostic {
    wire(serde_json::json!({
        "range": { "start": { "line": line, "character": 0 },
                   "end": { "line": line, "character": len } },
        "severity": 1,
        "message": "boom",
    }))
}

/// Marks a diagnostic over each range of chars.
pub(super) fn mark(buffer: &mut Buffer, ranges: &[(usize, usize)]) {
    let position = |at: usize| {
        let line = buffer.rope().char_to_line(at);
        Position::new(line as u32, (at - buffer.rope().line_to_char(line)) as u32)
    };
    let diagnostics: Vec<_> = ranges
        .iter()
        .map(|&(start, end)| gen_lsp_types::Diagnostic {
            range: Range { start: position(start), end: position(end) },
            ..on_line(0, 0)
        })
        .collect();
    apply(buffer, &Reporter::pushed_by(named("test")), &diagnostics);
}

#[test]
fn a_diagnostic_whose_text_was_deleted_is_not_counted() {
    let mut buffer =
        Buffer::builder().from_rope("test", Rope::from_str("one\ntwo\n")).build().expect("buffer");
    apply(
        &mut buffer,
        &Reporter::pushed_by(named("rust-analyzer")),
        &[on_line(0, 3), on_line(1, 3)],
    );
    assert_eq!(counts_in(&buffer).errors, 2);

    let deleted = Transaction::change(buffer.rope(), [(0, 4, None)].into_iter());
    let base = buffer.history().mutation_epoch();
    buffer.apply(deleted.changes(), base, &LanguageRegistry::default()).expect("edit");

    assert_eq!(counts_in(&buffer).errors, 1);
}

#[test]
fn severity_maps_from_its_wire_number() {
    for (number, severity) in [
        (1, Severity::Error),
        (2, Severity::Warning),
        (3, Severity::Information),
        (4, Severity::Hint),
    ] {
        let diagnostic = wire(serde_json::json!({
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 1 } },
            "severity": number,
            "message": "unused",
        }));
        let shown = Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("x")));
        assert_eq!(shown.severity, severity, "{number}");
    }
}

#[test]
fn a_hint_that_only_tags_the_code_is_drawn_as_the_tag_alone() {
    let keys = |severity: u8, tags: &[u8]| {
        let diagnostic = wire(serde_json::json!({
            "range": { "start": { "line": 0, "character": 0 },
                       "end": { "line": 0, "character": 1 } },
            "severity": severity,
            "tags": tags,
            "message": "unused",
        }));
        let shown = Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("x")));
        shown.text_style_keys().collect::<Vec<_>>()
    };

    assert_eq!(keys(4, &[]), [ui::DIAGNOSTIC_HINT]);
    assert_eq!(keys(4, &[1]), [ui::DIAGNOSTIC_UNNECESSARY]);
    assert_eq!(keys(3, &[1, 2]), [ui::DIAGNOSTIC_UNNECESSARY, ui::DIAGNOSTIC_DEPRECATED]);
    assert_eq!(keys(2, &[2]), [ui::DIAGNOSTIC_WARNING, ui::DIAGNOSTIC_DEPRECATED]);
}

#[test]
fn a_missing_severity_is_treated_as_an_error() {
    let diagnostic = wire(serde_json::json!({
        "range": { "start": { "line": 0, "character": 0 },
                   "end": { "line": 0, "character": 1 } },
        "message": "boom",
    }));
    assert_eq!(
        Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("rust-analyzer"))).severity,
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
    let diagnostic =
        Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("rust-analyzer")));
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
        Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("x"))).origin.as_deref(),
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
        Diagnostic::from_wire(&diagnostic, &Reporter::pushed_by(named("x"))).label(),
        "expected `i32`"
    );
}

mod apply;
mod pull;
mod report;
mod report_folding;
mod tolerance;
mod tracker;
