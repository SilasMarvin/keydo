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

#[test]
fn arguments_after_a_title_go_to_the_action() {
    for (typed, switch) in [
        ("toggle inlay hints off", Switch::Off),
        ("inlay hints on", Switch::On),
        ("inlay hint off", Switch::Off),
        ("toggle inlay hints", Switch::Toggle),
    ] {
        let mut palette = Palette::open();
        palette.edit_to(typed);

        palette.accept();

        let params = palette.sent.take_actions_of::<ToggleInlayHints>();
        assert_eq!(params.iter().map(|it| **it).collect::<Vec<_>>(), [switch], "{typed}");
    }

    let mut palette = Palette::open();
    palette.edit_to("wrap width 80");
    palette.accept();
    let params = palette.sent.take_actions_of::<SetWrapWidth>();
    assert_eq!(params.iter().map(|it| **it).collect::<Vec<_>>(), [80]);
}

#[test]
fn words_that_are_not_its_arguments_do_not_run_an_action() {
    let mut palette = Palette::open();
    palette.edit_to("toggle inlay hints sideways");

    palette.accept();

    assert!(palette.sent.take_actions().is_empty());
    assert_eq!(palette.text(), format!("{} sideways", ToggleInlayHints::ID));
    assert_eq!(palette.sent.take_events::<UserNotification>().len(), 1, "says what is wrong");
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
    assert_eq!(palette.text(), format!("{} sideways", ToggleInlayHints::ID));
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
