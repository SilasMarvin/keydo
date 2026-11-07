use super::*;
use crate::config::ThemeConfig;
use crate::theme::NOCTIS_BORDO;

#[test]
fn a_new_theme_moves_the_loader_to_its_scopes() {
    let current = GlobalRuntime::built_in().expect("runtime");

    let switched = current.with_theme(&ThemeConfig::new(NOCTIS_BORDO)).expect("loads");

    assert_eq!(switched.theme().name(), NOCTIS_BORDO);
    assert_eq!(current.syntax_loader().scopes.load().names, switched.theme().scopes());
}

#[test]
fn a_theme_that_does_not_load_leaves_the_loader_on_the_old_scopes() {
    let current = GlobalRuntime::built_in().expect("runtime");
    let generation = current.syntax_loader().scopes.load().generation;

    assert!(current.with_theme(&ThemeConfig::new("no_such_theme")).is_err());
    assert_eq!(current.syntax_loader().scopes.load().generation, generation);
}
