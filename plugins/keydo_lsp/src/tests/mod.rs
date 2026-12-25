use gen_lsp_types::DefinitionParams;
use gen_lsp_types::HoverParams;
use gen_lsp_types::PartialResultParams;
use gen_lsp_types::TextEdit;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::FileLoad;
use keydo_core::config::EditorConfig;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::event::Event;
use keydo_core::mode::ModeId;
use keydo_core::test::engine;
use keydo_core::test::engine::Recorder;
use keydo_core::test::engine::Stage;
use keydo_core::transaction::Transaction;
use ropey::Rope;
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;
use crate::apply::ResolvedEdit;
use crate::servers::Outbound;
use crate::wire::workspace::Change;
use crate::wire::workspace::WorkspaceEdit;

const WINDOW: WindowId = WindowId::new(1);
const BUFFER: BufferId = BufferId::new(1);
const OTHER_BUFFER: BufferId = BufferId::new(2);

/// A bus that goes nowhere.
struct Silent;

impl DispatchSink for Silent {
    fn dispatch(&self, _message: DispatchMessage) {}
}

pub(super) fn silent() -> DispatchBus {
    DispatchBus::new(Arc::new(Silent))
}

/// A runtime showing only an empty scratch buffer, for handlers that write to the store,
/// its dispatches kept by `recorder`.
pub(super) fn bare_stage(recorder: &Arc<Recorder>) -> Stage {
    let scratch = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "scratch".into() },
        Rope::new(),
        None,
    );
    Stage::new(engine::env(EditorConfig::default()), scratch, Arc::clone(recorder) as _)
}

/// The `E` payloads among what `recorder` was handed since last asked.
pub(super) fn heard<E: Event>(recorder: &Recorder) -> Vec<E::Payload> {
    recorder.take_events::<E>()
}

/// What a handler reads of a store holding `buffer`.
pub(super) fn reads_holding(buffer: Buffer) -> BufferReads {
    let stage = Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(Silent));
    stage.read_only(|ctx| ctx.buffers().clone())
}

/// The start of `/work/a.py`, where the tests' questions are asked.
fn at_start() -> TextDocumentPositionParams {
    let text_document = TextDocumentIdentifier { uri: Uri("file:///work/a.py".into()) };
    TextDocumentPositionParams { text_document, position: Position::new(0, 0) }
}

pub(super) fn signature_question() -> SignatureHelpParams {
    SignatureHelpParams {
        context: None,
        text_document_position_params: at_start(),
        work_done_progress_params: WorkDoneProgressParams::default(),
    }
}

pub(super) fn hover_question() -> HoverParams {
    HoverParams {
        text_document_position_params: at_start(),
        work_done_progress_params: WorkDoneProgressParams::default(),
    }
}

pub(super) fn definition_question() -> DefinitionParams {
    DefinitionParams {
        text_document_position_params: at_start(),
        work_done_progress_params: WorkDoneProgressParams::default(),
        partial_result_params: PartialResultParams::default(),
    }
}

pub(super) fn key(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from("/work") }
}

/// Tracks `path` in `buffer_id` against `servers`, the way a `didOpen` would have.
pub(super) fn track(
    plugin: &mut LspPlugin,
    buffer_id: BufferId,
    path: &str,
    servers: Vec<ServerKey>,
) {
    let path = PathBuf::from(path);
    plugin.tracked.insert(
        buffer_id,
        TrackedBuffer { uri: uri::from_path(&path), path, language_id: "rust".into(), servers },
    );
}

/// Everything the editor has sent a server so far.
pub(super) fn sent(received: &mut UnboundedReceiver<Outbound>) -> Vec<Outbound> {
    let mut out = Vec::new();
    while let Ok(outbound) = received.try_recv() {
        out.push(outbound);
    }
    out
}

pub(super) fn notices(received: &mut UnboundedReceiver<Outbound>) -> Vec<Notice> {
    sent(received)
        .into_iter()
        .filter_map(|outbound| match outbound {
            Outbound::Notice(notice) => Some(notice),
            _ => None,
        })
        .collect()
}

#[test]
fn every_buffer_holding_a_file_is_found() {
    let mut plugin = LspPlugin::default();
    track(&mut plugin, BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
    track(&mut plugin, OTHER_BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
    track(&mut plugin, BufferId::new(3), "/work/b.rs", vec![key("rust-analyzer")]);

    let mut found = plugin.buffers_for_path(Path::new("/work/a.rs"));
    found.sort_unstable();
    assert_eq!(found, [BUFFER, OTHER_BUFFER]);
    assert_eq!(plugin.buffers_for_path(Path::new("/work/c.rs")), Vec::<BufferId>::new());
}

#[test]
fn a_file_is_closed_once_the_last_buffer_holding_it_goes() {
    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(key("rust-analyzer"));
    track(&mut plugin, BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
    track(&mut plugin, OTHER_BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);

    plugin.on_buffer_closed(&BUFFER).expect("closes");
    assert!(notices(&mut received).is_empty(), "the other buffer still holds the file");

    plugin.on_buffer_closed(&OTHER_BUFFER).expect("closes");
    assert_eq!(
        notices(&mut received),
        [Notice::DidClose { uri: uri::from_path(Path::new("/work/a.rs")) }]
    );
}

#[test]
fn the_last_document_closing_winds_the_server_down() {
    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(key("rust-analyzer"));
    plugin.capabilities.insert(key("rust-analyzer"), Capabilities::default());
    let request = DocumentRequest { buffer_id: BUFFER, id: 7 };
    plugin.in_flight.insert((key("rust-analyzer"), Feature::Hover, WINDOW), request);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![key("rust-analyzer")]);
    track(&mut plugin, OTHER_BUFFER, "/work/b.rs", vec![key("rust-analyzer")]);

    plugin.on_buffer_closed(&BUFFER).expect("closes");
    assert!(plugin.servers.is_running(&key("rust-analyzer")), "b.rs is open");
    assert!(plugin.capabilities.contains_key(&key("rust-analyzer")));

    plugin.on_buffer_closed(&OTHER_BUFFER).expect("closes");
    assert!(!plugin.servers.is_running(&key("rust-analyzer")));
    assert!(plugin.capabilities.is_empty(), "a server that is gone offers nothing");
    assert!(plugin.in_flight.is_empty(), "nothing is waiting on a connection that has gone");
    assert!(matches!(sent(&mut received).last(), Some(Outbound::Shutdown)));
}

/// Applies incremental `contentChanges` to a server's copy of a document.
pub(super) fn replay(server: &mut Rope, changes: &[TextDocumentContentChangePartial]) {
    for change in changes {
        let at = |position: Position| {
            position::position_to_char(server.slice(..), position)
                .expect("a position the server can find")
        };
        let (from, to) = (at(change.range.start), at(change.range.end));
        server.remove(from..to);
        server.insert(from, &change.text);
    }
}

#[test]
fn a_queued_edit_is_described_against_the_text_the_server_holds() {
    // The buffer already holds both edits before either is handed over.
    let start = Rope::from_str("abc\ndef\n");
    let first = Transaction::change(&start, [(5, 6, None)].into_iter());
    let mut after_first = start.clone();
    assert!(first.apply(&mut after_first), "the first edit applies");
    let second = Transaction::change(&after_first, [(0, 0, Some("XX".into()))].into_iter());
    let mut after_both = after_first.clone();
    assert!(second.apply(&mut after_both), "the second applies to what the first left");

    let recorder = Arc::new(Recorder::default());
    let stage = bare_stage(&recorder);
    let buffers = Arc::clone(stage.env().buffers());
    let buffer = Buffer::from_rope_with_source(
        BufferSource::File { path: PathBuf::from("/work/a.rs"), load: FileLoad::Complete },
        after_both.clone(),
        None,
    );
    let buffer_id = buffer.id();
    let _handle = engine::insert(&buffers, buffer);

    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(key("rust-analyzer"));
    plugin.capabilities.insert(
        key("rust-analyzer"),
        Capabilities { sync: Sync::Incremental, ..Capabilities::default() },
    );
    track(&mut plugin, buffer_id, "/work/a.rs", vec![key("rust-analyzer")]);
    plugin.sent.insert(PathBuf::from("/work/a.rs"), Held { text: start.clone(), version: 0 });

    for (version, changes) in [(1, first.changes()), (2, second.changes())] {
        let edit = BufferEdit::new(
            buffer_id,
            changes.clone(),
            version,
            Some(WINDOW),
            Some(ModeId::new("test.insert")),
        );
        stage.read_only(|ctx| plugin.describe_edit(&edit, ctx.buffers())).expect("describes");
    }

    let mut server = start.clone();
    for notice in notices(&mut received) {
        let Notice::DidChange { changes: Some(changes), .. } = notice else {
            panic!("a server taking edits is sent edits, not the document");
        };
        replay(&mut server, &changes);
    }

    assert_eq!(
        server.to_string(),
        after_both.to_string(),
        "the server ends up where the buffer is"
    );
}

#[test]
fn a_renamed_file_is_found_through_a_symlink() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = dir.path().join("real");
    std::fs::create_dir(&real).expect("the real dir");
    std::fs::write(real.join("foo.rs"), "fn main() {}\n").expect("the file");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("a symlink");

    // Opened through the link, tracked under the canonical path, as the editor does it.
    let recorder = Arc::new(Recorder::default());
    let mut stage = bare_stage(&recorder);
    let buffers = Arc::clone(stage.env().buffers());
    let buffer = Buffer::from_rope_with_source(
        BufferSource::File { path: link.join("foo.rs"), load: FileLoad::Complete },
        Rope::from_str("fn main() {}\n"),
        None,
    );
    let buffer_id = buffer.id();
    let handle = engine::insert(&buffers, buffer);
    let canonical_from = real.join("foo.rs").canonicalize().expect("it exists");

    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(key("rust-analyzer"));
    track(
        &mut plugin,
        buffer_id,
        canonical_from.to_str().expect("utf-8"),
        vec![key("rust-analyzer")],
    );

    let held = Held { text: Rope::from_str("fn main() {}\n"), version: 0 };
    plugin.sent.insert(canonical_from.clone(), held.clone());

    let to = real.join("bar.rs");
    let moving = buffers.under(&canonical_from);
    std::fs::rename(&canonical_from, &to).expect("the rename");
    stage.handle_windowless(|ctx| plugin.reopen_renamed(&to, &moving, ctx));

    let canonical_to = to.canonicalize().expect("it exists now");
    assert_eq!(
        plugin.sent.get(&canonical_to),
        Some(&held),
        "and so did the record of what the servers hold, or the next edit has nothing \
             to describe itself against and resends the whole file"
    );
    assert!(!plugin.sent.contains_key(&canonical_from), "leaving nothing under the old name");
    assert_eq!(
        plugin.tracked.get(&buffer_id).expect("still tracked").path,
        canonical_to,
        "the plugin followed the file"
    );
    let buffer = buffers.get_from_handle(&handle);
    assert!(
        matches!(buffer.read().source(), BufferSource::File { path, .. } if *path == canonical_to),
        "and so did the buffer, which is what stops it saving to the old name"
    );
    assert_eq!(notices(&mut received).len(), 2, "closed under one name, opened under the other");
}

#[test]
fn an_edit_made_before_its_file_is_renamed_reaches_the_server_once() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let from = dir.path().canonicalize().expect("it exists").join("a.rs");
    let to = from.with_file_name("b.rs");
    let start = Rope::from_str("let count = 1;\n");
    std::fs::write(&from, start.to_string()).expect("the file");

    let recorder = Arc::new(Recorder::default());
    let mut stage = bare_stage(&recorder);
    let buffers = Arc::clone(stage.env().buffers());
    let buffer = Buffer::from_rope_with_source(
        BufferSource::File { path: from.clone(), load: FileLoad::Complete },
        start.clone(),
        None,
    );
    let buffer_id = buffer.id();
    let _handle = engine::insert(&buffers, buffer);

    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(key("rust-analyzer"));
    plugin.capabilities.insert(
        key("rust-analyzer"),
        Capabilities { sync: Sync::Incremental, ..Capabilities::default() },
    );
    track(&mut plugin, buffer_id, from.to_str().expect("utf-8"), vec![key("rust-analyzer")]);
    plugin.sent.insert(from.clone(), Held { text: start.clone(), version: 0 });

    let at = Position { line: 0, character: 4 };
    let insert = TextEdit { range: Range { start: at, end: at }, new_text: "mut ".into() };
    let resolved = ResolvedEdit {
        edit: WorkspaceEdit {
            changes: vec![
                Change::Edits { path: from.clone(), version: None, edits: vec![insert] },
                Change::Rename { from, to, overwrite: false, ignore_if_exists: false },
            ],
        },
        origin: None,
        reply: None,
    };
    stage.handle_windowless(|ctx| plugin.put_edit(&resolved, ctx)).expect("made");
    let edits = heard::<BufferEdited>(&recorder);
    assert!(!edits.is_empty(), "the edit is announced");
    for edit in &edits {
        stage.read_only(|ctx| plugin.describe_edit(edit, ctx.buffers())).expect("describes");
    }

    let (mut server, mut opened_at, mut changed_at) = (None, None, None);
    for notice in notices(&mut received) {
        match notice {
            Notice::DidOpen { text, version, .. } => {
                server = Some(text);
                opened_at = Some(version);
            }
            Notice::DidChange { changes: Some(changes), version, .. } => {
                replay(server.as_mut().expect("opened before it changed"), &changes);
                changed_at = Some(version);
            }
            Notice::DidClose { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(server.expect("reopened").to_string(), "let mut count = 1;\n");
    assert!(opened_at < changed_at, "opened at {opened_at:?}, changed at {changed_at:?}");
}

#[test]
fn a_renamed_file_is_repointed_and_reopened() {
    let recorder = Arc::new(Recorder::default());
    let mut stage = bare_stage(&recorder);
    let buffers = Arc::clone(stage.env().buffers());
    let buffer = Buffer::from_rope_with_source(
        BufferSource::File { path: PathBuf::from("/work/foo.rs"), load: FileLoad::Complete },
        Rope::from_str("fn main() {}\n"),
        None,
    );
    let buffer_id = buffer.id();
    let handle = engine::insert(&buffers, buffer);

    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(key("rust-analyzer"));
    track(&mut plugin, buffer_id, "/work/foo.rs", vec![key("rust-analyzer")]);

    let moving = buffers.under(Path::new("/work/foo.rs"));
    stage.handle_windowless(|ctx| plugin.reopen_renamed(Path::new("/work/bar.rs"), &moving, ctx));

    let tracked = plugin.tracked.get(&buffer_id).expect("still tracked");
    assert_eq!(tracked.path, PathBuf::from("/work/bar.rs"));
    assert_eq!(tracked.uri, uri::from_path(Path::new("/work/bar.rs")));
    let buffer = buffers.get_from_handle(&handle);
    assert!(matches!(
        buffer.read().source(),
        BufferSource::File { path, .. } if path == Path::new("/work/bar.rs")
    ));
    assert_eq!(
        notices(&mut received),
        [
            Notice::DidClose { uri: uri::from_path(Path::new("/work/foo.rs")) },
            Notice::DidOpen {
                uri: uri::from_path(Path::new("/work/bar.rs")),
                language_id: "rust".into(),
                version: 0,
                text: "fn main() {}\n".into(),
            },
        ]
    );
}

#[test]
fn a_renamed_directory_moves_every_buffer_inside_it() {
    let recorder = Arc::new(Recorder::default());
    let mut stage = bare_stage(&recorder);
    let buffers = Arc::clone(stage.env().buffers());
    let file = |path: &str| {
        engine::insert(
            &buffers,
            Buffer::from_rope_with_source(
                BufferSource::File { path: PathBuf::from(path), load: FileLoad::Complete },
                Rope::from_str("fn main() {}\n"),
                None,
            ),
        )
    };
    let code = file("/work/src/main.rs");
    let notes = file("/work/src/docs/notes.txt");
    let beside = file("/work/srcs/other.rs");

    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(key("rust-analyzer"));
    track(&mut plugin, code.id(), "/work/src/main.rs", vec![key("rust-analyzer")]);

    let moving = buffers.under(Path::new("/work/src"));
    stage.handle_windowless(|ctx| plugin.reopen_renamed(Path::new("/work/lib"), &moving, ctx));

    let path_of = |buffer_id| {
        let buffer = buffers.get(buffer_id).expect("open");
        buffer.read().source().path().expect("a file buffer").to_path_buf()
    };
    assert_eq!(path_of(code.id()), PathBuf::from("/work/lib/main.rs"));
    assert_eq!(path_of(notes.id()), PathBuf::from("/work/lib/docs/notes.txt"), "no server");
    assert_eq!(path_of(beside.id()), PathBuf::from("/work/srcs/other.rs"));
    assert_eq!(plugin.tracked[&code.id()].path, PathBuf::from("/work/lib/main.rs"));
    let uris: Vec<_> = notices(&mut received)
        .into_iter()
        .map(|notice| match notice {
            Notice::DidClose { uri } | Notice::DidOpen { uri, .. } => uri,
            other => panic!("not a close or open: {other:?}"),
        })
        .collect();
    assert_eq!(
        uris,
        [
            uri::from_path(Path::new("/work/src/main.rs")),
            uri::from_path(Path::new("/work/lib/main.rs")),
        ],
        "the tracked file closed and reopened"
    );
    assert_eq!(heard::<BufferRetargeted>(&recorder).len(), 2, "both moves are announced");
}

mod ask;
pub(crate) mod sync;
