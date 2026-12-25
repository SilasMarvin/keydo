use gen_lsp_types::Message;
use gen_lsp_types::Position;
use keydo_core::buffer::core::Buffer;
use ropey::Rope;

use super::super::*;
use crate::tests::key;
use crate::tests::track;

const PATH: &str = "/work/a.rs";
const BUFFER: BufferId = BufferId::new(1);
/// The pull the fixture is waiting on.
const ASKED: i64 = 7;

fn buffer(text: &str) -> Buffer {
    Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer")
}

fn wire(message: &str) -> gen_lsp_types::Diagnostic {
    gen_lsp_types::Diagnostic {
        range: Range {
            start: Position { line: 0, character: 0 },
            end: Position { line: 0, character: 3 },
        },
        severity: Some(DiagnosticSeverity::Error),
        message: Message::String(message.to_string()),
        ..gen_lsp_types::Diagnostic::default()
    }
}

/// A plugin holding `/work/a.rs` in one buffer, having already been told `r1` is what
/// rust-analyzer's next answer about that file is compared against.
fn plugin() -> LspPlugin {
    let mut plugin = LspPlugin::default();
    track(&mut plugin, BUFFER, PATH, vec![key("rust-analyzer")]);
    plugin.diagnostics.compared_against(&key("rust-analyzer"), Path::new(PATH), Some("r1"));
    plugin.diagnostics.record(
        Path::new(PATH),
        &Reporter::pulled_from(key("rust-analyzer"), None),
        &[wire("what r1 said")],
    );
    plugin.in_flight_diagnostics.insert((key("rust-analyzer"), BUFFER), ASKED);
    plugin
}

fn reported(asked_at: i32, report: Report) -> ReportedDiagnostics {
    ReportedDiagnostics {
        reporter: Reporter::pulled_from(key("rust-analyzer"), None),
        path: PathBuf::from(PATH),
        buffer_id: BUFFER,
        id: ASKED,
        asked_at_epoch: asked_at,
        report,
    }
}

fn full(result_id: &str, message: &str) -> Report {
    Report::Full { result_id: Some(result_id.into()), diagnostics: vec![wire(message)] }
}

/// What this server's next answer about the file will be compared against.
fn compared_against(plugin: &LspPlugin) -> Option<String> {
    plugin.diagnostics.result_id(&key("rust-analyzer"), Path::new(PATH)).map(ToString::to_string)
}

/// The messages a buffer opening this path later would be decorated with.
fn replayed(plugin: &LspPlugin) -> Vec<String> {
    let mut messages: Vec<String> = plugin
        .diagnostics
        .stored(Path::new(PATH))
        .flat_map(|(_, held)| held.iter().map(|diagnostic| message_text(&diagnostic.message)))
        .map(str::to_string)
        .collect();
    messages.sort();
    messages
}

fn drawn(diagnostics: Option<&[gen_lsp_types::Diagnostic]>) -> Vec<&str> {
    diagnostics
        .unwrap_or_default()
        .iter()
        .map(|diagnostic| message_text(&diagnostic.message))
        .collect()
}

#[test]
fn a_superseded_pull_is_neither_drawn_nor_stored_nor_compared_against() {
    let mut plugin = plugin();
    let buffer = buffer("one\n");
    let asked_at = document_version(buffer.history().mutation_epoch());
    let mut earlier = reported(asked_at, full("r2", "superseded"));
    earlier.id = ASKED - 1;

    assert_eq!(drawn(plugin.fold_report(&earlier, Some(&buffer))), Vec::<&str>::new());

    assert_eq!(compared_against(&plugin).as_deref(), Some("r1"));
    assert_eq!(replayed(&plugin), ["what r1 said"]);
    assert_eq!(
        drawn(plugin.fold_report(&reported(asked_at, full("r3", "latest")), Some(&buffer))),
        ["latest"],
        "the pull still waited on is folded"
    );
    assert!(plugin.in_flight_diagnostics.is_empty(), "and stops being waited on");
}

#[test]
fn a_stale_report_leaves_the_stored_result_id_as_it_was() {
    let mut plugin = plugin();
    let buffer = buffer("one\n");
    let asked_at = document_version(buffer.history().mutation_epoch()) - 1;

    plugin.fold_report(&reported(asked_at, full("r2", "stale")), Some(&buffer));

    assert_eq!(
        compared_against(&plugin).as_deref(),
        Some("r1"),
        "r2 was never drawn, so the server must not be allowed to answer `Unchanged` about it"
    );
}

#[test]
fn an_unchanged_report_the_buffer_has_moved_past_is_not_compared_against_either() {
    let mut plugin = plugin();
    let buffer = buffer("one\n");
    let asked_at = document_version(buffer.history().mutation_epoch()) - 1;
    let report = Report::Unchanged { result_id: "r2".into() };

    assert_eq!(plugin.fold_report(&reported(asked_at, report), Some(&buffer)), None);

    assert_eq!(compared_against(&plugin).as_deref(), Some("r1"));
}

#[test]
fn a_report_for_a_buffer_that_has_gone_leaves_the_stored_result_id_as_it_was() {
    let mut plugin = plugin();

    // Another buffer still holds the path, so the report is not dropped outright.
    track(&mut plugin, BufferId::new(2), PATH, vec![key("rust-analyzer")]);
    assert_eq!(
        drawn(plugin.fold_report(&reported(0, full("r2", "orphaned")), None)),
        [] as [&str; 0]
    );

    assert_eq!(compared_against(&plugin).as_deref(), Some("r1"), "nothing drew r2");
}

#[test]
fn a_report_for_a_file_no_buffer_holds_any_more_is_dropped_whole() {
    let mut plugin = plugin();
    let buffer = buffer("one\n");
    let asked_at = document_version(buffer.history().mutation_epoch());
    // The last buffer on this path closed while the server worked.
    plugin.tracked.remove(&BUFFER);

    let report = reported(asked_at, full("r2", "too late"));
    let to_draw = plugin.fold_report(&report, Some(&buffer));

    assert_eq!(to_draw, None);
    assert_eq!(compared_against(&plugin).as_deref(), Some("r1"), "nothing drew r2");
    assert_eq!(replayed(&plugin), ["what r1 said"], "and nothing stored it");
}

#[test]
fn a_stale_report_is_not_drawn_on_the_buffer_that_asked() {
    let mut plugin = plugin();
    let buffer = buffer("one\n");
    let asked_at = document_version(buffer.history().mutation_epoch()) - 1;

    let report = reported(asked_at, full("r2", "stale"));
    let to_draw = plugin.fold_report(&report, Some(&buffer));

    assert_eq!(to_draw, None, "the buffer has text this report never saw");
}

#[test]
fn a_stale_report_is_still_the_servers_latest_word_about_the_file() {
    let mut plugin = plugin();
    let buffer = buffer("one\n");
    let asked_at = document_version(buffer.history().mutation_epoch()) - 1;

    plugin.fold_report(&reported(asked_at, full("r2", "stale")), Some(&buffer));

    assert_eq!(
        replayed(&plugin),
        ["stale"],
        "nearer the truth than what it replaces, and another buffer on this path may be at \
             the older text"
    );
}

#[test]
fn a_fresh_report_is_drawn_and_recorded_both_ways() {
    let mut plugin = plugin();
    let buffer = buffer("one\n");
    let asked_at = document_version(buffer.history().mutation_epoch());

    let report = reported(asked_at, full("r2", "fresh"));
    let to_draw = plugin.fold_report(&report, Some(&buffer));

    assert_eq!(drawn(to_draw), ["fresh"]);
    assert_eq!(compared_against(&plugin).as_deref(), Some("r2"));
    assert_eq!(replayed(&plugin), ["fresh"]);
}
