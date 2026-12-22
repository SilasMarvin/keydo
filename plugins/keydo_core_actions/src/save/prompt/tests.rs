use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::time::Duration;

use keydo_core::action::ClapParams;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::events::BufferRetargeted;
use keydo_core::buffer::events::BufferSaved;
use keydo_core::buffer::events::Retarget;
use keydo_core::config::EditorConfig;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::event::AnyEvent;
use keydo_core::event::Event;
use keydo_core::mark::MarkNamespace;
use keydo_core::notification::UserNotification;
use keydo_core::selection::Selection;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Plugged;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::editor::Editor;
use keydo_stdx::range::Range;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::*;
use crate::SaveAs;
use crate::SaveAsArgs;
use crate::save::save_as;
use crate::save::save_buffer;

struct Events {
    tx: mpsc::UnboundedSender<AnyEvent>,
    actions: Recorder,
}

impl DispatchSink for Events {
    fn dispatch(&self, message: DispatchMessage) {
        match message {
            DispatchMessage::Event(event)
                if event.is::<SaveAsReady>()
                    || event.is::<BufferSaved>()
                    || event.is::<BufferRetargeted>()
                    || event.is::<UserNotification>() =>
            {
                let _ = self.tx.send(event);
            }
            DispatchMessage::Action { .. } => self.actions.dispatch(message),
            _ => {}
        }
    }
}

struct Fixture {
    stage: Stage,
    sink: Arc<Events>,
    plugin: Plugged<CoreActionsPlugin>,
    events: mpsc::UnboundedReceiver<AnyEvent>,
    root: PathBuf,
    _dir: TempDir,
}

impl Fixture {
    fn new(file: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let env = runtime::env(EditorConfig::default());
        let plugin = Plugged::new(CoreActionsPlugin, &env);
        let buffer = match file {
            None => Buffer::builder().scratch("scratch").build(),
            Some(name) => {
                let path = root.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, "original").unwrap();
                let configured = env.live_config().load();
                Buffer::builder()
                    .with_languages(configured.runtime.languages())
                    .from_file(path)
                    .build()
            }
        }
        .unwrap();
        let (tx, events) = mpsc::unbounded_channel();
        let sink = Arc::new(Events { tx, actions: Recorder::default() });
        let stage = Stage::new(env, buffer, sink.clone()).rooted_at(&root);
        Self { stage, sink, plugin, events, root, _dir: dir }
    }

    fn buffer(&self) -> SharedBuffer {
        self.stage.env().buffers().get_from_handle(self.stage.buffer())
    }

    fn save(&mut self) {
        self.stage.act::<Editor, _>(|editor, ctx| save_buffer(editor, &(), ctx)).unwrap();
        for args in self.sink.actions.take_actions_of::<SaveAs>() {
            self.stage.handle(|ctx| save_as(self.plugin.plugin(), &args, ctx)).unwrap();
        }
    }

    fn save_as(&mut self, name: Option<&str>) -> anyhow::Result<()> {
        let args = ClapParams::new(SaveAsArgs { path: name.map(PathBuf::from), buffer_id: None });
        self.stage.handle(|ctx| save_as(self.plugin.plugin(), &args, ctx))
    }

    fn paste(&mut self, path: &str) {
        self.stage.act::<Prompt, _>(|prompt, ctx| {
            prompt.handle_input(&TerminalInput::Paste(path.to_string()), ctx);
        });
    }

    fn confirm(&mut self) {
        self.stage.act::<Prompt, _>(|prompt, ctx| prompt.confirm(&(), ctx)).unwrap();
    }

    async fn next<E: Event>(&mut self) -> E::Payload {
        self.event().await.into_payload::<E>().unwrap()
    }

    async fn event(&mut self) -> AnyEvent {
        timeout(Duration::from_secs(5), self.events.recv()).await.unwrap().unwrap()
    }

    async fn commit(&mut self) {
        let staged = self.next::<SaveAsReady>().await;
        self.stage.deliver::<SaveAsReady, _>(&mut self.plugin, staged);
    }

    async fn saved_as(&mut self, from: Option<PathBuf>, to: PathBuf) {
        self.commit().await;
        let id = self.stage.buffer().id();
        assert_eq!(self.next::<BufferSaved>().await, id);
        assert_eq!(self.next::<BufferRetargeted>().await, Retarget::new(id, from, to.clone()));
        assert_eq!(self.buffer().read().source().path(), Some(to.as_path()));
        assert!(self.buffer().read().exists());
        assert_eq!(self.stage.env().buffers().holding_file(&to), [id]);
    }
}

#[tokio::test]
async fn saving_scratch_names_the_same_buffer_and_later_saves_use_the_file() {
    let mut f = Fixture::new(None);
    let path = f.root.join("hello world.rs");
    let buffer = f.buffer();
    let generation = f.stage.env().buffers().generation();
    f.stage.type_text("fn main() {}");
    f.save();
    assert!(f.stage.draw().join("\n").contains("Save As"));
    f.paste("hello world.rs");
    f.confirm();
    assert!(f.stage.window().focused_widget().typed::<Editor>().is_some());
    assert!(buffer.read().source().path().is_none());
    assert!(!path.exists());
    f.saved_as(None, path.clone()).await;
    assert!(f.stage.env().buffers().generation() > generation);
    assert!(!buffer.read().is_modified());
    assert_eq!(buffer.read().language().unwrap().config.name(), "rust");
    assert_eq!(fs::read_to_string(&path).unwrap(), "fn main() {}");
    f.stage.type_text("!");
    f.save();
    assert_eq!(f.next::<BufferSaved>().await, buffer.read().id());
    assert_eq!(fs::read_to_string(path).unwrap(), "fn main() {}!");
    assert!(!buffer.read().is_modified());
}

struct Bookmarks;

impl MarkNamespace for Bookmarks {
    const NAME: &'static str = "test.bookmarks";
    type Payload = ();
}

#[tokio::test]
async fn a_new_name_preserves_marks_selections_and_undo_and_saves_only_the_requested_revision() {
    let mut f = Fixture::new(Some("src/original.rs"));
    let original = f.root.join("src/original.rs");
    let to = f.root.join("src/copy.unknown");
    let buffer = f.buffer();
    assert!(buffer.read().language().is_some());
    f.stage.type_text("first");
    let bookmark =
        buffer.write().marks_mut().get_mut::<Bookmarks>().insert(Range { start: 1, end: 3 }, ());
    f.save_as(Some("copy.unknown")).unwrap();
    f.stage.type_text("second");
    let selection = Selection::point(2);
    f.stage.act::<Editor, _>(|editor, _| editor.set_selection(selection.clone()));
    f.saved_as(Some(original.clone()), to.clone()).await;
    assert_eq!(fs::read_to_string(&original).unwrap(), "original");
    assert_eq!(fs::read_to_string(&to).unwrap(), "firstoriginal");
    assert!(buffer.read().language().is_none());
    assert!(buffer.read().is_modified());
    assert_eq!(buffer.read().rope().to_string(), "firstsecondoriginal");
    assert_eq!(buffer.read().marks().resolve(bookmark).unwrap().range.start, 1);
    assert!(f.stage.env().buffers().holding_file(&original).is_empty());
    f.stage.act::<Editor, _>(|editor, ctx| {
        assert_eq!(editor.document().selection(), &selection);
        assert!(editor.undo(ctx.runtime()));
        assert!(!buffer.read().is_modified());
        assert!(editor.undo(ctx.runtime()));
        assert_eq!(buffer.read().rope().to_string(), "original");
        assert!(buffer.read().is_modified());
    });
}

#[test]
fn the_prompt_prefills_the_current_path_and_cancels_without_touching_either_file() {
    let mut f = Fixture::new(Some("old.rs"));
    let path = f.root.join("old.rs");
    f.stage.type_text("edit");
    f.save_as(None).unwrap();
    f.stage.act::<Prompt, _>(|prompt, ctx| {
        assert_eq!(prompt.input.text(), path.to_str().unwrap());
        prompt.cancel(&(), ctx).unwrap();
    });
    assert!(f.stage.window().focused_widget().typed::<Editor>().is_some());
    assert!(f.buffer().read().is_modified());
    assert_eq!(fs::read_to_string(path).unwrap(), "original");
    assert!(f.events.try_recv().is_err());
}

#[tokio::test]
async fn a_supplied_destination_also_requires_confirmation_and_typing_revokes_it() {
    let mut f = Fixture::new(None);
    let path = f.root.join("taken");
    fs::write(&path, "old").unwrap();
    f.stage.type_text("replacement");
    f.save_as(Some("taken")).unwrap();
    assert!(f.stage.draw().join("\n").contains("Overwrite?"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    f.paste("2");
    f.confirm();
    f.saved_as(None, f.root.join("taken2")).await;
    assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    f.save_as(Some("taken")).unwrap();
    f.confirm();
    f.saved_as(Some(f.root.join("taken2")), path.clone()).await;
    assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
}

#[tokio::test]
async fn replacing_a_file_after_the_prompt_cannot_overwrite_a_different_inode() {
    let mut f = Fixture::new(Some("old"));
    let to = f.root.join("existing");
    fs::write(&to, "one").unwrap();
    f.stage.type_text("edit");
    f.save_as(Some("existing")).unwrap();
    let swap = f.root.join("other");
    fs::write(&swap, "two").unwrap();
    fs::rename(swap, &to).unwrap();
    f.confirm();
    f.commit().await;
    assert!(f.next::<UserNotification>().await.message.contains("modified by an external process"));
    assert_eq!(fs::read_to_string(&to).unwrap(), "two");
    assert_eq!(f.buffer().read().source().path(), Some(f.root.join("old").as_path()));
    assert!(f.buffer().read().is_modified());
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 2);
}

#[tokio::test]
async fn opening_the_destination_in_another_pane_during_the_write_blocks_publication() {
    let mut f = Fixture::new(None);
    let path = f.root.join("other.rs");
    f.stage.type_text("scratch");
    f.save_as(Some("other.rs")).unwrap();
    let other = Buffer::builder().from_file(path.clone()).build().unwrap();
    let held = f.stage.env().buffers().insert(other);
    f.commit().await;
    assert!(f.next::<UserNotification>().await.message.contains("Already open"));
    assert!(!path.exists());
    assert!(f.buffer().read().source().path().is_none());
    assert_eq!(f.stage.env().buffers().holding_file(&path), [held.id()]);
    assert!(f.save_as(Some("other.rs")).is_err());
}

#[tokio::test]
async fn naming_a_new_file_never_clobbers_a_file_created_while_writing() {
    let mut f = Fixture::new(None);
    let path = f.root.join("external");
    f.save_as(Some("external")).unwrap();
    fs::write(&path, "someone else").unwrap();
    f.commit().await;
    assert!(f.next::<UserNotification>().await.message.contains("modified by an external process"));
    assert!(f.buffer().read().source().path().is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "someone else");
}

#[tokio::test]
async fn the_current_path_keeps_normal_external_change_protection() {
    let mut f = Fixture::new(Some("old"));
    f.stage.type_text("edit");
    let path = f.root.join("old");
    fs::write(&path, "outside changes").unwrap();
    f.save_as(None).unwrap();
    f.confirm();
    assert!(f.next::<UserNotification>().await.message.contains("modified by an external process"));
    assert_eq!(fs::read_to_string(path).unwrap(), "outside changes");
    assert!(f.buffer().read().is_modified());
}

#[test]
fn aliases_of_the_original_cannot_silently_change_it() {
    let mut f = Fixture::new(Some("old"));
    let path = f.root.join("old");
    symlink(&path, f.root.join("symlink")).unwrap();
    fs::hard_link(&path, f.root.join("hardlink")).unwrap();
    assert!(f.save_as(Some("symlink")).is_err());
    assert!(f.save_as(Some("hardlink")).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
}

#[test]
fn completion_cycles_matches_and_descends_into_directories() {
    let mut f = Fixture::new(None);
    fs::create_dir(f.root.join("dir")).unwrap();
    for name in ["é2", "é1", "dir/with space"] {
        fs::write(f.root.join(name), "").unwrap();
    }
    f.save();
    f.paste("é");
    f.stage.act::<Prompt, _>(|prompt, ctx| {
        for name in ["é1", "é2", "é1"] {
            prompt.complete(&(), ctx).unwrap();
            assert_eq!(prompt.input.text(), name);
        }
        prompt.handle_input(
            &TerminalInput::Key(keydo_core::keymap::KeyChord {
                code: KeyCode::Char('u'),
                modifiers: KeyModifiers::CONTROL,
            }),
            ctx,
        );
        prompt.handle_input(&TerminalInput::Paste("di".into()), ctx);
        prompt.complete(&(), ctx).unwrap();
        assert_eq!(prompt.input.text(), "dir/");
        prompt.complete(&(), ctx).unwrap();
        assert_eq!(prompt.input.text(), "dir/with space");
    });
}

#[tokio::test]
async fn a_later_save_follows_the_pending_path_and_never_writes_the_original() {
    for original in [Some("original"), None] {
        let mut f = Fixture::new(original);
        f.stage.type_text("first");
        f.save_as(Some("next")).unwrap();
        f.stage.type_text("second");
        f.save();
        f.commit().await;
        let events = [f.event().await, f.event().await, f.event().await];
        assert_eq!(events.iter().filter(|event| event.is::<BufferSaved>()).count(), 2);
        assert!(events.iter().any(AnyEvent::is::<BufferRetargeted>));
        if let Some(name) = original {
            assert_eq!(fs::read_to_string(f.root.join(name)).unwrap(), "original");
        }
        let saved = fs::read_to_string(f.root.join("next")).unwrap();
        assert_eq!(saved, format!("firstsecond{}", original.unwrap_or_default()));
        assert!(!f.buffer().read().is_modified());
    }
}

#[tokio::test]
async fn a_later_save_does_not_fall_back_to_the_original_on_failure() {
    let mut f = Fixture::new(Some("original"));
    f.stage.type_text("first");
    f.save_as(Some("next")).unwrap();
    f.stage.type_text("second");
    f.save();
    fs::write(f.root.join("next"), "outside").unwrap();
    f.commit().await;
    f.next::<UserNotification>().await;
    f.next::<UserNotification>().await;
    assert_eq!(fs::read_to_string(f.root.join("original")).unwrap(), "original");
    assert_eq!(fs::read_to_string(f.root.join("next")).unwrap(), "outside");
    assert_eq!(f.buffer().read().save_path(), Some(f.root.join("original")));
    assert!(f.buffer().read().is_modified());
}

#[tokio::test]
async fn a_picker_can_name_another_buffer_without_changing_the_active_one() {
    let mut f = Fixture::new(Some("shown"));
    let active = f.stage.buffer().id();
    let other = Buffer::builder().scratch("picked").build().unwrap();
    let picked = f.stage.env().buffers().insert(other);
    let args = ClapParams::new(SaveAsArgs::for_buffer(picked.id()));
    f.stage.handle(|ctx| save_as(f.plugin.plugin(), &args, ctx)).unwrap();
    f.paste("new.rs");
    f.confirm();
    f.commit().await;
    assert_eq!(f.next::<BufferSaved>().await, picked.id());
    assert_eq!(f.next::<BufferRetargeted>().await.buffer_id, picked.id());
    assert_eq!(f.stage.read_only(|ctx| ctx.active_buffer_id()), Some(active));
    assert_eq!(f.stage.env().buffers().holding_file(&f.root.join("new.rs")), [picked.id()]);
    assert_eq!(fs::read_to_string(f.root.join("shown")).unwrap(), "original");
}

#[test]
fn a_dangling_symlink_already_held_by_a_buffer_reserves_its_destination() {
    let mut f = Fixture::new(None);
    let link = f.root.join("link");
    symlink("absent", &link).unwrap();
    let opened = Buffer::builder().from_file(link).build().unwrap();
    let _handle = f.stage.env().buffers().insert(opened);
    assert!(f.save_as(Some("absent")).unwrap_err().to_string().contains("Already open"));
    assert!(!f.root.join("absent").exists());
}

#[tokio::test]
async fn redirecting_a_symlink_while_the_prompt_is_open_denies_the_overwrite() {
    let mut f = Fixture::new(None);
    f.stage.type_text("mine");
    let link = f.root.join("link");
    for name in ["one", "two"] {
        fs::write(f.root.join(name), name).unwrap();
    }
    symlink("one", &link).unwrap();
    f.save_as(Some("link")).unwrap();
    fs::remove_file(&link).unwrap();
    symlink("two", &link).unwrap();
    f.confirm();
    f.commit().await;
    assert!(f.next::<UserNotification>().await.message.contains("modified by an external process"));
    assert!(f.buffer().read().source().path().is_none());
    for name in ["one", "two"] {
        assert_eq!(fs::read_to_string(f.root.join(name)).unwrap(), name);
    }
}

#[test]
fn the_prompt_only_adds_a_row_for_errors() {
    let mut f = Fixture::new(None);
    let rows = |f: &Fixture| {
        let area = f.stage.read_only(|ctx| ctx.area_of(ctx.focused_widget().id()).unwrap());
        PopupFrame::inner(area).height
    };
    f.save();
    assert_eq!(rows(&f), 1);
    f.confirm();
    assert_eq!(rows(&f), 2);
    assert!(f.stage.draw().join("\n").contains("Enter a filename"));
    f.paste("taken");
    assert_eq!(rows(&f), 1);
    fs::write(f.root.join("taken"), "original").unwrap();
    f.confirm();
    assert_eq!(rows(&f), 1);
    assert!(f.stage.draw().join("\n").contains("Overwrite?"));
}

#[test]
fn invalid_destinations_leave_the_prompt_editable() {
    let mut f = Fixture::new(None);
    f.save();
    f.paste("missing/name");
    f.stage.act::<Prompt, _>(|prompt, ctx| {
        prompt.complete(&(), ctx).unwrap();
        assert!(prompt.error.as_deref().unwrap().contains("Cannot read"));
        assert_eq!(prompt.input.text(), "missing/name");
    });
    f.confirm();
    f.stage.act::<Prompt, _>(|prompt, ctx| {
        assert!(prompt.error.is_some());
        assert_eq!(prompt.input.text(), "missing/name");
        prompt.cancel(&(), ctx).unwrap();
    });
    assert!(!f.root.join("missing").exists());
    assert!(f.buffer().read().source().path().is_none());
}
