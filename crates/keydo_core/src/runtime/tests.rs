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
    let mut roc = LanguageConfig::new("roc");
    roc.file_types = vec!["roc".into(), FileType::Glob("roc/config".into())];
    catalogs.catalog_mut().add(roc).unwrap();
    let runtime = GlobalRuntime::new(&ThemeConfig::default(), catalogs).expect("runtime");

    let languages = runtime.languages();
    let named = |path: &str| {
        let language = languages.language_for_filename(Path::new(path))?;
        Some(languages.language(language).config().name())
    };
    assert_eq!(named("a.roc"), Some("roc"));
    assert_eq!(named("/work/roc/config"), Some("roc"));
    assert_eq!(named("roc/config"), Some("roc"));
    assert_eq!(named("/work/notroc/config"), None);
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

#[test]
fn the_longest_pattern_wins_over_a_shorter_one_and_any_extension() {
    let runtime = GlobalRuntime::built_in().expect("runtime");
    let languages = runtime.languages();
    for (path, name) in [
        ("/work/a.yaml", "yaml"),
        ("/work/.github/workflows/ci.yaml", "github-action"),
        ("/work/nginx.conf", "nginx"),
        ("/work/src/main/resources/nginx.conf", "hocon"),
        ("/work/Cargo.lock", "toml"),
        ("/work/Makefile", "make"),
        ("/work/tsconfig.json", "jsonc"),
        ("/work/app.js.map", "json"),
        ("/work/a.tsx", "tsx"),
        ("/work/.gitignore", "git-ignore"),
    ] {
        let language = languages.language_for_filename(Path::new(path)).expect(path);
        assert_eq!(languages.language(language).config().name(), name, "{path}");
    }
}
