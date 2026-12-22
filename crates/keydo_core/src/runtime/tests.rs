use std::path::Path;

use super::*;
use crate::syntax::config::FileType;
use crate::theme::NOCTIS_BORDO;

#[test]
fn a_new_theme_keeps_the_loader() {
    let current = GlobalRuntime::built_in().expect("runtime");

    let switched = current.with_theme(&ThemeConfig::new(NOCTIS_BORDO)).expect("loads");

    assert_eq!(switched.theme().name(), NOCTIS_BORDO);
    assert!(std::ptr::eq(current.languages(), switched.languages()));
}

#[test]
fn a_theme_that_does_not_load_is_an_error() {
    let current = GlobalRuntime::built_in().expect("runtime");

    assert!(current.with_theme(&ThemeConfig::new("no_such_theme")).is_err());
}

#[test]
fn a_language_the_editor_added_claims_its_files() {
    let mut catalogs = Catalogs::new();
    let mut zig = LanguageConfig::new("zig");
    zig.file_types = vec!["zig".into(), FileType::Glob("**/build.zon".into())];
    catalogs.catalog_mut().add(zig).unwrap();
    let runtime = GlobalRuntime::new(&ThemeConfig::default(), catalogs).expect("runtime");

    let languages = runtime.languages();
    let named = |path: &str| {
        let language = languages.language_for_filename(Path::new(path))?;
        Some(languages.language(language).config().name())
    };
    assert_eq!(named("a.zig"), Some("zig"));
    assert_eq!(named("/work/build.zon"), Some("zig"));
    assert_eq!(named("a.rs"), Some("rust"));
}

#[test]
fn an_extension_goes_to_the_language_set_last() {
    let mut catalogs = Catalogs::new();
    let mut mine = LanguageConfig::new("mine");
    mine.file_types = vec!["rs".into()];
    catalogs.catalog_mut().set(mine);
    let runtime = GlobalRuntime::new(&ThemeConfig::default(), catalogs).expect("runtime");

    let languages = runtime.languages();
    let language = languages.language_for_filename(Path::new("a.rs")).expect("claimed");
    assert_eq!(languages.language(language).config().name(), "mine");
}

#[test]
fn a_pattern_that_does_not_compile_is_an_error() {
    for spoil in
        [(|rust| rust.injection_regex = Some("(".into())) as fn(&mut LanguageConfig), |rust| {
            rust.file_types = vec![FileType::Glob("{".into())]
        }]
    {
        let mut catalogs = Catalogs::new();
        spoil(catalogs.catalog_mut().get_mut("rust").unwrap());
        assert!(GlobalRuntime::new(&ThemeConfig::default(), catalogs).is_err());
    }
}
