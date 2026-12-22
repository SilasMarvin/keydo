use super::*;
use crate::catalog::Catalogs;

fn language(name: &str, formatters: Option<&[&str]>) -> LanguageConfig {
    let mut language = LanguageConfig::new(name);
    language.formatters = formatters.map(|names| names.iter().map(|&name| name.into()).collect());
    language
}

fn catalog(languages: impl IntoIterator<Item = LanguageConfig>) -> Catalog<LanguageConfig> {
    let mut catalogs = Catalogs::new();
    let catalog = catalogs.catalog_mut::<LanguageConfig>();
    for language in languages {
        catalog.add(language).expect("new");
    }
    catalog.clone()
}

fn registry(names: &[&'static str]) -> Arc<FormatterRegistry> {
    let registry = Arc::new(FormatterRegistry::default());
    for &name in names {
        registry.register(name).default_for(|language| language.name().starts_with('d'));
    }
    registry
}

fn names(formatters: &Formatters, language: &LanguageConfig) -> Vec<&'static str> {
    formatters.of(Some(language)).to_vec()
}

#[test]
fn a_listed_order_is_kept_and_defaults_follow_registration() {
    let listed = language("listed", Some(&["second", "first"]));
    let defaulted = language("defaulted", None);
    let registry = registry(&["first", "second"]);

    let formatters =
        registry.resolve(Some(&catalog([listed.clone(), defaulted.clone()]))).expect("known");

    assert_eq!(names(&formatters, &listed), ["second", "first"]);
    assert_eq!(names(&formatters, &defaulted), ["first", "second"]);
}

#[test]
fn an_empty_list_turns_off_even_the_defaults() {
    let off = language("done", Some(&[]));
    let registry = registry(&["first"]);

    let formatters = registry.resolve(Some(&catalog([off.clone()]))).expect("known");

    assert!(names(&formatters, &off).is_empty());
}

#[test]
fn an_unregistered_name_is_refused() {
    let registry = registry(&["first"]);
    let languages = catalog([language("listed", Some(&["first", "frist"]))]);

    let err = registry.resolve(Some(&languages)).expect_err("unknown");

    assert!(
        matches!(&err, FormattersError::Unknown { language, name } if language == "listed" && name == "frist"),
        "{err:?}"
    );
}

#[test]
fn two_formatters_of_one_name_are_refused() {
    let registry = registry(&["first", "first"]);

    let err = registry.resolve(None).expect_err("duplicate");

    assert!(matches!(&err, FormattersError::Duplicate { name } if name == "first"), "{err:?}");
}
