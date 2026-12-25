use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::catalog::Catalogs;
use keydo_core::config::EditorConfig;
use keydo_core::keymap::LayerId;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::editor::Editor;

use super::*;

fn do_nothing(
    _: &mut Editor,
    _: &(),
    _: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(WidgetActionOutcome::done())
}

macro_rules! editor_action {
    ($action:ident, $id:literal, $title:literal) => {
        struct $action;

        impl Action for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = "";
            const CATEGORY: &'static str = "Test";
            type Params = ();
            type Target = WidgetTarget<Editor>;
        }

        register_action!($action, in *, do_nothing);
    };
}

editor_action!(Keep, "test.palette.keep", "Keep");
editor_action!(Wander, "test.palette.wander", "Wander");

/// The palette over an editor, with `typed` in it.
fn palette(typed: &str) -> CommandPaletteWidget {
    let buffer = Buffer::builder().from_rope("shown", "".into()).build().expect("a buffer");
    let env = runtime::env(EditorConfig::default());
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
    let mut aliases = Catalogs::new();
    aliases.catalog_mut().set(CommandAlias::to::<Keep>("w"));
    stage.handle(|ctx| {
        let origin = Some(ctx.focused_widget());
        let keymaps = KeymapRegistry::new();
        let mut palette =
            CommandPaletteWidget::new(ctx.actions(), &keymaps, origin, &[], aliases.catalog());
        palette.input.set_text(typed);
        palette.update_matches(ctx.actions());
        palette
    })
}

fn runs(palette: &CommandPaletteWidget) -> Option<String> {
    Some(palette.command_line_for_action(&palette.selected_action_id()?))
}

#[test]
fn an_alias_lists_its_action_first_and_once() {
    let palette = palette("w");

    assert_eq!(runs(&palette).as_deref(), Some("test.palette.keep"));
    let listed = palette.matches.iter().filter(|index| palette.all_actions[**index].id == Keep::ID);
    assert_eq!(listed.count(), 1);
}

#[test]
fn what_follows_an_alias_is_its_actions_arguments() {
    assert_eq!(runs(&palette("w a  b")).as_deref(), Some("test.palette.keep a  b"));
}

#[test]
fn completing_an_alias_keeps_its_action() {
    let mut palette = palette("w");

    assert!(palette.apply_tab_completion());

    assert_eq!(palette.input.text(), "test.palette.keep ");
    assert_eq!(runs(&palette).as_deref(), Some("test.palette.keep"));
}

#[test]
fn a_word_that_only_starts_with_an_alias_is_searched_for() {
    assert_eq!(runs(&palette("wander")).as_deref(), Some("test.palette.wander"));
}

#[test]
fn an_alias_that_cannot_be_typed_fails_the_build() {
    for name in ["", "w q", "a.b"] {
        let mut catalogs = Catalogs::new();
        catalogs.catalog_mut().set(CommandAlias::to::<Keep>(name));
        assert!(catalogs.validate().is_err(), "`{name}`");
    }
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
