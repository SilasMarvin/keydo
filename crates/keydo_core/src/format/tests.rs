use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use clap::Parser;
use serde::Deserialize;
use serde::Serialize;
use tokio::runtime::Runtime;

use super::*;
use crate::action::Action;
use crate::action::ClapParams;
use crate::action::PluginTarget;
use crate::action::invocation::ActionInvocation;
use crate::buffer::core::BufferSource;
use crate::buffer::events::BufferSaved;
use crate::buffer::save::SaveTarget;
use crate::buffer::save::request_save;
use crate::catalog::Catalogs;
use crate::plugin::Plugin;
use crate::provider::Formatters;
use crate::selection::Selection;
use crate::syntax::LanguageRegistry;
use crate::syntax::config::LanguageConfig;
use crate::test::engine;
use crate::test::engine::Recorder;
use crate::test::engine::Stage;

const WINDOW: WindowId = WindowId::new(1);

struct Owner;

impl Plugin for Owner {
    type Requires = ();
}

#[derive(Debug, Default, Parser, Serialize, Deserialize)]
struct Step {
    n: u32,
}

struct Then;

impl Action for Then {
    const ID: &'static str = "test.format.then";
    const TITLE: &'static str = "Then";
    const DESCRIPTION: &'static str = "Runs after a save.";
    const CATEGORY: &'static str = "test";
    type Params = ClapParams<Step>;
    type Target = PluginTarget<Owner>;
}

fn then(n: u32) -> Option<AfterSave> {
    Some(AfterSave::new(WINDOW, ActionInvocation::of::<Then>(Step { n })))
}

/// Languages where `.fmtx` files name the formatter `fmt`, which is registered.
fn catalogs() -> Catalogs {
    let mut catalogs = Catalogs::new();
    let mut language = LanguageConfig::new("formatted");
    language.file_types = vec!["fmtx".into()];
    language.editor.format.formatter = Some("fmt".into());
    catalogs.catalog_mut::<LanguageConfig>().add(language).unwrap();
    catalogs
}

/// A window on `text` in a `.fmtx` file, saved with format-on-save, trimming and a final newline.
struct Fixture {
    stage: Stage,
    recorder: Arc<Recorder>,
    buffer: SharedBuffer,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new(text: &str) -> Self {
        Self::with(text, catalogs(), true)
    }

    /// A file of `text` in a language of `catalogs`, saved with cleanups and `on_save`.
    fn with(text: &str, catalogs: Catalogs, on_save: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.fmtx");
        fs::write(&path, text).unwrap();
        let format = FormatConfig {
            trim_trailing_whitespace: true,
            insert_final_newline: true,
            on_save,
            ..FormatConfig::default()
        };
        let env =
            engine::env_with_catalogs(EditorConfig { format, ..EditorConfig::default() }, catalogs);
        let configured = env.live_config().load();
        let buffer = Buffer::builder()
            .from_file(path.clone())
            .with_languages(configured.runtime.languages())
            .build()
            .unwrap();
        let recorder = Arc::new(Recorder::default());
        let stage = Stage::new(env, buffer, recorder.clone());
        let buffer = stage.env().buffers().get_from_handle(stage.buffer());
        Self { stage, recorder, buffer, path, _dir: dir }
    }

    fn save(&mut self, then: Option<AfterSave>) {
        let buffer = self.buffer.clone();
        self.stage.handle(|ctx| request_save(&buffer, then, ctx));
    }

    /// The request and reply sent to the formatter since last asked.
    fn requested(&self) -> (FormatRequest, FormatReply) {
        let mut requested = self.recorder.take_requests();
        assert_eq!(requested.len(), 1, "one request");
        let (name, request, reply) =
            requested.remove(0).into_parts::<Formatters>().expect("a format");
        assert_eq!(&*name, "fmt");
        (request, reply)
    }

    /// Waits for the outcome of the format asked for, hands it to core and waits for any write.
    fn answer(&mut self, runtime: &Runtime) {
        // Capped in real time, so a regression fails instead of hanging.
        let deadline = Instant::now() + Duration::from_secs(10);
        let outcomes = runtime.block_on(async {
            loop {
                let outcomes = self.recorder.take_on_loop();
                if !outcomes.is_empty() {
                    break outcomes;
                }
                assert!(Instant::now() < deadline, "the format's outcome never came back");
                tokio::task::yield_now().await;
            }
        });
        for outcome in outcomes {
            self.stage.handle_windowless(|ctx| outcome.run(ctx));
        }
        self.written(deadline);
    }

    /// Waits until any queued write has finished.
    fn written(&self, deadline: Instant) {
        // A stopping runtime drops a write yet to start, so the test waits for it here.
        while self.buffer.read().queued_save.is_some() {
            assert!(Instant::now() < deadline, "the queued save was never written");
            std::thread::yield_now();
        }
        let saving = self.buffer.read().saving();
        let wait = deadline.saturating_duration_since(Instant::now());
        assert!(saving.try_lock_for(wait).is_some(), "the write never finished");
    }

    fn type_text(&mut self, text: &str) {
        self.stage.type_text(text);
    }

    fn text(&self) -> String {
        self.buffer.read().rope.to_string()
    }

    fn on_disk(&self) -> String {
        fs::read_to_string(&self.path).unwrap()
    }

    fn steps(&self) -> Vec<u32> {
        self.recorder.take_actions_of::<Then>().iter().map(|step| step.n).collect()
    }

    fn notices(&self) -> Vec<String> {
        let notices = self.recorder.take_events::<UserNotification>();
        notices.into_iter().map(|notice| notice.message).collect()
    }
}

/// Runs `test` on a current-thread runtime whose clock moves only when a test advances it.
fn writing(test: impl FnOnce(&Runtime)) {
    let runtime =
        tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build();
    let runtime = runtime.unwrap();
    let _entered = runtime.enter();
    test(&runtime);
}

#[test]
fn a_formatted_save_is_one_undo_step_with_the_cursor_kept_on_its_text() {
    let mut fixture = Fixture::new("x = 1  \nfoo  bar");
    fixture.stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::point(13)));
    writing(|runtime| {
        fixture.save(then(1));
        let (request, reply) = fixture.requested();
        assert_eq!(request.text, "x = 1  \nfoo  bar", "asked without the cleanups");
        reply.formatted(Rope::from_str("x = 1  \r\nfoo bar"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "x = 1\nfoo bar\n", "formatted, cleaned up, in LF");
    assert_eq!(fixture.text(), "x = 1\nfoo bar\n");
    assert!(!fixture.buffer.read().is_modified());
    assert_eq!(fixture.steps(), [1]);
    let cursor = fixture.stage.read_only(|ctx| {
        let editor = ctx.read_main::<Editor>().unwrap();
        editor.document().selection().primary().cursor(fixture.buffer.read().rope.slice(..))
    });
    assert_eq!(fixture.text().chars().nth(cursor), Some('b'), "still on the b of bar");

    let mut buffer = fixture.buffer.write();
    buffer.undo(WINDOW, &LanguageRegistry::default()).expect("the format undoes");
    assert_eq!(buffer.rope.to_string(), "x = 1  \nfoo  bar");
    assert!(buffer.undo(WINDOW, &LanguageRegistry::default()).is_none(), "in one step");
}

#[test]
fn a_failed_or_abandoned_format_saves_with_cleanups_and_says_why() {
    let fails: [fn(FormatReply); 2] = [|reply| reply.failed("broken"), drop];
    for fail in fails {
        let mut fixture = Fixture::new("a  ");
        writing(|runtime| {
            fixture.save(then(1));
            fail(fixture.requested().1);
            fixture.answer(runtime);
        });

        assert_eq!(fixture.on_disk(), "a\n");
        assert_eq!(fixture.steps(), [1]);
        let notices = fixture.notices();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("unformatted"), "{notices:?}");
    }
}

#[test]
fn a_timed_out_format_saves_with_cleanups_and_ignores_the_late_answer() {
    let mut fixture = Fixture::new("a  ");
    writing(|runtime| {
        fixture.save(then(1));
        let (_, reply) = fixture.requested();
        runtime.block_on(tokio::time::sleep(FormatConfig::default().timeout));
        fixture.answer(runtime);
        reply.formatted(Rope::from_str("late"));
    });

    assert_eq!(fixture.on_disk(), "a\n");
    assert_eq!(fixture.text(), "a\n");
    assert_eq!(fixture.steps(), [1]);
    assert!(fixture.notices().iter().any(|notice| notice.contains("took longer")));
}

#[test]
fn a_text_edited_while_formatting_saves_as_it_was_asked_for() {
    let mut fixture = Fixture::new("a  ");
    writing(|runtime| {
        fixture.save(then(1));
        let (_, reply) = fixture.requested();
        fixture.type_text("b");
        reply.formatted(Rope::from_str("formatted"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "a  ", "unformatted and without cleanups");
    assert_eq!(fixture.text(), "ba  ");
    assert!(fixture.buffer.read().is_modified());
    assert_eq!(fixture.steps(), [1]);
    assert!(fixture.notices().iter().any(|notice| notice.contains("changed while formatting")));
}

#[test]
fn a_failed_write_after_a_format_runs_no_then() {
    let mut fixture = Fixture::new("a");
    writing(|runtime| {
        fixture.save(then(1));
        fs::write(&fixture.path, "external").unwrap();
        fixture.requested().1.formatted(Rope::from_str("b"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "external");
    assert!(fixture.steps().is_empty());
    let notices = fixture.notices();
    assert!(
        notices.iter().any(|notice| notice.starts_with("Could not save ")
            && notice.ends_with(": The file was modified by an external process")),
        "{notices:?}"
    );
}

#[test]
fn a_second_save_of_the_same_text_runs_its_then_after_the_same_write() {
    let mut fixture = Fixture::new("a");
    writing(|runtime| {
        fixture.save(then(1));
        fixture.save(then(2));
        fixture.requested().1.formatted(Rope::from_str("b"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "b\n");
    assert_eq!(fixture.recorder.take_events::<BufferSaved>().len(), 1);
    assert_eq!(fixture.steps(), [1, 2]);
}

#[test]
fn a_save_after_an_edit_takes_over_the_pending_one_and_its_then() {
    let mut fixture = Fixture::new("a");
    writing(|runtime| {
        fixture.save(then(1));
        let (_, first) = fixture.requested();
        fixture.type_text("b");
        fixture.save(then(2));
        let (request, second) = fixture.requested();
        first.formatted(Rope::from_str("stale"));
        fixture.answer(runtime);
        second.formatted(request.text);
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "ba\n", "the second snapshot, cleaned up");
    assert_eq!(fixture.recorder.take_events::<BufferSaved>().len(), 1);
    assert_eq!(fixture.steps(), [1, 2]);
}

#[test]
fn a_save_after_the_file_moved_takes_over_the_pending_one() {
    let mut fixture = Fixture::new("a");
    let moved = fixture.path.with_file_name("b.fmtx");
    writing(|runtime| {
        fixture.save(then(1));
        let (_, first) = fixture.requested();
        fs::rename(&fixture.path, &moved).unwrap();
        let (buffer_id, to) = (fixture.buffer.read().id, moved.clone());
        fixture.stage.handle_windowless(|ctx| drop(ctx.retarget_buffers(&[(buffer_id, to)])));
        fixture.save(then(2));
        let (request, second) = fixture.requested();
        first.formatted(Rope::from_str("stale"));
        fixture.answer(runtime);
        second.formatted(request.text);
        fixture.answer(runtime);
    });

    let notices = fixture.notices();
    assert_eq!(
        fs::read_to_string(&moved).unwrap(),
        "a\n",
        "saved to the file it moved to: {notices:?}"
    );
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(fixture.steps(), [1, 2]);
}

#[test]
fn a_file_moved_while_formatting_is_saved_formatted_at_its_new_path() {
    let mut fixture = Fixture::new("a");
    let moved = fixture.path.with_file_name("b.fmtx");
    writing(|runtime| {
        fixture.save(then(1));
        let (_, reply) = fixture.requested();
        fs::rename(&fixture.path, &moved).unwrap();
        let (buffer_id, to) = (fixture.buffer.read().id, moved.clone());
        fixture.stage.handle_windowless(|ctx| drop(ctx.retarget_buffers(&[(buffer_id, to)])));
        reply.formatted(Rope::from_str("b"));
        fixture.answer(runtime);
    });

    assert_eq!(fs::read_to_string(&moved).unwrap(), "b\n", "formatted, at the new path");
    assert_eq!(fixture.notices(), Vec::<String>::new());
    assert_eq!(fixture.steps(), [1]);
}

#[test]
fn a_buffer_closed_while_formatting_saves_unformatted_at_once() {
    let mut fixture = Fixture::new("");
    fixture.path = fixture.path.with_file_name("b.fmtx");
    fs::write(&fixture.path, "b  ").unwrap();
    let configured = fixture.stage.env().live_config().load();
    let languages = configured.runtime.languages();
    let closing = Buffer::builder().from_file(fixture.path.clone()).with_languages(languages);
    let handle = fixture.stage.env().buffers().insert(closing.build().unwrap());
    drop(configured);
    fixture.buffer = fixture.stage.env().buffers().get_from_handle(&handle);
    writing(|runtime| {
        fixture.save(then(1));
        let (_, reply) = fixture.requested();
        let id = handle.id();
        drop(handle);
        fixture.stage.handle_windowless(|ctx| ctx.remove_buffer(id)).expect("closed");
        reply.formatted(Rope::from_str("late"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "b  ", "as asked for, unformatted");
    assert_eq!(fixture.steps(), [1]);
    let notices = fixture.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].ends_with("b.fmtx unformatted. It was closed while formatting"));
}

#[test]
fn a_save_without_format_on_save_writes_without_asking_the_formatter() {
    let mut off = catalogs();
    let language = off.catalog_mut::<LanguageConfig>().get_mut("formatted").unwrap();
    language.editor.format.on_save = Some(false);
    let unset_and_off = Fixture::with("a  ", catalogs(), false);
    let overridden = Fixture::with("a  ", off, true);
    for mut fixture in [unset_and_off, overridden] {
        writing(|_| {
            fixture.save(then(1));
            fixture.written(Instant::now() + Duration::from_secs(10));
        });

        assert!(fixture.recorder.take_requests().is_empty());
        assert_eq!(fixture.on_disk(), "a\n", "with cleanups");
        assert_eq!(fixture.steps(), [1]);
    }
}

#[test]
fn a_buffer_moved_then_closed_while_formatting_is_saved_at_its_new_path() {
    let mut fixture = Fixture::new("");
    fixture.path = fixture.path.with_file_name("b.fmtx");
    fs::write(&fixture.path, "b  ").unwrap();
    let configured = fixture.stage.env().live_config().load();
    let languages = configured.runtime.languages();
    let closing = Buffer::builder().from_file(fixture.path.clone()).with_languages(languages);
    let handle = fixture.stage.env().buffers().insert(closing.build().unwrap());
    drop(configured);
    fixture.buffer = fixture.stage.env().buffers().get_from_handle(&handle);
    let moved = fixture.path.with_file_name("c.fmtx");
    writing(|runtime| {
        fixture.save(then(1));
        let (_, reply) = fixture.requested();
        fs::rename(&fixture.path, &moved).unwrap();
        let (id, to) = (handle.id(), moved.clone());
        fixture.stage.handle_windowless(|ctx| drop(ctx.retarget_buffers(&[(id, to)])));
        drop(handle);
        fixture.stage.handle_windowless(|ctx| ctx.remove_buffer(id)).expect("closed");
        reply.formatted(Rope::from_str("late"));
        fixture.answer(runtime);
    });

    assert_eq!(fs::read_to_string(&moved).unwrap(), "b  ", "as asked for, unformatted");
    assert_eq!(fixture.steps(), [1]);
}

#[test]
fn format_buffer_says_why_its_formatter_failed() {
    let mut fixture = Fixture::new("a  ");
    let buffer = fixture.buffer.clone();
    writing(|runtime| {
        fixture.stage.handle(|ctx| request_format(&buffer, ctx));
        fixture.requested().1.failed("broken");
        fixture.answer(runtime);
    });

    assert_eq!(fixture.text(), "a  ");
    let notices = fixture.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].ends_with("a.fmtx not formatted. broken"), "{notices:?}");
}

#[test]
fn format_buffer_says_why_a_buffer_with_no_formatter_is_not_formatted() {
    let mut catalogs = catalogs();
    let language = catalogs.catalog_mut::<LanguageConfig>().get_mut("formatted").unwrap();
    language.editor.format.formatter = None;
    let mut fixture = Fixture::with("a", catalogs, true);
    let buffer = fixture.buffer.clone();
    fixture.stage.handle(|ctx| request_format(&buffer, ctx));
    fixture.stage.handle(|ctx| {
        let scratch = BufferSource::Memory { name: "scratch".into() };
        let handle = ctx.insert_buffer(Buffer::from_rope_with_source(scratch, Rope::new(), None));
        request_format(&ctx.buffers().get_from_handle(&handle), ctx);
    });

    let notices = fixture.notices();
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert!(
        notices[0]
            .ends_with("a.fmtx not formatted. Its language sets no `editor.format.formatter`")
    );
    assert_eq!(notices[1], "scratch not formatted. It has no language");
    assert!(fixture.recorder.take_requests().is_empty());
}

#[test]
fn format_buffer_drops_the_format_when_its_window_shows_another_buffer() {
    let mut fixture = Fixture::new("a");
    let buffer = fixture.buffer.clone();
    writing(|runtime| {
        fixture.stage.handle(|ctx| request_format(&buffer, ctx));
        let (_, reply) = fixture.requested();
        fixture.stage.handle(|ctx| {
            let scratch = BufferSource::Memory { name: "scratch".into() };
            let handle =
                ctx.insert_buffer(Buffer::from_rope_with_source(scratch, Rope::new(), None));
            ctx.set_active_buffer(handle);
        });
        reply.formatted(Rope::from_str("b"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.text(), "a");
    let notices = fixture.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].ends_with("a.fmtx not formatted. Its window no longer shows it"));
}

#[test]
fn format_buffer_edits_in_the_window_without_saving() {
    let mut fixture = Fixture::new("a  ");
    let buffer = fixture.buffer.clone();
    writing(|runtime| {
        fixture.stage.handle(|ctx| request_format(&buffer, ctx));
        fixture.requested().1.formatted(Rope::from_str("b  "));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.text(), "b  ", "no cleanups");
    assert_eq!(fixture.on_disk(), "a  ");
    let buffer = fixture.buffer.read();
    let revision = buffer.history.current_revision();
    let window = buffer.history.selections(revision).map(|selections| selections.window);
    assert_eq!(window, Some(fixture.stage.window().id()), "the window's selection is kept");
}

#[test]
fn format_buffer_with_an_unchanged_answer_changes_nothing_quietly() {
    let mut fixture = Fixture::new("a  ");
    let buffer = fixture.buffer.clone();
    writing(|runtime| {
        fixture.stage.handle(|ctx| request_format(&buffer, ctx));
        let (request, reply) = fixture.requested();
        reply.formatted(request.text);
        fixture.answer(runtime);
    });

    assert_eq!(fixture.text(), "a  ");
    assert!(!fixture.buffer.read().is_modified());
    assert_eq!(fixture.notices(), Vec::<String>::new());
}

#[test]
fn a_format_buffer_that_lands_after_a_save_only_says_so() {
    let mut fixture = Fixture::new("a");
    let buffer = fixture.buffer.clone();
    writing(|runtime| {
        fixture.stage.handle(|ctx| request_format(&buffer, ctx));
        let (_, format_buffer) = fixture.requested();
        fixture.save(then(1));
        fixture.requested().1.formatted(Rope::from_str("b"));
        fixture.answer(runtime);
        format_buffer.formatted(Rope::from_str("c"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "b\n");
    assert_eq!(fixture.text(), "b\n");
    assert_eq!(fixture.steps(), [1]);
    assert!(fixture.notices().iter().any(|notice| notice.contains("changed while formatting")));
}

#[test]
fn save_as_writes_a_pending_save_to_the_old_file_unformatted() {
    let mut fixture = Fixture::new("a  ");
    let new_path = fixture.path.with_extension("txt");
    let id = fixture.buffer.read().id;
    writing(|runtime| {
        fixture.type_text("b");
        fixture.save(then(1));
        let (_, reply) = fixture.requested();
        fixture.stage.handle_windowless(|ctx| {
            SaveTarget::prepare(ctx.buffers(), id, new_path.clone())
                .unwrap()
                .save(None, ctx)
                .unwrap();
        });
        reply.formatted(Rope::from_str("formatted"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "ba  ", "as asked for");
    assert_eq!(fs::read_to_string(&new_path).unwrap(), "ba\n");
    assert_eq!(fixture.text(), "ba\n");
    assert_eq!(fixture.steps(), [1]);
}

#[test]
fn a_reload_drops_a_pending_save_and_says_so() {
    let mut fixture = Fixture::new("a");
    writing(|runtime| {
        fixture.save(then(1));
        let (_, reply) = fixture.requested();
        fs::write(&fixture.path, "external").unwrap();
        fixture.buffer.write().refresh_from_disk(&LanguageRegistry::default()).unwrap();
        reply.formatted(Rope::from_str("formatted"));
        fixture.answer(runtime);
    });

    assert_eq!(fixture.on_disk(), "external");
    assert_eq!(fixture.text(), "external");
    assert!(fixture.steps().is_empty());
    assert!(
        fixture
            .notices()
            .iter()
            .any(|notice| notice.ends_with("not saved. It was reloaded from disk"))
    );
}

#[test]
fn shutting_down_writes_pending_and_queued_saves_and_runs_no_then() {
    let mut fixture = Fixture::new("a  ");
    let plain_path = fixture.path.with_extension("txt");
    fs::write(&plain_path, "p").unwrap();
    let plain = Buffer::builder().from_file(plain_path.clone()).build().unwrap();
    let handle = fixture.stage.env().buffers().insert(plain);
    let plain = fixture.stage.env().buffers().get(handle.id()).unwrap();
    // The one worker is held, so the plain save stays queued until shutdown writes it.
    let runtime =
        tokio::runtime::Builder::new_current_thread().max_blocking_threads(1).build().unwrap();
    let (_release, wait) = std::sync::mpsc::channel::<()>();
    runtime.spawn_blocking(move || wait.recv());
    let _entered = runtime.enter();

    fixture.save(then(1));
    {
        let mut plain = plain.write();
        let txn = Transaction::change(&plain.rope, [(0, 0, Some("q".into()))].into_iter());
        let epoch = plain.history.mutation_epoch();
        plain.apply(txn.changes(), epoch, &LanguageRegistry::default()).unwrap();
    }
    fixture.stage.handle(|ctx| request_save(&plain, then(2), ctx));
    save::write_before_exit(fixture.stage.env().buffers());

    assert_eq!(fixture.on_disk(), "a  ", "as asked for, unformatted");
    assert_eq!(fs::read_to_string(plain_path).unwrap(), "qp\n");
    assert!(fixture.steps().is_empty());
}
