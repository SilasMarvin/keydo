use super::*;
use crate::config::ThemeConfig;
use crate::theme::NOCTIS_BORDO;

#[test]
fn a_new_theme_keeps_the_loader() {
    let current = GlobalRuntime::built_in().expect("runtime");

    let switched = current.with_theme(&ThemeConfig::new(NOCTIS_BORDO)).expect("loads");

    assert_eq!(switched.theme().name(), NOCTIS_BORDO);
    assert!(std::ptr::eq(current.syntax_loader(), switched.syntax_loader()));
}

#[test]
fn a_theme_that_does_not_load_is_an_error() {
    let current = GlobalRuntime::built_in().expect("runtime");

    assert!(current.with_theme(&ThemeConfig::new("no_such_theme")).is_err());
}
