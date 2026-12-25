use gen_lsp_types::Message;
use gen_lsp_types::Position;
use keydo_core::buffer::core::Buffer;
use ropey::Rope;

use super::super::*;

fn named(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/w") }
}

fn buffer(text: &str) -> Buffer {
    Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer")
}

fn wire(line: u32, message: &str) -> gen_lsp_types::Diagnostic {
    gen_lsp_types::Diagnostic {
        range: Range {
            start: Position { line, character: 0 },
            end: Position { line, character: 3 },
        },
        severity: Some(DiagnosticSeverity::Error),
        message: Message::String(message.to_string()),
        ..gen_lsp_types::Diagnostic::default()
    }
}

fn messages(buffer: &mut Buffer) -> Vec<String> {
    let tree = buffer.marks_mut().get_mut::<Diagnostics>();
    let ids: Vec<_> = tree.iter().map(|mark| mark.id).collect();
    ids.into_iter()
        .filter_map(|id| tree.payload(id).map(|diagnostic| diagnostic.message.clone()))
        .collect()
}

#[test]
fn diagnostics_for_a_version_the_buffer_has_passed_are_dropped() {
    let buffer = buffer("one\n");
    let epoch = document_version(buffer.history().mutation_epoch());

    assert!(is_stale(&buffer, Some(epoch - 1)), "older than the buffer");
    assert!(!is_stale(&buffer, Some(epoch)), "exactly what the buffer has");
    assert!(!is_stale(&buffer, Some(epoch + 1)), "newer than we know about, so not stale");
}

#[test]
fn a_server_that_names_no_version_is_believed() {
    let buffer = buffer("one\n");

    assert!(!is_stale(&buffer, None));
}

#[test]
fn one_name_at_two_roots_is_two_providers() {
    let mut buffer = buffer("one\ntwo\n");
    let here = ServerKey { name: "rust-analyzer".into(), root: PathBuf::from("/a") };
    let there = ServerKey { name: "rust-analyzer".into(), root: PathBuf::from("/b") };

    apply(&mut buffer, &Reporter::pushed_by(here), &[wire(0, "from /a")]);
    apply(&mut buffer, &Reporter::pushed_by(there), &[wire(1, "from /b")]);

    let mut held = messages(&mut buffer);
    held.sort();
    assert_eq!(held, ["from /a", "from /b"]);
}

#[test]
fn a_stored_publish_decorates_a_buffer_that_opens_later() {
    let path = Path::new("/w/a.rs");
    let server = named("rust-analyzer");
    let mut tracker = Tracker::default();
    tracker.record(path, &Reporter::pushed_by(server.clone()), &[wire(0, "pushed")]);
    tracker.record(path, &Reporter::pulled_from(server, None), &[wire(1, "pulled")]);

    let mut buffer = buffer("one\ntwo\n");
    for (reporter, held) in tracker.stored(path) {
        apply(&mut buffer, reporter, held);
    }

    let mut found = messages(&mut buffer);
    found.sort();
    assert_eq!(found, ["pulled", "pushed"], "one server's two streams are held apart");
}

#[test]
fn a_publish_replaces_only_its_own_servers_marks() {
    let mut buffer = buffer("one\ntwo\n");
    apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[wire(0, "rust")]);
    apply(&mut buffer, &Reporter::pushed_by(named("typos")), &[wire(1, "typo")]);

    apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[wire(0, "rust again")]);

    let mut found = messages(&mut buffer);
    found.sort();
    assert_eq!(found, ["rust again", "typo"]);
}

#[test]
fn an_empty_publish_clears_what_that_server_said_and_nothing_else() {
    let mut buffer = buffer("one\ntwo\n");
    apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[wire(0, "rust")]);
    apply(&mut buffer, &Reporter::pushed_by(named("typos")), &[wire(1, "typo")]);

    apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[]);

    assert_eq!(messages(&mut buffer), ["typo"]);
}

#[test]
fn a_pull_and_a_push_from_one_server_do_not_erase_each_other() {
    for identifier in [Some("rust-analyzer".to_string()), None] {
        let mut buffer = buffer("one\ntwo\n");
        let pushed = Reporter::pushed_by(named("rust-analyzer"));
        let pulled = Reporter::pulled_from(named("rust-analyzer"), identifier.clone());

        apply(&mut buffer, &pushed, &[wire(0, "mismatched types")]);
        apply(&mut buffer, &pulled, &[wire(1, "expected i32")]);

        let mut found = messages(&mut buffer);
        found.sort();
        assert_eq!(found, ["expected i32", "mismatched types"], "{identifier:?}");

        // And each still replaces its own.
        apply(&mut buffer, &pulled, &[wire(1, "expected u32")]);
        let mut found = messages(&mut buffer);
        found.sort();
        assert_eq!(found, ["expected u32", "mismatched types"], "{identifier:?}");
    }
}

#[test]
fn a_range_past_the_end_of_the_buffer_is_dropped() {
    let mut buffer = buffer("one\n");
    assert_eq!(
        apply(&mut buffer, &Reporter::pushed_by(named("rust-analyzer")), &[wire(9, "gone")]),
        0
    );
    assert!(messages(&mut buffer).is_empty());
}
