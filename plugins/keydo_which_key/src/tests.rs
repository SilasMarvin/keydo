use std::sync::Arc;

use keydo_core::action::Action;
use keydo_core::action::KeyChoices;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::GlobalConfig;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::KeymapLayer;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::keymap::LayerId;
use keydo_core::plugin::deps::ratatui::layout::Position;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::NoopEditorMovementFactory;

use super::*;

/// The mode the stage's editor is in.
struct Editing;

impl Mode for Editing {
    const ID: &'static str = "core.editor.normal";
    const TITLE: &'static str = "Editing";
    const DESCRIPTION: &'static str = "";
    const COUNTS: bool = true;
    type Widget = Editor;
}

register_mode!(Editing);

fn noop(_: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
    Ok(())
}

fn stage(mut plugin: WhichKeyPlugin, bind: impl FnOnce(&mut KeymapLayer)) -> Stage {
    let mut keymaps = KeymapRegistry::new();
    bind(keymaps.push_layer(LayerId::new("test"), 0));
    let movement = Arc::new(NoopEditorMovementFactory);
    let multiplexer = Arc::new(engine::RecordingMultiplexer::default());
    let mut config = GlobalConfig::new(movement, multiplexer);
    config.leader = KeySequence::from("Space");
    let env = engine::env_with_keys(config, keymaps);
    let buffer = TextBuffer::builder().scratch("keys").build().expect("buffer");
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
    stage.handle(|ctx| plugin.on_window_opened(&(), ctx)).expect("the menu mounts");
    stage
}

fn git(layer: &mut KeymapLayer) {
    layer.bind::<Editing>().func(noop).title("Open Yazi").keys("Leader e");
    layer.bind::<Editing>().func(noop).keys("Leader x");
    layer.bind::<Editing>().func(noop).keys("Leader u a");
    layer.bind::<Editing>().func(noop).keys("Leader u b");
    let mut git = layer.group::<Editing>("Leader g").title("Git");
    git.func(noop).title("Blame").keys("b");
}

fn shows(stage: &mut Stage, text: &str) -> bool {
    stage.draw().iter().any(|row| row.contains(text))
}

#[test]
fn it_lists_what_can_follow_and_steps_into_a_group() {
    let mut stage = stage(WhichKeyPlugin::default(), git);
    assert!(!shows(&mut stage, "Open Yazi"), "nothing is typed");

    stage.press("Space");
    let screen = stage.draw().join("\n");
    for text in ["╭ Space ─", "e  Open Yazi", "g  +Git", "u  +2 keys", "x  Inline Action"] {
        assert!(screen.contains(text), "{text:?} is missing from\n{screen}");
    }

    stage.press("g");
    assert!(shows(&mut stage, "Space g > Git"));
    assert!(shows(&mut stage, "b  Blame"));
    assert!(!shows(&mut stage, "Open Yazi"));
}

#[test]
fn it_closes_when_a_key_ends_the_sequence() {
    let mut stage = stage(WhichKeyPlugin::default(), git);
    stage.press("Space");
    assert!(shows(&mut stage, "+Git"));

    stage.press("Esc");
    assert!(!shows(&mut stage, "+Git"));
}

#[test]
fn a_count_alone_opens_nothing_and_one_before_a_sequence_does_not_stop_it() {
    let mut stage = stage(WhichKeyPlugin::default(), git);
    stage.press("3");
    assert!(!shows(&mut stage, "+Git"));

    stage.press("Space");
    assert!(shows(&mut stage, "+Git"));
}

#[test]
fn it_stays_closed_in_a_mode_it_hides_in() {
    let mut stage = stage(WhichKeyPlugin::default().hide_in::<Editing>(), git);
    stage.press("Space");
    assert!(!shows(&mut stage, "+Git"));
}

fn many(layer: &mut KeymapLayer) {
    for letter in 'a'..='z' {
        let keys = format!("g {letter}");
        layer.bind::<Editing>().func(noop).title(format!("does {letter}")).keys(keys.as_str());
    }
}

#[test]
fn many_keys_take_more_columns_and_all_show() {
    let mut stage = stage(WhichKeyPlugin::default(), many);
    stage.resize(80, 24);
    stage.press("g");
    let rows = stage.draw();
    for letter in 'a'..='z' {
        let does = format!("{letter}  does {letter}");
        assert!(rows.iter().any(|row| row.contains(&does)), "{does} is missing");
    }
    let tall = rows.iter().filter(|row| row.contains("does")).count();
    assert!(tall <= 10, "half the window, less the frame: {tall}");
}

#[test]
fn one_long_title_is_cut_off_and_every_key_still_shows() {
    let mut stage = stage(WhichKeyPlugin::default(), |layer| {
        many(layer);
        layer.bind::<Editing>().func(noop).title("long ".repeat(12)).keys("g A");
    });
    stage.resize(80, 24);
    stage.press("g");
    assert!(shows(&mut stage, "z  does z"));
    assert!(!shows(&mut stage, "more"));
}

#[test]
fn a_title_is_cut_before_the_group_after_it() {
    let mut stage = stage(WhichKeyPlugin::default(), |layer| {
        let search = layer.bind::<Editing>().func(noop);
        search.title("Search the whole workspace for text").keys("g a");
        layer.group::<Editing>("g a").title("Scoped").func(noop).keys("b");
    });
    stage.press("g");
    assert!(shows(&mut stage, "a  Search the whole worksp… +Scoped"));
}

#[test]
fn a_cut_title_never_costs_its_group_a_column() {
    let label = |title: &str, group: &str| {
        let mut stage = stage(WhichKeyPlugin::default(), |layer| {
            layer.bind::<Editing>().func(noop).title(title).keys("g a");
            layer.group::<Editing>("g a").title(group).func(noop).keys("b");
        });
        stage.press("g");
        let row = stage.draw().into_iter().find(|row| row.contains("│ a")).expect("a row for `a`");
        row.split('│').nth(1).expect("the menu's row").trim().to_owned()
    };
    // The emoji is wider than its characters are one by one.
    let emoji = label("⚠\u{fe0f} Search the whole workspace for text", "Scoped");
    assert!(emoji.ends_with("… +Scoped"), "{emoji}");
    let group = "g".repeat(31);
    assert_eq!(label("Search", &group), format!("a  +{group}"), "no room for the title");
}

/// Where the menu is and where the cursor is, with the cursor at the end of `text`.
fn menu_and_cursor(text: &str, bind: impl FnOnce(&mut KeymapLayer)) -> (Rect, Position) {
    let mut stage = stage(WhichKeyPlugin::default(), bind);
    stage.resize(80, 24);
    stage.type_text(text);
    stage.press("g");
    stage.read_only(|ctx| {
        let menu = ctx.placed().find(|placed| placed.floating).expect("the menu is up");
        (menu.area, ctx.cursor().expect("the editor shows a cursor"))
    })
}

#[test]
fn it_moves_out_of_the_cursors_way() {
    let few = |layer: &mut KeymapLayer| {
        for keys in ["g a", "g b", "g c", "g d", "g e", "g f"] {
            layer.bind::<Editing>().func(noop).title("does it").keys(keys);
        }
    };
    let bottom = "\n".repeat(22);

    let (menu, _) = menu_and_cursor(&bottom, few);
    assert_eq!((menu.right(), menu.bottom()), (80, 24), "the cursor is at the left");

    let (menu, cursor) = menu_and_cursor(&format!("{bottom}{}", "x".repeat(70)), few);
    assert_eq!((menu.x, menu.bottom()), (0, 24), "the cursor is at the right, {cursor:?}");

    let wide = |layer: &mut KeymapLayer| {
        for letter in 'a'..='z' {
            let title = format!("a title as long as they come {letter}");
            layer.bind::<Editing>().func(noop).title(title).keys(format!("g {letter}").as_str());
        }
    };
    let (menu, cursor) = menu_and_cursor(&format!("{bottom}{}", "x".repeat(40)), wide);
    assert!(!menu.contains(cursor), "{menu:?} covers both corners at the bottom, {cursor:?}");
}

#[test]
fn a_footer_that_does_not_fit_is_left_out() {
    let mut stage = stage(WhichKeyPlugin::default(), many);
    stage.resize(9, 8);
    stage.press("g");
    assert!(shows(&mut stage, "╭"));
    assert!(!shows(&mut stage, "more"));
}

#[test]
fn a_window_too_small_for_every_key_says_how_many_are_left_out() {
    let mut stage = stage(WhichKeyPlugin::default(), many);
    stage.resize(16, 8);
    stage.press("g");
    assert!(shows(&mut stage, "20 more"));
}

#[test]
fn any_window_size_draws() {
    let mut stage = stage(WhichKeyPlugin::default(), many);
    stage.press("g");
    for width in 1..40 {
        for height in 1..12 {
            stage.resize(width, height);
            stage.draw();
        }
    }
}

/// Takes the next two keys, listing the choices for the first.
struct Pick;

impl Action for Pick {
    const ID: &'static str = "test.pick";
    const TITLE: &'static str = "Pick Things";
    const DESCRIPTION: &'static str = "";
    const CATEGORY: &'static str = "";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(Pick, in Editing, pick);

fn pick(
    _: &mut Editor,
    _: &(),
    _: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let things = KeyChoices::new()
        .key('t', "This Thing", ())
        .key('a', "Another Thing", ())
        .or_char("Other Thing", |_| Some(()));
    Ok(WidgetActionOutcome::choose_key(things, |_, (), _| {
        Ok(WidgetActionOutcome::read_char(|_, _, _| Ok(WidgetActionOutcome::done())))
    }))
}

#[test]
fn it_lists_the_choices_of_an_action_that_takes_the_next_key() {
    let mut stage = stage(WhichKeyPlugin::default(), |layer| {
        layer.bind::<Editing>().action::<Pick>().keys("g p");
    });
    stage.press("g p");
    assert!(shows(&mut stage, "g p > Pick Things"));
    assert!(shows(&mut stage, "t  This Thing"));
    assert!(shows(&mut stage, "…  Other Thing"), "for the keys it takes and does not list");

    stage.press("t");
    assert!(!shows(&mut stage, "╭"), "the second key can be any character");
    stage.press("t g");
    assert!(shows(&mut stage, "p  Pick Things"), "the keys are the keymap's again");
}

#[test]
fn the_heading_leaves_out_what_there_is_none_of() {
    let typed = [KeyChord::from('m'), KeyChord::from('s')];
    assert_eq!(menu::heading(&typed, Some("Surround")), " m s > Surround ");
    assert_eq!(menu::heading(&typed, None), " m s ");
    assert_eq!(menu::heading(&[], Some("Surround")), " Surround ", "run from the palette");
}

#[test]
fn keys_that_an_action_will_take_are_not_listed_as_bound() {
    let mut stage = stage(WhichKeyPlugin::default(), |layer| {
        layer.bind::<Editing>().action::<Pick>().keys("g p");
        layer.bind::<Editing>().func(noop).keys("g p x");
        layer.bind::<Editing>().func(noop).title("Bound").keys("z z");
    });
    // `z` ends `g p x`, so `g p` runs, and `z` begins a sequence the action will cut in on.
    stage.press("g p z");
    assert!(shows(&mut stage, "t  This Thing"));
    assert!(!shows(&mut stage, "Bound"));

    stage.press("t");
    assert!(!shows(&mut stage, "╭"), "nor when the action takes any character");
}
