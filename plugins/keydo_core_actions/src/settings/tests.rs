use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::notification::Notification;
use keydo_core::settings::SettingValue;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use ropey::Rope;

use super::*;

fn argv(line: &str) -> Vec<String> {
    line.split(' ').map(str::to_string).collect()
}

/// Runs `line`'s arguments through `A`, returning what it asked the runtime for.
fn run<A>(
    line: &str,
    handler: fn(&A::Params, &mut dyn ExecutionContext) -> PluginActionResult,
) -> Arc<Recorder>
where
    A: KeydoAction,
{
    let recorder = Arc::new(Recorder::default());
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "settings".into() },
        Rope::from_str("text\n"),
        None,
    );
    let mut stage = Stage::new(runtime::env(EditorConfig::default()), buffer, recorder.clone());
    let params = A::parse_args(&argv(line)).expect("the arguments parse");
    stage.handle(|ctx| handler(&params, ctx)).expect("the action runs");
    recorder
}

fn notified(recorder: &Recorder) -> Vec<Notification> {
    recorder
        .take()
        .into_iter()
        .filter_map(|event| event.payload.downcast_ref::<Notification>().cloned())
        .collect()
}

#[test]
fn set_asks_for_the_named_setting_to_take_the_typed_value() {
    let recorder = run::<SetSetting>("editor.soft_wrap.enable on", set_setting);

    let wanted = SettingEdit::Set(SettingValue::Flag(true));
    assert_eq!(recorder.take_configures(), [(&settings::SOFT_WRAP, wanted)]);
}

#[test]
fn set_takes_a_value_that_starts_with_a_hyphen() {
    let recorder = run::<SetSetting>("editor.soft_wrap.wrap_indicator ->", set_setting);

    let wanted = SettingEdit::Set(SettingValue::Text("->".to_string()));
    assert_eq!(recorder.take_configures(), [(&settings::SOFT_WRAP_INDICATOR, wanted)]);
}

#[test]
fn set_with_a_value_the_setting_cannot_take_tells_the_user_and_changes_nothing() {
    let recorder = run::<SetSetting>("editor.scrolloff lots", set_setting);

    assert!(recorder.take_configures().is_empty());
    let [notification] = notified(&recorder).try_into().expect("one notification");
    assert!(notification.message.contains("editor.scrolloff"), "{}", notification.message);
}

#[test]
fn set_refuses_a_name_that_is_no_setting() {
    assert!(SetSetting::parse_args(&argv("editor.no_such_thing on")).is_err());
}

#[test]
fn toggle_asks_for_the_named_flag_to_flip() {
    let recorder = run::<ToggleSetting>("editor.soft_wrap.enable", toggle_setting);

    assert_eq!(recorder.take_configures(), [(&settings::SOFT_WRAP, SettingEdit::Toggle)]);
}

#[test]
fn toggle_refuses_a_setting_that_is_not_on_or_off() {
    assert!(ToggleSetting::parse_args(&argv("editor.scrolloff")).is_err());
}
