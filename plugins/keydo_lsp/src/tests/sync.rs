use std::fs;

use keydo_core::action::invocation::ActionInvocation;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::save::SaveTarget;
use keydo_core::catalog::Catalogs;
use keydo_core::config::EditorConfig;
use keydo_core::context::EngineEnv;
use keydo_core::event::AnyEvent;
use keydo_core::event::Event;
use keydo_core::syntax::config::LanguageConfig;
use keydo_core::test::engine;
use keydo_core::test::engine::Plugged;
use keydo_core::test::engine::Recorder;
use keydo_core::test::engine::Stage;
use keydo_core::transaction::Transaction;
use serde_json::json;
use tempfile::TempDir;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::diagnostic::Diagnostics;
use crate::diagnostic::PublishedDiagnostics;
use crate::extension::Reopen;
use crate::servers::Outbound;
use crate::*;

/// A plugin serving Rust through one fake server, and a stage over a file of its own.
pub(crate) struct Serving {
    pub(crate) plugged: Plugged<LspPlugin>,
    pub(crate) server: ServerKey,
    pub(crate) received: UnboundedReceiver<Outbound>,
    pub(crate) stage: Stage,
    path: PathBuf,
    recorder: Arc<Recorder>,
    _dir: TempDir,
}

impl Serving {
    pub(crate) fn new(text: &str) -> Self {
        Self::with_catalogs(text, |_| ())
    }

    /// The same, over catalogs `edit` has changed.
    pub(crate) fn with_catalogs(text: &str, edit: impl FnOnce(&mut Catalogs)) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("a canonical root");
        let path = root.join("main.rs");
        fs::write(&path, text).expect("write");
        let mut catalogs = Catalogs::new();
        catalogs.catalog_mut().set(ServerConfig::new("fake", "keydo-fake-server"));
        let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").expect("bundled");
        rust.language_servers = vec!["fake".into()];
        edit(&mut catalogs);
        let mut env = engine::env_with_catalogs(EditorConfig::default(), catalogs);
        let mut plugged = Plugged::new(LspPlugin::default(), &mut env);
        let plugin = plugged.plugin();
        let server = ServerKey { name: "fake".into(), root: root.clone() };
        let received = plugin.servers.connect(server.clone());
        let buffer = Self::buffer(&env, &path);
        let recorder = Arc::new(Recorder::default());
        let stage = Stage::new(env, buffer, recorder.clone()).rooted_at(root);
        Self { plugged, server, received, stage, path, recorder, _dir: dir }
    }

    fn buffer(env: &EngineEnv, path: &Path) -> Buffer {
        let configured = env.live_config().load();
        Buffer::builder()
            .with_languages(configured.runtime.languages())
            .from_file(path.to_path_buf())
            .build()
            .expect("a buffer")
    }

    pub(crate) fn buffer_id(&self) -> BufferId {
        self.stage.buffer().id()
    }

    pub(crate) fn save_as(&mut self, name: &str) {
        let id = self.buffer_id();
        self.path = self.path.with_file_name(name);
        self.stage.handle_windowless(|ctx| {
            SaveTarget::prepare(ctx.buffers(), id, self.path.clone())
                .unwrap()
                .save(None, ctx)
                .unwrap();
        });
        self.pump();
    }

    fn saved_file(&self) -> SavedFile {
        let buffer = self.stage.env().buffers().get_from_handle(self.stage.buffer());
        SavedFile::of(&buffer.read()).unwrap()
    }

    pub(crate) fn deliver<E: Event>(&mut self, payload: E::Payload) {
        self.stage.deliver::<E, _>(&mut self.plugged, payload);
    }

    /// Hands the plugin every event dispatched so far, and what those dispatch, in order.
    pub(crate) fn pump(&mut self) {
        for _ in 0..100 {
            let events = self.recorder.take();
            if events.is_empty() {
                return;
            }
            for event in events {
                self.stage.deliver_event(&mut self.plugged, event);
            }
        }
        panic!("the plugin's events still dispatch more after 100 rounds");
    }

    /// Makes `edits` with no window as author, then hands them over at once, as after a batch.
    fn edit(&mut self, edits: &[(usize, usize, &str)]) {
        let buffer = self.stage.env().buffers().get_from_handle(self.stage.buffer());
        for &(from, to, text) in edits {
            let mut buffer = buffer.write();
            let change =
                Transaction::change(buffer.rope(), [(from, to, Some(text.into()))].into_iter());
            let epoch = buffer.history().mutation_epoch();
            let configured = self.stage.env().live_config().load();
            let loader = configured.runtime.languages();
            buffer.apply(change.changes(), epoch, loader).expect("the edit applies");
        }
        for edit in self.stage.edits() {
            self.deliver::<BufferEdited>(edit);
        }
    }

    fn text(&self) -> String {
        self.stage.env().buffers().get_from_handle(self.stage.buffer()).read().rope().to_string()
    }

    /// Every event dispatched since last asked, handed to nobody.
    pub(crate) fn events(&self) -> Vec<AnyEvent> {
        self.recorder.take()
    }

    /// The actions dispatched to the window since last asked.
    pub(crate) fn actions(&self) -> Vec<ActionInvocation> {
        self.recorder.take_actions()
    }

    /// What the user has been told since last asked.
    fn told(&self) -> Vec<String> {
        let told = self.recorder.take_events::<UserNotification>();
        told.into_iter().map(|notification| notification.message).collect()
    }

    fn notices(&mut self) -> Vec<Notice> {
        tests::notices(&mut self.received)
    }
}

#[tokio::test]
async fn saving_as_closes_the_hover_and_discards_a_late_answer() {
    let mut serving = Serving::new("fn main() {}\n");
    serving.deliver::<BufferOpened>(serving.buffer_id());
    serving.deliver::<WindowOpened>(());
    let plugin = serving.plugged.plugin();
    let caps = Capabilities { hover: true, ..Capabilities::default() };
    plugin.capabilities.insert(serving.server.clone(), caps);
    serving.stage.handle(|ctx| plugin.hover(&(), ctx)).unwrap();
    let Some(Outbound::Request { reply, .. }) = tests::sent(&mut serving.received).pop() else {
        panic!("a hover request");
    };
    let id = serving.stage.buffer().id();
    serving.stage.handle(|ctx| {
        let anchor = ctx.focused_widget().typed().unwrap();
        plugin.show_hover(anchor, "previous".into(), (id, 0), ctx);
    });
    let visible = |stage: &Stage| {
        stage.read_only(|ctx| ctx.read_all::<hover::panel::HoverPanel>().next().is_some())
    };
    assert!(visible(&serving.stage));

    serving.save_as("other.rs");
    assert!(!visible(&serving.stage));
    reply(Ok(json!({ "contents": "late" })));
    serving.pump();
    assert!(!visible(&serving.stage));
}

#[tokio::test]
async fn opening_a_file_tells_its_server_what_the_buffer_holds() {
    let mut serving = Serving::new("fn main() {}\n");

    serving.deliver::<BufferOpened>(serving.buffer_id());

    let notices = serving.notices();
    let [Notice::DidOpen { uri, language_id, text, .. }] = notices.as_slice() else {
        panic!("one didOpen");
    };
    assert_eq!(*uri, uri::from_path(&serving.path));
    assert_eq!(language_id, "rust");
    assert_eq!(text.to_string(), "fn main() {}\n");
}

#[tokio::test]
async fn a_language_is_announced_by_its_protocol_id_and_served_by_its_name() {
    let mut serving = Serving::with_catalogs("fn main() {}\n", |catalogs| {
        let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").expect("bundled");
        rust.language_id = Some("rustreact".into());
    });
    let buffer_id = serving.buffer_id();
    serving.deliver::<BufferOpened>(buffer_id);

    let reopen = Reopen { server: "fake".into(), buffer_ids: vec![buffer_id] };
    let plugin = serving.plugged.plugin();
    serving.stage.handle(|ctx| plugin.reopen_documents(&reopen, ctx)).expect("reopened");
    let renamed = serving.path.with_file_name("renamed.rs");
    let moving = serving.stage.env().buffers().under(&serving.path);
    serving.stage.handle_windowless(|ctx| plugin.reopen_renamed(&renamed, &moving, ctx));

    let announced: Vec<_> = serving
        .notices()
        .into_iter()
        .filter_map(|notice| match notice {
            Notice::DidOpen { language_id, .. } => Some(language_id),
            _ => None,
        })
        .collect();
    assert_eq!(announced, ["rustreact"; 3], "opened, reopened and renamed");
}

/// A Rust file whose language names `servers`, none of which is installed.
fn serving_with(servers: &[&str]) -> Serving {
    Serving::with_catalogs("fn main() {}\n", |catalogs| {
        for name in ["absent", "missing"] {
            let command = format!("keydo-no-such-{name}");
            catalogs.catalog_mut().set(ServerConfig::new(name, command));
        }
        let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").expect("bundled");
        rust.language_servers = servers.iter().map(ToString::to_string).collect();
    })
}

#[tokio::test]
async fn servers_that_are_not_installed_are_named_only_when_something_is_asked() {
    let mut serving = serving_with(&["absent", "missing"]);
    let buffer_id = serving.buffer_id();

    serving.deliver::<BufferOpened>(buffer_id);
    serving.edit(&[(0, 0, "// top\n")]);
    serving.deliver::<BufferSaved>(serving.saved_file());
    assert_eq!(serving.told(), Vec::<String>::new());

    let plugin = serving.plugged.plugin();
    assert!(!plugin.tracked.contains_key(&buffer_id));
    serving
        .stage
        .handle(|ctx| plugin.goto::<gen_lsp_types::DefinitionRequest>(&(), ctx))
        .expect("handled");
    serving.stage.handle(|ctx| plugin.open_workspace_symbols(&(), ctx)).expect("handled");
    let named = "This file's language servers are not installed: \
                     absent (`keydo-no-such-absent`), missing (`keydo-no-such-missing`)";
    assert_eq!(serving.told(), [named, named]);

    serving.deliver::<BufferClosed>(buffer_id);
    assert!(serving.plugged.plugin().not_installed.is_empty());
}

#[tokio::test]
async fn a_save_as_cleanup_reaches_the_servers_once() {
    let mut serving = Serving::new("a \nb");
    let root = serving.path.parent().expect("a root").to_path_buf();
    fs::write(
        root.join(".editorconfig"),
        "root = true\n[*]\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n",
    )
    .expect("write");
    serving.deliver::<BufferOpened>(serving.buffer_id());

    serving.save_as("other.rs");

    assert_eq!(serving.text(), "a\nb\n");
    let held = Rope::from(serving.text());
    assert!(serving.plugged.plugin().servers_hold(&serving.path, &held));
}

#[tokio::test]
async fn saving_as_plain_text_clears_missing_servers_for_the_previous_language() {
    let mut serving = serving_with(&["absent"]);
    let id = serving.buffer_id();
    serving.deliver::<BufferOpened>(id);
    assert!(serving.plugged.plugin().not_installed.contains_key(&id));
    serving.save_as("notes.txt");
    assert!(!serving.plugged.plugin().not_installed.contains_key(&id));
}

#[tokio::test]
async fn the_installed_servers_of_a_language_run_without_the_rest() {
    let mut serving = serving_with(&["absent", "fake", "missing"]);
    let buffer_id = serving.buffer_id();

    serving.deliver::<BufferOpened>(buffer_id);

    assert_eq!(serving.notices().len(), 1, "opened on the one that runs");
    assert_eq!(serving.told(), Vec::<String>::new());
    let plugin = serving.plugged.plugin();
    assert_eq!(plugin.tracked[&buffer_id].servers, [serving.server.clone()]);
    assert!(plugin.not_installed.is_empty());
}

#[tokio::test]
async fn a_server_that_is_there_and_cannot_start_is_reported() {
    let dir = tempfile::tempdir().expect("tempdir");
    let command = dir.path().join("not-executable");
    fs::write(&command, "").expect("write");
    let mut serving = Serving::with_catalogs("fn main() {}\n", |catalogs| {
        let command = command.to_str().expect("utf-8");
        catalogs.catalog_mut().set(ServerConfig::new("broken", command));
        let rust = catalogs.catalog_mut::<LanguageConfig>().get_mut("rust").expect("bundled");
        rust.language_servers = vec!["broken".into()];
    });

    serving.deliver::<BufferOpened>(serving.buffer_id());

    let told = serving.told();
    let [message] = told.as_slice() else { panic!("told once: {told:?}") };
    assert!(message.starts_with("Could not start broken: The command `"), "{message}");
    assert!(message.contains("not-executable"), "{message}");
}

#[tokio::test]
async fn a_second_buffer_on_a_file_the_server_holds_is_tracked_and_not_announced_again() {
    let mut serving = Serving::new("fn main() {}\n");
    serving.deliver::<BufferOpened>(serving.buffer_id());
    let _opened = serving.notices();

    let second = Serving::buffer(serving.stage.env(), &serving.path);
    let second = engine::insert(serving.stage.env().buffers(), second).id();
    serving.deliver::<BufferOpened>(second);

    assert_eq!(serving.notices(), []);
    assert!(serving.plugged.plugin().tracked.contains_key(&second), "it is followed all the same");
}

#[tokio::test]
async fn edits_bring_a_server_taking_edits_to_what_the_buffer_holds() {
    let mut serving = Serving::new("fn main() {\n    let a = 1;\n}\n");
    let caps = Capabilities { sync: Sync::Incremental, ..Capabilities::default() };
    serving.plugged.plugin().capabilities.insert(serving.server.clone(), caps);
    serving.deliver::<BufferOpened>(serving.buffer_id());
    let notices = serving.notices();
    let [Notice::DidOpen { text, version: opened, .. }] = notices.as_slice() else {
        panic!("one didOpen");
    };
    let (mut server, mut version) = (text.clone(), *opened);

    serving.edit(&[(0, 0, "// top\n"), (20, 30, "let b = 22"), (5, 22, "")]);

    let changed = serving.notices();
    assert_eq!(changed.len(), 3, "one change per edit");
    for notice in changed {
        let Notice::DidChange { changes: Some(changes), version: changed, .. } = notice else {
            panic!("a server taking edits is sent edits");
        };
        assert!(changed > version, "each edit is a newer version");
        version = changed;
        tests::replay(&mut server, &changes);
    }
    assert_eq!(server.to_string(), serving.text());
}

#[tokio::test]
async fn saving_a_file_tells_its_server() {
    let mut serving = Serving::new("fn main() {}\n");
    serving.deliver::<BufferOpened>(serving.buffer_id());
    let _opened = serving.notices();

    serving.deliver::<BufferSaved>(serving.saved_file());

    assert_eq!(serving.notices(), [Notice::DidSave { uri: uri::from_path(&serving.path) }]);
}

#[tokio::test]
async fn saving_under_a_new_path_moves_the_document_without_restarting_its_server() {
    let mut serving = Serving::new("fn main() {}\n");
    let id = serving.buffer_id();
    serving.deliver::<BufferOpened>(id);
    let _opened = serving.notices();
    let buffer = serving.stage.env().buffers().get(id).unwrap();
    buffer.write().marks_mut().get_mut::<Diagnostics>();
    let path = serving.path.with_file_name("new.rs");
    let previous = serving.saved_file();
    fs::copy(&serving.path, &path).unwrap();
    engine::retarget(serving.stage.env().buffers(), &[(id, path.clone())]);
    serving.deliver::<BufferSaved>(previous.clone());
    assert!(serving.notices().is_empty());
    serving.deliver::<BufferSaved>(serving.saved_file());
    serving.deliver::<BufferSaved>(previous);

    let notices = serving.notices();
    let [
        Notice::DidClose { uri: old },
        Notice::DidOpen { uri, text, .. },
        Notice::DidSave { uri: saved },
    ] = notices.as_slice()
    else {
        panic!("expected close, open and save, got {notices:?}");
    };
    assert_eq!(old, &uri::from_path(&serving.path));
    assert_eq!(uri, &uri::from_path(&path));
    assert_eq!(saved, uri);
    assert_eq!(text.to_string(), serving.text());
    assert!(!serving.plugged.plugin().sent.contains_key(&serving.path));
    assert!(buffer.read().marks().get::<Diagnostics>().is_none());
    serving.edit(&[(0, 0, "// edit\n")]);
    assert!(matches!(serving.notices().as_slice(),
            [Notice::DidChange { uri: edited, .. }] if edited == uri));
}

#[tokio::test]
async fn a_first_save_attaches_an_untracked_buffer_to_its_language_server() {
    let mut serving = Serving::new("fn main() {}\n");
    serving.deliver::<BufferSaved>(serving.saved_file());
    assert!(matches!(serving.notices().as_slice(),
            [Notice::DidOpen { uri, .. }, Notice::DidSave { uri: saved }]
                if *uri == uri::from_path(&serving.path) && uri == saved));
}

#[tokio::test]
async fn a_diagnostic_keeps_to_its_text_when_text_goes_in_against_either_end() {
    let mut serving = Serving::new("fn main() {\n    bad();\n}\n");
    serving.deliver::<BufferOpened>(serving.buffer_id());
    let reported = serde_json::from_value(json!({
        "range": {
            "start": { "line": 1, "character": 4 },
            "end": { "line": 1, "character": 7 },
        },
        "message": "cannot find function `bad`",
    }));
    let published = PublishedDiagnostics {
        server: serving.server.clone(),
        path: serving.path.clone(),
        diagnostics: vec![reported.expect("a diagnostic")],
        version: None,
    };
    serving.deliver::<DiagnosticsPublished>(published);

    serving.edit(&[(0, 0, "// top\n"), (23, 23, "x"), (27, 27, "y")]);

    assert!(serving.text().contains("xbady"), "both went in against it");
    let buffer = serving.stage.env().buffers().get_from_handle(serving.stage.buffer());
    let buffer = buffer.read();
    let marks = buffer.marks().get::<Diagnostics>().expect("diagnostic marks");
    let [mark] = marks.iter().collect::<Vec<_>>()[..] else { panic!("one diagnostic") };
    assert!(mark.is_valid());
    assert_eq!(buffer.rope().slice(mark.range.start..mark.range.end).to_string(), "bad");
}
