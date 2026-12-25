use std::sync::Arc;

use keydo_core::action::Switch;
use keydo_core::catalog::Catalogs;
use keydo_core::config::EditorConfig;
use keydo_core::keymap::LayerId;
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
editor_action!(Keep, "test_palette.keep", "Keep", Switch);
editor_action!(Wander, "test_palette.wander", "Wander", ());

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

    /// One that also knows `Keep` as `w`.
    fn with_alias() -> Self {
        let mut palette = Self::open();
        let mut catalogs = Catalogs::new();
        catalogs.catalog_mut().set(CommandAlias::to::<Keep>("w"));
        palette.act(|palette, ctx| palette.add_aliases(ctx.actions(), catalogs.catalog()));
        palette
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
fn words_that_name_no_id_are_all_searched_for() {
    let mut palette = Palette::open();
    palette.edit_to("toggle blame");

    palette.accept();

    assert_eq!(palette.sent.take_actions_of::<ToggleBlame>().len(), 1);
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
fn an_alias_lists_its_action_first_and_once() {
    let mut palette = Palette::with_alias();
    palette.edit_to("w");

    assert_eq!(palette.selected(), Keep::ID);
    let listed = palette.act(|palette, _| {
        let is_keep = |index: &&usize| palette.all_actions[**index].id == Keep::ID;
        palette.matches.iter().filter(is_keep).count()
    });
    assert_eq!(listed, 1);
}

#[test]
fn what_follows_an_alias_is_its_actions_arguments() {
    let mut palette = Palette::with_alias();
    palette.edit_to("w off");

    palette.accept();

    let params = palette.sent.take_actions_of::<Keep>();
    assert_eq!(params.iter().map(|it| **it).collect::<Vec<_>>(), [Switch::Off]);
}

#[test]
fn completing_an_alias_fills_in_its_actions_id() {
    let mut palette = Palette::with_alias();
    palette.edit_to("w off");

    palette.act(|palette, ctx| palette.complete(&(), ctx)).expect("completed");

    assert_eq!(palette.text(), format!("{} off", Keep::ID));
    assert_eq!(palette.selected(), Keep::ID);
}

#[test]
fn a_word_that_only_starts_with_an_alias_is_searched_for() {
    let mut palette = Palette::with_alias();
    palette.edit_to("wander");

    assert_eq!(palette.selected(), Wander::ID);
}

#[test]
fn an_alias_that_cannot_be_typed_fails_the_build() {
    for name in ["", "w q", "a.b"] {
        let mut catalogs = Catalogs::new();
        catalogs.catalog_mut().set(CommandAlias::to::<Keep>(name));
        assert!(catalogs.validate().is_err(), "`{name}`");
    }
}
