use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::dispatch::DispatchBus;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Recorder;
use keydo_core::tui::widget::FloatSpace;
use keydo_picker::PickerState;

use crate::ThemeItem;
use crate::items;
use crate::place;
use crate::trial::ThemeTrial;

fn trial(original: &str) -> (ThemeTrial, Arc<Recorder>, Arc<AtomicBool>) {
    let recorder = Arc::new(Recorder::default());
    let open = Arc::new(AtomicBool::new(true));
    let dispatch = DispatchBus::new(recorder.clone());
    (ThemeTrial::new(dispatch, original.to_string(), Arc::clone(&open)), recorder, open)
}

fn item(name: &str) -> ThemeItem {
    ThemeItem { name: name.to_string(), current: false }
}

/// The theme each change the trial asked for draws the session in, in order.
fn themes_asked(recorder: &Recorder) -> Vec<String> {
    let mut config =
        GlobalConfig::clone(&runtime::env(EditorConfig::default()).live_config.load().config);
    let changes = recorder.take_configures();
    changes
        .iter()
        .map(|change| {
            change.apply(&mut config);
            config.theme.name.clone()
        })
        .collect()
}

#[test]
fn the_theme_the_session_opened_with_is_marked() {
    let names = vec!["base16".to_string(), "tokyonight".to_string()];

    assert_eq!(
        items(names, "tokyonight"),
        [
            ThemeItem { name: "base16".into(), current: false },
            ThemeItem { name: "tokyonight".into(), current: true },
        ]
    );
}

#[test]
fn selecting_a_theme_draws_the_session_in_it() {
    let (mut trial, recorder, _open) = trial("base16");

    trial.selected(Some(&item("tokyonight")));

    assert_eq!(themes_asked(&recorder), ["tokyonight"]);
}

#[test]
fn a_filter_matching_nothing_shows_the_theme_it_opened_with() {
    let (mut trial, recorder, _open) = trial("base16");
    trial.selected(Some(&item("tokyonight")));

    trial.selected(None);

    assert_eq!(themes_asked(&recorder), ["tokyonight", "base16"]);
}

#[test]
fn closing_without_a_pick_goes_back_to_the_theme_it_opened_with() {
    let (mut trial, recorder, open) = trial("base16");
    trial.selected(Some(&item("tokyonight")));

    drop(trial);

    assert_eq!(themes_asked(&recorder), ["tokyonight", "base16"]);
    assert!(!open.load(Ordering::Acquire), "another picker can open");
}

#[test]
fn a_pick_asks_for_the_original_and_then_the_theme_and_stays() {
    let (mut trial, recorder, open) = trial("base16");
    trial.selected(Some(&item("tokyonight")));

    trial.keep("tokyonight");
    drop(trial);

    assert_eq!(themes_asked(&recorder), ["tokyonight", "base16", "tokyonight"]);
    assert!(!open.load(Ordering::Acquire));
}

#[test]
fn the_picker_sits_in_the_top_right_as_tall_as_its_matches() {
    let space =
        FloatSpace { main: Rect::new(0, 1, 100, 38), ..FloatSpace::bare(Rect::new(0, 0, 100, 40)) };

    assert_eq!(place(&space, 7), Rect::new(64, 1, 36, 7));
}

#[test]
fn a_long_list_scrolls_rather_than_growing_past_its_most_rows() {
    let space = FloatSpace::bare(Rect::new(0, 0, 100, 40));

    assert_eq!(place(&space, 53).height, 15);
}
