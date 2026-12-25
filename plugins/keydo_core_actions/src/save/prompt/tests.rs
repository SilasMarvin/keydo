use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::sync::Arc;

use keydo_core::action::ActionParams;
use keydo_core::action::ClapParams;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::events::BufferRetargeted;
use keydo_core::buffer::events::BufferSaved;
use keydo_core::buffer::events::Retarget;
use keydo_core::buffer::events::SavedFile;
use keydo_core::config::EditorConfig;
use keydo_core::indent::IndentStyle;
use keydo_core::line_ending::LineEnding;
use keydo_core::mark::MarkNamespace;
use keydo_core::notification::UserNotification;
use keydo_core::selection::Selection;
use keydo_core::syntax::LanguageRegistry;
use keydo_core::test::engine;
use keydo_core::test::engine::Recorder;
use keydo_core::test::engine::Stage;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use keydo_stdx::error::with_causes;
use keydo_stdx::range::Range;
use tempfile::TempDir;

use super::*;
use crate::CloseWindow;
use crate::SaveAs;
use crate::SaveAsArgs;
use crate::SaveBufferArgs;
use crate::save::save_all;
use crate::save::save_and_close;
use crate::save::save_as;
use crate::save::save_buffer;

struct Fixture {
    stage: Stage,
    sink: Arc<Recorder>,
    root: PathBuf,
    _dir: TempDir,
}

/// Runs `test` with a worker for background saves, then waits for every save it queued.
fn joined<R>(test: impl FnOnce() -> R) -> R {
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let _entered = runtime.enter();
    test()
}

const CLOSE_WINDOW: &str = "keydo_core_actions.close_window";

impl Fixture {
    fn new(file: Option<&str>) -> Self {
        Self::with_editor(file, EditorConfig::default())
    }

    fn with_editor(file: Option<&str>, editor: EditorConfig) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut actions = engine::Actions::new();
        actions.register_linked().unwrap();
        actions.register_plugin_action::<CloseWindow>().unwrap();
        let env = engine::env_with_actions(editor, actions.finish());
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
        let sink = Arc::new(Recorder::default());
        let stage = Stage::new(env, buffer, sink.clone()).rooted_at(&root);
        Self { stage, sink, root, _dir: dir }
    }

    fn buffer(&self) -> SharedBuffer {
        self.stage.env().buffers().get_from_handle(self.stage.buffer())
    }

    fn save(&mut self) {
        self.save_with(ClapParams::default());
    }

    fn save_then_close(&mut self) {
        self.save_with(ClapParams::parse(&["--then".into(), CLOSE_WINDOW.into()]).unwrap());
    }

    fn save_with(&mut self, args: ClapParams<SaveBufferArgs>) {
        self.stage.act::<Editor, _>(|editor, ctx| save_buffer(editor, &args, ctx)).unwrap();
        for args in self.sink.take_actions_of::<SaveAs>() {
            self.stage.handle(|ctx| save_as(&mut CoreActionsPlugin, &args, ctx)).unwrap();
        }
    }

    fn save_as(&mut self, name: Option<&str>) -> anyhow::Result<()> {
        let args = ClapParams::new(SaveAsArgs {
            path: name.map(PathBuf::from),
            buffer_id: None,
            then: None,
        });
        self.stage.handle(|ctx| save_as(&mut CoreActionsPlugin, &args, ctx))
    }

    fn paste(&mut self, path: &str) {
        self.stage.act::<Prompt, _>(|prompt, ctx| {
            prompt.handle_input(&TerminalInput::Paste(path.to_string()), ctx);
        });
    }

    fn confirm(&mut self) {
        self.stage.act::<Prompt, _>(|prompt, ctx| prompt.confirm(&(), ctx)).unwrap();
    }

    fn assert_error(&mut self, message: &str) {
        self.stage.act::<Prompt, _>(|prompt, _| {
            let error = prompt.error.as_deref().expect("error in prompt");
            assert!(error.contains(message), "{error}");
            assert!(prompt.overwrite.is_none());
        });
        assert!(self.sink.take_events::<BufferSaved>().is_empty());
        assert!(self.sink.take_events::<BufferRetargeted>().is_empty());
        assert!(self.sink.take_events::<UserNotification>().is_empty());
    }

    fn saved_as(&self, from: Option<PathBuf>, to: PathBuf) {
        let id = self.stage.buffer().id();
        assert_eq!(
            self.sink.take_events::<BufferSaved>(),
            [SavedFile::of(&self.buffer().read()).unwrap()]
        );
        assert_eq!(
            self.sink.take_events::<BufferRetargeted>(),
            [Retarget::new(id, from, to.clone())]
        );
        assert_eq!(self.buffer().read().source().path(), Some(to.as_path()));
        assert!(self.buffer().read().exists());
        assert_eq!(self.stage.env().buffers().holding_file(&to), [id]);
    }
}

#[test]
fn invalid_save_arguments_cannot_be_reinterpreted_as_a_different_save() {
    for argv in [["two", "names"], ["--buffer-id", "abc"]] {
        assert!(ClapParams::<SaveAsArgs>::parse(&argv.map(str::to_owned)).is_err());
    }
    assert!(ClapParams::<SaveBufferArgs>::parse(&["--typo".into()]).is_err());
    let args = ClapParams::<SaveAsArgs>::parse(&["--".into(), "-file name".into()]).unwrap();
    assert_eq!(args.path.as_deref(), Some(Path::new("-file name")));
}

#[test]
fn saving_scratch_names_the_same_buffer_and_later_saves_use_the_file() {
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
    f.saved_as(None, path.clone());
    assert!(f.stage.env().buffers().generation() > generation);
    assert_eq!(buffer.read().source_generation(), 1);
    assert!(!buffer.read().is_modified());
    assert_eq!(buffer.read().language().unwrap().config.name(), "rust");
    assert_eq!(fs::read_to_string(&path).unwrap(), "fn main() {}");
    f.stage.type_text("!");
    joined(|| f.save());
    assert_eq!(f.sink.take_events::<BufferSaved>(), [SavedFile::of(&buffer.read()).unwrap()]);
    assert_eq!(fs::read_to_string(path).unwrap(), "fn main() {}!");
    assert_eq!(buffer.read().source_generation(), 1);
    assert!(!buffer.read().is_modified());
}

#[test]
fn save_as_uses_the_destination_editorconfig_for_this_write_and_later_edits() {
    let mut f = Fixture::new(None);
    fs::write(
        f.root.join(".editorconfig"),
        "root = true\n[*.txt]\nindent_style = tab\nend_of_line = crlf\ncharset = latin1\n",
    )
    .unwrap();
    f.stage.type_text("café");
    f.save_as(Some("note.txt")).unwrap();
    let path = f.root.join("note.txt");
    assert_eq!(fs::read(&path).unwrap(), b"caf\xe9");
    let buffer = f.buffer();
    assert_eq!(buffer.read().indentation(&EditorConfig::default()).style(), IndentStyle::Tabs);
    assert_eq!(buffer.read().line_ending(), LineEnding::Crlf);
    f.stage.type_text("!");
    joined(|| f.save_as(Some("note.txt"))).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"caf\xe9!");
    let reopened = Buffer::builder().from_file(path).build().unwrap();
    assert_eq!(reopened.rope().to_string(), "café!");
}

#[test]
fn a_copy_of_configured_utf16_reopens_without_the_original_editorconfig() {
    for (encoding, bom) in [("utf-16le", [0xff, 0xfe]), ("utf-16be", [0xfe, 0xff])] {
        let mut f = Fixture::new(None);
        fs::write(
            f.root.join(".editorconfig"),
            format!("root = true\n[*.wide]\ncharset = {encoding}\n"),
        )
        .unwrap();
        f.stage.type_text("hello");
        f.save_as(Some("first.wide")).unwrap();
        f.save_as(Some("copy.txt")).unwrap();
        let copy = f.root.join("copy.txt");
        assert!(fs::read(&copy).unwrap().starts_with(&bom));
        let reopened = Buffer::builder().from_file(copy.clone()).build().unwrap();
        assert_eq!(reopened.rope().to_string(), "hello");
        f.stage.type_text("!");
        joined(|| f.save_as(Some("copy.txt"))).unwrap();
        let reopened = Buffer::builder().from_file(copy).build().unwrap();
        assert_eq!(reopened.rope().to_string(), "hello!");
    }
}

#[test]
fn saving_in_a_parent_directory_skips_the_source_editorconfig() {
    let mut f = Fixture::new(Some("src/first.txt"));
    fs::write(f.root.join("src/.editorconfig"), "root = true\n[*.txt]\ncharset = utf-16le\n")
        .unwrap();
    f.save_as(Some("../copy.txt")).unwrap();
    let copy = f.root.join("copy.txt");
    assert_eq!(fs::read(&copy).unwrap(), b"original");
    f.saved_as(Some(f.root.join("src/first.txt")), copy);
}

#[test]
fn an_unrepresentable_destination_leaves_the_original_encoding_and_path_intact() {
    let mut f = Fixture::new(Some("original"));
    fs::write(f.root.join(".editorconfig"), "root = true\n[*.txt]\ncharset = latin1\n").unwrap();
    f.stage.type_text("界");
    assert!(f.save_as(Some("other.txt")).is_err());
    assert!(!f.root.join("other.txt").exists());
    assert!(f.buffer().read().is_modified());
    joined(|| f.save_as(Some("original"))).unwrap();
    assert_eq!(fs::read_to_string(f.root.join("original")).unwrap(), "界original");
}

#[test]
fn an_unrepresentable_destination_leaves_its_cleanup_out_of_the_buffer() {
    let mut f = Fixture::new(Some("original"));
    fs::write(
        f.root.join(".editorconfig"),
        "root = true\n[*.txt]\ncharset = latin1\ninsert_final_newline = true\n",
    )
    .unwrap();
    f.stage.type_text("界 ");
    assert!(f.save_as(Some("other.txt")).is_err());
    assert_eq!(f.buffer().read().rope().to_string(), "界 original");
    f.stage.act::<Editor, _>(|editor, ctx| assert!(editor.undo(ctx.runtime())));
    assert_eq!(f.buffer().read().rope().to_string(), "original", "one step: the typing");
}

#[test]
fn an_unwritable_directory_leaves_the_cleanup_out_of_the_buffer() {
    let mut f = Fixture::new(Some("original"));
    fs::write(f.root.join(".editorconfig"), "root = true\n[*]\ninsert_final_newline = true\n")
        .unwrap();
    let locked = f.root.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    f.stage.type_text("edit");
    let result = f.save_as(Some("locked/copy"));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result.is_err());
    assert_eq!(f.buffer().read().rope().to_string(), "editoriginal");
    assert_eq!(f.buffer().read().source().path(), Some(f.root.join("original").as_path()));
    assert!(f.sink.take_events::<BufferSaved>().is_empty());
}

struct Bookmarks;

impl MarkNamespace for Bookmarks {
    const NAME: &'static str = "test.bookmarks";
    type Payload = ();
}

#[test]
fn a_new_name_preserves_marks_selections_and_undo_and_saves_only_the_requested_revision() {
    let mut f = Fixture::new(Some("src/original.rs"));
    let original = f.root.join("src/original.rs");
    let to = f.root.join("src/copy.unknown");
    let buffer = f.buffer();
    assert!(buffer.read().language().is_some());
    f.stage.type_text("first");
    let bookmark =
        buffer.write().marks_mut().get_mut::<Bookmarks>().insert(Range { start: 1, end: 3 }, ());
    let selection = Selection::point(2);
    f.stage.act::<Editor, _>(|editor, _| editor.set_selection(selection.clone()));
    f.save_as(Some("copy.unknown")).unwrap();
    f.saved_as(Some(original.clone()), to.clone());
    assert_eq!(fs::read_to_string(&original).unwrap(), "original");
    assert_eq!(fs::read_to_string(&to).unwrap(), "firstoriginal");
    assert!(buffer.read().language().is_none());
    assert!(!buffer.read().is_modified());
    assert_eq!(buffer.read().marks().resolve(bookmark).unwrap().range.start, 1);
    assert!(f.stage.env().buffers().holding_file(&original).is_empty());
    f.stage.act::<Editor, _>(|editor, _| {
        assert_eq!(editor.document().selection(), &selection);
    });
    f.stage.type_text("second");
    assert!(buffer.read().is_modified());
    f.stage.act::<Editor, _>(|editor, ctx| {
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
    assert!(f.sink.take_events::<BufferSaved>().is_empty());
    assert!(f.sink.take_events::<BufferRetargeted>().is_empty());
}

#[test]
fn a_supplied_destination_also_requires_confirmation_and_typing_revokes_it() {
    let mut f = Fixture::new(None);
    let path = f.root.join("taken");
    fs::write(&path, "old").unwrap();
    f.stage.type_text("replacement");
    f.save_as(Some("taken")).unwrap();
    assert!(f.stage.draw().join("\n").contains("Overwrite?"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    f.paste("2");
    f.confirm();
    f.saved_as(None, f.root.join("taken2"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    f.save_as(Some("taken")).unwrap();
    f.confirm();
    f.saved_as(Some(f.root.join("taken2")), path.clone());
    assert_eq!(fs::read_to_string(&path).unwrap(), "replacement");
}

#[test]
fn a_move_away_and_back_revokes_an_overwrite_prompt() {
    let mut f = Fixture::new(Some("original"));
    let other = f.root.join("other");
    fs::write(&other, "keep").unwrap();
    f.save_as(Some("other")).unwrap();
    let id = f.stage.buffer().id();
    let store = f.stage.env().buffers();
    engine::retarget(store, &[(id, f.root.join("away"))]);
    engine::retarget(store, &[(id, f.root.join("original"))]);
    f.confirm();
    f.assert_error("changed paths");
    assert_eq!(fs::read_to_string(other).unwrap(), "keep");
}

#[test]
fn replacing_a_file_after_the_prompt_cannot_overwrite_a_different_inode() {
    let mut f = Fixture::new(Some("old"));
    let to = f.root.join("existing");
    fs::write(&to, "one").unwrap();
    f.stage.type_text("edit");
    f.save_as(Some("existing")).unwrap();
    let swap = f.root.join("other");
    fs::write(&swap, "two").unwrap();
    fs::rename(swap, &to).unwrap();
    f.confirm();
    f.assert_error("modified by an external process");
    assert_eq!(fs::read_to_string(&to).unwrap(), "two");
    assert_eq!(f.buffer().read().source().path(), Some(f.root.join("old").as_path()));
    assert!(f.buffer().read().is_modified());
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 2);
}

#[test]
fn an_overwrite_is_refused_if_another_pane_opened_the_file_during_confirmation() {
    let mut f = Fixture::new(None);
    let path = f.root.join("other.rs");
    fs::write(&path, "theirs").unwrap();
    f.stage.type_text("scratch");
    f.save_as(Some("other.rs")).unwrap();
    let other = Buffer::builder().from_file(path.clone()).build().unwrap();
    let held = engine::insert(f.stage.env().buffers(), other);
    f.confirm();
    f.assert_error("already open in Keydo");
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    assert!(f.buffer().read().source().path().is_none());
    assert_eq!(f.stage.env().buffers().holding_file(&path), [held.id()]);
    f.paste(".copy");
    f.confirm();
    f.saved_as(None, f.root.join("other.rs.copy"));
}

#[test]
fn naming_a_new_file_never_clobbers_a_file_created_after_preparation() {
    let mut f = Fixture::new(None);
    let path = f.root.join("external");
    let target = f.stage.read_only(|ctx| {
        SaveTarget::prepare(ctx.buffers(), f.stage.buffer().id(), path.clone()).unwrap()
    });
    fs::write(&path, "someone else").unwrap();
    let err = f.stage.handle_windowless(|ctx| target.save(None, ctx)).unwrap_err();
    assert!(matches!(err, save::SaveBufferError::ModifiedExternally { .. }));
    assert!(f.buffer().read().source().path().is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "someone else");
}

#[test]
fn confirming_the_current_path_saves_it_as_a_save_does() {
    let mut f = Fixture::new(Some("old"));
    f.stage.type_text("edit");
    f.save_as(None).unwrap();
    joined(|| f.confirm());
    assert!(f.stage.window().focused_widget().typed::<Editor>().is_some());
    assert_eq!(fs::read_to_string(f.root.join("old")).unwrap(), "editoriginal");
    assert_eq!(f.sink.take_events::<BufferSaved>(), [SavedFile::of(&f.buffer().read()).unwrap()]);
    assert!(f.sink.take_events::<BufferRetargeted>().is_empty());
    assert!(!f.buffer().read().is_modified());
}

#[test]
fn the_current_path_keeps_normal_external_change_protection() {
    let mut f = Fixture::new(Some("old"));
    f.stage.type_text("edit");
    let path = f.root.join("old");
    fs::write(&path, "outside changes").unwrap();
    f.save_as(None).unwrap();
    joined(|| f.confirm());
    let errors = f.sink.take_events::<UserNotification>();
    assert!(errors[0].message.contains("modified by an external process"), "{errors:?}");
    assert!(f.sink.take_events::<BufferSaved>().is_empty());
    assert_eq!(fs::read_to_string(path).unwrap(), "outside changes");
    assert!(f.buffer().read().is_modified());
}

#[test]
fn aliases_of_the_original_cannot_silently_change_it() {
    let mut f = Fixture::new(Some("old"));
    let path = f.root.join("old");
    symlink(&path, f.root.join("symlink")).unwrap();
    fs::hard_link(&path, f.root.join("hardlink")).unwrap();
    f.stage.type_text("edit");
    assert!(f.save_as(Some("old/.")).is_err());
    assert!(f.save_as(Some("old/")).is_err());
    assert!(f.save_as(Some("symlink")).is_err());
    assert!(f.save_as(Some("hardlink")).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
}

#[test]
fn an_explicit_save_as_path_returns_write_errors_to_the_caller() {
    let mut f = Fixture::new(Some("original"));
    f.stage.type_text("edit");
    fs::create_dir(f.root.join("directory")).unwrap();
    let error = with_causes(&*f.save_as(Some("directory")).unwrap_err());
    assert!(error.starts_with("Could not save \""), "{error}");
    assert!(error.ends_with("directory\": The path is not a regular file"), "{error}");
    assert!(f.buffer().read().is_modified());
    assert!(f.sink.take_events::<BufferSaved>().is_empty());
    assert!(f.sink.take_events::<UserNotification>().is_empty());
}

#[test]
fn a_picker_can_name_another_buffer_without_changing_the_active_one() {
    let mut f = Fixture::new(Some("shown"));
    let active = f.stage.buffer().id();
    let other = Buffer::builder().scratch("picked").build().unwrap();
    let picked = engine::insert(f.stage.env().buffers(), other);
    let args = ClapParams::new(SaveAsArgs::for_buffer(picked.id()));
    f.stage.handle(|ctx| save_as(&mut CoreActionsPlugin, &args, ctx)).unwrap();
    f.paste("new.rs");
    f.confirm();
    let buffer = f.stage.env().buffers().get_from_handle(&picked);
    assert_eq!(f.sink.take_events::<BufferSaved>(), [SavedFile::of(&buffer.read()).unwrap()]);
    assert_eq!(f.sink.take_events::<BufferRetargeted>()[0].buffer_id, picked.id());
    assert_eq!(f.stage.read_only(|ctx| ctx.active_buffer_id()), Some(active));
    assert_eq!(f.stage.env().buffers().holding_file(&f.root.join("new.rs")), [picked.id()]);
    assert_eq!(fs::read_to_string(f.root.join("shown")).unwrap(), "original");
}

#[test]
fn a_dangling_symlink_already_held_by_a_buffer_reserves_its_destination() {
    let mut f = Fixture::new(None);
    let link = f.root.join("link");
    symlink("middle", &link).unwrap();
    symlink("absent", f.root.join("middle")).unwrap();
    let opened = Buffer::builder().from_file(link).build().unwrap();
    let _handle = engine::insert(f.stage.env().buffers(), opened);
    let refused = with_causes(&*f.save_as(Some("absent")).unwrap_err());
    assert!(refused.starts_with("Could not save \""), "{refused}");
    assert!(refused.ends_with("absent\": The file is already open in Keydo"), "{refused}");
    assert!(!f.root.join("absent").exists());
}

#[test]
fn redirecting_a_symlink_while_the_prompt_is_open_denies_the_overwrite() {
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
    f.assert_error("modified by an external process");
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
    f.confirm();
    f.stage.act::<Prompt, _>(|prompt, ctx| {
        assert!(prompt.error.is_some());
        assert_eq!(prompt.input.text(), "missing/name");
        prompt.cancel(&(), ctx).unwrap();
    });
    assert!(!f.root.join("missing").exists());
    assert!(f.buffer().read().source().path().is_none());
}

#[test]
fn save_then_runs_its_action_only_after_a_successful_write() {
    let mut f = Fixture::new(Some("file"));
    let path = f.root.join("file");
    f.stage.type_text("a");
    joined(|| f.save_then_close());
    assert_eq!(fs::read_to_string(&path).unwrap(), "aoriginal");
    assert_eq!(f.sink.take_events::<BufferSaved>().len(), 1);
    assert_eq!(f.sink.take_actions_of::<CloseWindow>().len(), 1);

    f.stage.type_text("b");
    fs::write(&path, "outside changes").unwrap();
    joined(|| f.save_then_close());
    assert_eq!(f.sink.take_events::<UserNotification>().len(), 1);
    assert!(f.sink.take_actions_of::<CloseWindow>().is_empty());
    assert!(f.buffer().read().is_modified());
}

#[test]
fn save_and_close_keeps_the_window_when_the_write_fails() {
    let mut f = Fixture::new(Some("file"));
    let path = f.root.join("file");
    f.stage.type_text("a");
    joined(|| f.stage.act(|editor: &mut Editor, ctx| save_and_close(editor, &(), ctx))).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "aoriginal");
    assert_eq!(f.sink.take_actions_of::<CloseWindow>().len(), 1);

    f.stage.type_text("b");
    fs::write(&path, "outside changes").unwrap();
    joined(|| f.stage.act(|editor: &mut Editor, ctx| save_and_close(editor, &(), ctx))).unwrap();
    assert!(f.sink.take_actions_of::<CloseWindow>().is_empty());
}

#[test]
fn a_mistyped_continuation_fails_before_saving() {
    let mut f = Fixture::new(Some("file"));
    f.stage.type_text("a");
    let args = ClapParams::parse(&["--then".into(), "no_such.action".into()]).unwrap();
    let result = joined(|| f.stage.act::<Editor, _>(|editor, ctx| save_buffer(editor, &args, ctx)));
    assert!(result.is_err());
    assert_eq!(fs::read_to_string(f.root.join("file")).unwrap(), "original");
    assert!(f.buffer().read().is_modified());
}

#[test]
fn saving_scratch_then_runs_its_action_once_save_as_writes() {
    let mut f = Fixture::new(None);
    f.stage.type_text("text");
    f.save_then_close();
    f.paste("new.txt");
    assert!(f.sink.take_actions_of::<CloseWindow>().is_empty());
    fs::create_dir(f.root.join("new.txt")).unwrap();
    f.confirm();
    assert!(f.sink.take_actions_of::<CloseWindow>().is_empty(), "the write failed");
    f.paste(".copy");
    f.confirm();
    f.saved_as(None, f.root.join("new.txt.copy"));
    assert_eq!(f.sink.take_actions_of::<CloseWindow>().len(), 1);
}

#[test]
fn save_as_cleans_up_by_the_destination_rules_and_keeps_them() {
    let mut f = Fixture::new(None);
    fs::write(
        f.root.join(".editorconfig"),
        "root = true\n[*.txt]\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n",
    )
    .unwrap();
    f.stage.type_text("a  ");
    f.save_as(Some("note.txt")).unwrap();
    let note = f.root.join("note.txt");
    assert_eq!(fs::read_to_string(&note).unwrap(), "a\n");
    assert!(!f.buffer().read().is_modified());

    f.stage.type_text(" b ");
    joined(|| f.save());
    let saved = fs::read_to_string(&note).unwrap();
    assert_eq!(saved, f.buffer().read().rope().to_string());
    assert!(saved.lines().all(|line| !line.ends_with(' ')), "{saved:?}");
    assert!(saved.ends_with('\n'));

    f.stage.type_text("c  ");
    f.save_as(Some("notes.md")).unwrap();
    let markdown = fs::read_to_string(f.root.join("notes.md")).unwrap();
    assert!(markdown.contains("c  "), "{markdown:?}");
}

#[test]
fn save_all_cleans_up_and_saves_every_modified_file() {
    let mut editor = EditorConfig::default();
    editor.format.trim_trailing_whitespace = true;
    let mut f = Fixture::with_editor(Some("shown"), editor);
    f.stage.type_text("a ");
    let other = f.root.join("other");
    fs::write(&other, "b \n").unwrap();
    let mut buffer = Buffer::builder().from_file(other.clone()).build().unwrap();
    let insert = Transaction::change(buffer.rope(), [(0, 0, Some("x".into()))].into_iter());
    let epoch = buffer.history().mutation_epoch();
    buffer.apply(insert.changes(), epoch, &LanguageRegistry::default()).unwrap();
    let _other = engine::insert(f.stage.env().buffers(), buffer);
    let clean = f.root.join("clean");
    fs::write(&clean, "c \n").unwrap();
    let _clean = engine::insert(
        f.stage.env().buffers(),
        Buffer::builder().from_file(clean.clone()).build().unwrap(),
    );

    joined(|| f.stage.handle(|ctx| save_all(&mut CoreActionsPlugin, &(), ctx))).unwrap();
    assert_eq!(fs::read_to_string(f.root.join("shown")).unwrap(), "a original");
    assert_eq!(fs::read_to_string(&other).unwrap(), "xb\n");
    assert_eq!(fs::read_to_string(&clean).unwrap(), "c \n", "an unmodified file is left alone");
    assert_eq!(f.sink.take_events::<BufferSaved>().len(), 2);
}
