use std::collections::HashSet;

use super::*;
use crate::config::EditorConfig;
use crate::test::runtime;

fn config() -> GlobalConfig {
    GlobalConfig::clone(&runtime::env(EditorConfig::default()).config)
}

#[test]
fn a_setting_is_named_by_its_path_in_the_config() {
    assert_eq!(SOFT_WRAP.name(), "editor.soft_wrap.enable");
    assert_eq!(THEME.name(), "theme.name");
}

#[test]
fn every_setting_has_its_own_name_and_is_found_by_it() {
    let names: HashSet<_> = all().iter().map(|setting| setting.name()).collect();

    assert_eq!(names.len(), all().len());
    for setting in all() {
        assert_eq!(find(setting.name()).expect("found"), *setting);
    }
}

#[test]
fn every_setting_reads_back_what_it_shows() {
    let mut config = config();

    for setting in all() {
        let value = setting.value(&config);
        assert_eq!(setting.parse(&value.to_string()).expect("parses"), value, "{setting:?}");
        let unchanged = setting.apply(&SettingEdit::Set(value), &mut config).expect("applies");
        assert!(!unchanged, "{setting:?} changed when set to what it was");
    }
}

#[test]
fn an_unknown_name_is_no_setting() {
    assert!(matches!(find("editor.no_such_thing"), Err(SettingError::Unknown { .. })));
}

#[test]
fn a_flag_reads_true_false_on_and_off() {
    assert_eq!(SOFT_WRAP.parse("on").expect("on"), SettingValue::Flag(true));
    assert_eq!(SOFT_WRAP.parse("true").expect("true"), SettingValue::Flag(true));
    assert_eq!(SOFT_WRAP.parse("off").expect("off"), SettingValue::Flag(false));
    assert_eq!(SOFT_WRAP.parse("false").expect("false"), SettingValue::Flag(false));
    assert!(matches!(SOFT_WRAP.parse("yes"), Err(SettingError::Unparsable { .. })));
}

#[test]
fn a_number_reads_only_whole_numbers_that_fit() {
    assert_eq!(SCROLLOFF.parse("5").expect("5"), SettingValue::Number(5));
    assert!(SCROLLOFF.parse("-1").is_err());
    assert!(SCROLLOFF.parse("70000").is_err());
    assert!(SCROLLOFF.parse("five").is_err());
}

#[test]
fn setting_a_value_changes_the_config_and_says_so() {
    let mut config = config();

    let changed = SOFT_WRAP.apply(&SettingEdit::Set(SettingValue::Flag(true)), &mut config);

    assert!(changed.expect("applies"));
    assert!(config.editor.soft_wrap.enable);
}

#[test]
fn toggling_a_flag_flips_it_each_time() {
    let mut config = config();

    SOFT_WRAP.apply(&SettingEdit::Toggle, &mut config).expect("toggles");
    assert!(config.editor.soft_wrap.enable);
    SOFT_WRAP.apply(&SettingEdit::Toggle, &mut config).expect("toggles");
    assert!(!config.editor.soft_wrap.enable);
}

#[test]
fn only_a_flag_toggles() {
    let mut config = config();

    let toggled = SCROLLOFF.apply(&SettingEdit::Toggle, &mut config);

    assert!(matches!(toggled, Err(SettingError::Untoggleable { .. })));
    assert!(!SCROLLOFF.is_flag());
}

#[test]
fn a_value_of_the_wrong_kind_is_refused_and_changes_nothing() {
    let mut config = config();
    let before = SCROLLOFF.value(&config);

    let applied = SCROLLOFF.apply(&SettingEdit::Set(SettingValue::Flag(true)), &mut config);

    assert!(matches!(applied, Err(SettingError::Mismatched { .. })));
    assert_eq!(SCROLLOFF.value(&config), before);
}
