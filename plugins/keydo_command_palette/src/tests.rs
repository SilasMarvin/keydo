use std::sync::Arc;

use keydo_core::action::Switch;
use keydo_core::config::EditorConfig;
use keydo_core::keymap::LayerId;
use keydo_core::notification::UserNotification;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::editor::Editor;

use super::*;

fn done<P>(
    _: &mut Editor,
    _: &P,
    _: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(WidgetActionOutcome::done())
}

macro_rules! editor_action {
    ($action:ident, $id:literal, $title:literal, $params:ty) => {
        struct $action;

        impl Action for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $title;
            const CATEGORY: &'static str = "Test";
            type Params = $params;
            type Target = WidgetTarget<Editor>;
        }

        register_action!($action, in *, done);
    };
}

editor_action!(ToggleInlayHints, "test_lsp.toggle_inlay_hints", "Toggle Inlay Hints", Switch);
editor_action!(ToggleBlame, "test_git.toggle_blame", "Toggle Blame", ());
editor_action!(SetWrap, "test.set_wrap", "Set Wrap", Switch);
editor_action!(GotoNextHunk, "test_git.goto_next_hunk", "Go to Next Hunk", ());
editor_action!(SaveAs, "test.save_as", "Save As", String);
editor_action!(SaveAsSet, "test.save_as_set", "Save As Set", ());
editor_action!(SaveBuffer, "test.save_buffer", "Save Buffer", ());
editor_action!(Undo, "test.undo", "Undo", ());
editor_action!(UseTabs, "test.use_tabs", "Use Tabs", ());
editor_action!(SetWrapWidth, "test.set_wrap_width", "Set Wrap Width", u16);

/// A palette opened over an editor, and what it sends.
struct Palette {
    stage: Stage,
    sent: Arc<Recorder>,
}

impl Palette {
    fn open() -> Self {
        let sent = Arc::new(Recorder::default());
        let buffer = keydo_core::buffer::core::Buffer::builder()
            .from_rope("notes", "one\n".into())
            .build()
            .expect("buffer");
        let mut stage = Stage::new(runtime::env(EditorConfig::default()), buffer, sent.clone());
        stage.handle(|ctx| CommandPalettePlugin::new().show(&(), ctx)).expect("shown");
        Self { stage, sent }
    }

    fn act<R>(
        &mut self,
        act: impl FnOnce(&mut CommandPaletteWidget, &mut CtxMut<'_, Of<CommandPaletteWidget>>) -> R,
    ) -> R {
        self.stage.act(act)
    }

    /// Replaces what is typed, as editing it to `text` would.
    fn edit_to(&mut self, text: &str) {
        self.act(|palette, ctx| {
            palette.input.set_text(text);
            palette.update_matches(ctx.actions());
        });
    }

    fn accept(&mut self) {
        self.act(|palette, ctx| palette.accept(&(), ctx)).expect("accepted");
    }

    fn text(&mut self) -> String {
        self.act(|palette, _| palette.input.text())
    }

    fn selected(&mut self) -> String {
        self.act(|palette, _| palette.selected_action_id()).expect("a selection")
    }
}

#[test]
fn arguments_after_part_of_an_id_go_to_the_action_it_finds() {
    for part in ["test_lsp.toggle_inlay_", "toggle_inlay_"] {
        let mut palette = Palette::open();
        palette.edit_to(&format!("{part} off"));
        assert_eq!(palette.selected(), ToggleInlayHints::ID);

        palette.accept();

        let params = palette.sent.take_actions_of::<ToggleInlayHints>();
        assert_eq!(params.iter().map(|it| **it).collect::<Vec<_>>(), [Switch::Off]);
        assert!(palette.sent.take_actions().is_empty());
    }
}

#[test]
fn typing_arguments_keeps_the_action_selected() {
    let mut palette = Palette::open();
    palette.edit_to("test.set_wrap");
    assert_eq!(palette.selected(), SetWrap::ID, "an id in full comes first");
    palette.act(|palette, ctx| palette.select_next(&(), ctx)).expect("moved");
    let selected = palette.selected();
    assert_ne!(selected, SetWrap::ID);

    palette.edit_to("test.set_wrap 80");

    assert_eq!(palette.selected(), selected);
}

#[test]
fn words_that_name_no_id_are_all_searched_for() {
    let mut palette = Palette::open();
    palette.edit_to("toggle blame");

    palette.accept();

    assert_eq!(palette.sent.take_actions_of::<ToggleBlame>().len(), 1);
}

/// What Enter leaves in the input for `typed`, or `None` if it ran something.
fn completed(typed: &str) -> Option<String> {
    let mut palette = Palette::open();
    palette.edit_to(typed);
    palette.accept();
    palette.sent.take_actions().is_empty().then(|| palette.text())
}

#[test]
fn arguments_after_a_title_are_shown_before_the_action_runs() {
    for (typed, command) in [
        ("toggle inlay hints off", "test_lsp.toggle_inlay_hints off"),
        ("inlay hint on", "test_lsp.toggle_inlay_hints on"),
        ("wrap width 80", "test.set_wrap_width 80"),
        ("save file", "test.save_as file"),
        ("save as a", "test.save_as a"),
        ("save as blame", "test.save_as blame"),
        ("save as s", "test.save_as_set "),
    ] {
        assert_eq!(completed(typed).as_deref(), Some(command), "{typed}");
    }

    let mut palette = Palette::open();
    palette.edit_to("toggle inlay hints off");
    palette.accept();
    palette.accept();
    let params = palette.sent.take_actions_of::<ToggleInlayHints>();
    assert_eq!(params.iter().map(|it| **it).collect::<Vec<_>>(), [Switch::Off]);
}

#[test]
fn a_part_of_several_ids_is_shown_before_it_runs() {
    let shown = completed("set_wra 80").expect("nothing ran");
    assert!(shown.starts_with("test.set_wrap") && shown.ends_with(" 80"), "{shown}");
}

#[test]
fn words_after_a_whole_title_are_kept_and_others_only_if_the_action_takes_them() {
    for (typed, command) in [
        ("toggle inlay hints sideways", "test_lsp.toggle_inlay_hints sideways"),
        ("save as my file.txt", "test.save_as my file.txt"),
        ("inlay hnts", "test_lsp.toggle_inlay_hints "),
    ] {
        assert_eq!(completed(typed).as_deref(), Some(command), "{typed}");
    }
}

#[test]
fn an_action_found_by_other_words_is_shown_before_it_runs() {
    assert_eq!(completed("blame off").as_deref(), Some("test_git.toggle_blame "));
}

#[test]
fn words_that_all_name_an_action_run_it() {
    assert_eq!(completed("toggle inlay hints"), None);
    assert_eq!(completed("hint inlay"), None);
    assert_eq!(completed("goto next hunk"), None);
}

#[test]
fn an_action_found_without_the_arguments_it_needs_is_completed() {
    let mut palette = Palette::open();
    palette.edit_to("wrap width");

    palette.accept();
    assert_eq!(palette.text(), format!("{} ", SetWrapWidth::ID));
    assert!(palette.sent.take_actions().is_empty());
    assert!(palette.sent.take_events::<UserNotification>().is_empty());

    palette.accept();
    assert_eq!(palette.sent.take_events::<UserNotification>().len(), 1, "says what is missing");
}

#[test]
fn arguments_an_action_refuses_are_reported() {
    let mut palette = Palette::open();
    palette.edit_to("toggle_inlay_ sideways");

    palette.accept();

    assert_eq!(palette.sent.take_events::<UserNotification>().len(), 1);
    assert_eq!(palette.text(), "toggle_inlay_ sideways");
}

#[test]
fn completing_keeps_the_arguments_typed() {
    let mut palette = Palette::open();
    palette.edit_to("toggle_inlay_ off");

    palette.act(|palette, ctx| palette.complete(&(), ctx)).expect("completed");

    assert_eq!(palette.text(), format!("{} off", ToggleInlayHints::ID));
}

#[test]
fn a_binding_lists_its_own_title_and_none_when_it_goes_by_its_actions() {
    let mut keymaps = KeymapRegistry::new();
    let layer = keymaps.push_layer(LayerId::new("user"), 0);
    layer.bind::<CommandPaletteMode>().action::<OpenCommandPalette>().keys("a");
    layer.bind::<CommandPaletteMode>().action::<OpenCommandPalette>().title("Commands").keys("b");

    let bindings = bindings_for_action(&ActionId::of::<OpenCommandPalette>(), &keymaps);

    let titles: Vec<_> =
        bindings.iter().map(|it| (it.sequence.as_str(), it.title.as_str())).collect();
    assert_eq!(titles, [("a", ""), ("b", "Commands")]);
}

#[test]
fn an_action_picked_by_hand_runs_unless_that_drops_its_arguments() {
    let pick = |typed: &str, id: &str| {
        let mut palette = Palette::open();
        palette.edit_to(typed);
        palette.act(|palette, _| {
            let is_wanted = |index: &usize| palette.all_actions[*index].id == id;
            palette.selected = palette.matches.iter().position(is_wanted).expect("found");
            palette.is_picked = true;
        });
        palette.accept();
        palette
    };
    let mut palette = pick("test", ToggleBlame::ID);
    assert_eq!(palette.sent.take_actions_of::<ToggleBlame>().len(), 1);

    palette = pick("test off", ToggleInlayHints::ID);
    assert!(palette.sent.take_actions().is_empty());
    assert_eq!(palette.text(), "test_lsp.toggle_inlay_hints off");

    palette = pick("toggle off inlay", ToggleInlayHints::ID);
    assert!(palette.sent.take_actions().is_empty());
}

#[test]
fn moving_the_selection_picks_it_until_the_search_changes() {
    let mut palette = Palette::open();
    palette.edit_to("toggle");
    palette.act(|palette, ctx| palette.select_next(&(), ctx)).expect("moved");
    assert!(palette.act(|palette, _| palette.is_picked));
    palette.edit_to("toggle b");
    assert!(!palette.act(|palette, _| palette.is_picked));
}

#[test]
fn words_that_several_actions_share_are_shown_before_one_runs() {
    for typed in ["toggle", "u", "set wr"] {
        assert!(completed(typed).is_some(), "{typed}");
    }
    for typed in ["undo", "hunk", "set wrap", "goto next hunk"] {
        assert_eq!(completed(typed), None, "{typed}");
    }
}

#[test]
fn an_action_that_every_word_names_comes_first() {
    for (typed, id) in [("save b", SaveBuffer::ID), ("toggle in", ToggleInlayHints::ID)] {
        let mut palette = Palette::open();
        palette.edit_to(typed);
        assert_eq!(palette.selected(), id, "{typed}");
    }
}
