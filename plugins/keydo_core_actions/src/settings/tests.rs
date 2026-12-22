use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use ropey::Rope;

use super::*;

fn config() -> GlobalConfig {
    GlobalConfig::clone(&runtime::env(EditorConfig::default()).live_config().load().config)
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

/// Runs `A` with `params`, returning what it asked the runner for.
fn run<A: SettingAction>(params: A::Params) -> Vec<SettingChange>
where
    A::Params: Clone,
{
    let recorder = Arc::new(Recorder::default());
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "settings".into() },
        Rope::from_str("text\n"),
        None,
    );
    let mut stage = Stage::new(runtime::env(EditorConfig::default()), buffer, recorder.clone());
    stage.handle(|ctx| set::<A>(&mut CoreActionsPlugin, &params, ctx)).expect("the action runs");
    recorder.take_configures()
}

#[test]
fn a_setting_action_asks_the_runner_for_its_change() {
    let changes = run::<SetScrolloff>(9);
    let mut config = config();

    assert_eq!(changes.len(), 1);
    assert!(changes[0].apply(&mut config));
    assert_eq!(config.editor.scrolloff, 9);
    assert!(!changes[0].apply(&mut config), "already 9");
}

#[test]
fn toggling_a_flag_flips_it_each_time() {
    let mut config = config();
    let toggle = SettingChange::new::<SetSoftWrap>(Switch::Toggle);

    assert!(toggle.apply(&mut config));
    assert!(config.editor.soft_wrap.enable);
    assert!(toggle.apply(&mut config));
    assert!(!config.editor.soft_wrap.enable);
}

#[test]
fn format_on_save_toggles_the_editor_setting() {
    let mut config = config();
    assert!(!config.editor.format.on_save, "off by default");

    assert!(SettingChange::new::<SetFormatOnSave>(Switch::Toggle).apply(&mut config));
    assert!(config.editor.format.on_save);
    assert!(!SettingChange::new::<SetFormatOnSave>(Switch::On).apply(&mut config), "already on");
}

#[test]
fn a_switch_reads_on_off_and_toggle() {
    let parse = |word| Switch::parse(&argv(&[word])).expect("parses");

    assert_eq!(parse("on"), Switch::On);
    assert_eq!(parse("true"), Switch::On);
    assert_eq!(parse("off"), Switch::Off);
    assert_eq!(parse("false"), Switch::Off);
    assert_eq!(parse("toggle"), Switch::Toggle);
    assert!(Switch::parse(&argv(&["yes"])).is_err());
    assert!(Switch::parse(&argv(&[])).is_err());
}

#[test]
fn a_number_reads_only_one_whole_number_that_fits() {
    assert_eq!(<SetScrolloff as Action>::Params::parse(&argv(&["5"])).expect("5"), 5);
    assert!(<SetScrolloff as Action>::Params::parse(&argv(&["-1"])).is_err());
    assert!(<SetScrolloff as Action>::Params::parse(&argv(&["70000"])).is_err());
    assert!(<SetScrolloff as Action>::Params::parse(&argv(&["5", "6"])).is_err());
}

#[test]
fn text_takes_one_argument_as_typed() {
    assert_eq!(<SetSoftWrapIndicator as Action>::Params::parse(&argv(&["->"])).expect("->"), "->");
    assert!(<SetSoftWrapIndicator as Action>::Params::parse(&argv(&[])).is_err());
}

#[test]
fn comment_continuation_switches_off() {
    let mut config = config();

    assert!(SettingChange::new::<SetContinueComments>(Switch::Off).apply(&mut config));
    assert!(!config.editor.continue_comments);
}
