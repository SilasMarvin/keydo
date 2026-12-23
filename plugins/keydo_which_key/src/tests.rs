use std::sync::Arc;

use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::EditorConfig;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::KeymapLayer;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::keymap::LayerId;
use keydo_core::register_mode;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Stage;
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

fn stage(plugin: WhichKeyPlugin, bind: impl FnOnce(&mut KeymapLayer)) -> Stage {
    let mut keymaps = KeymapRegistry::new();
    keymaps.set_leader(KeySequence::from("Space"));
    bind(keymaps.push_layer(LayerId::new("test"), 0));
    let movement = Arc::new(NoopEditorMovementFactory);
    let env = runtime::env_with_movement(EditorConfig::default(), movement, keymaps);
    let buffer = TextBuffer::builder().scratch("keys").build().expect("buffer");
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
    let mut plugin = plugin;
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
