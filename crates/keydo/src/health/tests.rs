use keydo_core::catalog::Catalogs;
use keydo_core::config::ThemeConfig;
use keydo_core::syntax::config::Grammar;

use super::*;

fn row(edit: impl FnOnce(&mut LanguageConfig)) -> Row {
    let mut language = LanguageConfig::new("health_test");
    edit(&mut language);
    let mut catalogs = Catalogs::new();
    catalogs.catalog_mut().add(language.clone()).unwrap();
    let runtime = GlobalRuntime::new(&ThemeConfig::default(), catalogs).unwrap();
    inspect(&runtime, &language)
}

#[test]
fn a_language_without_a_grammar_has_nothing_to_report() {
    let row = row(|_| ());
    assert_eq!((row.source, row.grammar, row.queries), ("NONE", "NONE", "-"));
    assert!(row.problems.is_empty());
}

#[test]
fn a_grammar_nobody_built_says_what_to_run() {
    let row = row(|language| {
        language.grammar = Some(Grammar::local("health_test_no_such_grammar", "/no/such/source"));
    });
    assert_eq!((row.source, row.grammar, row.queries), ("MISSING", "MISSING", "-"));
    assert!(row.problems[0].contains("/no/such/source does not exist"), "{:?}", row.problems);
    assert!(row.problems[1].contains("kdc --grammar --build"), "{:?}", row.problems);
}

#[test]
fn the_report_lists_every_language() {
    let report = report(&GlobalRuntime::built_in().unwrap());
    for name in ["rust", "python", "markdown", "markdown_inline", "lean"] {
        assert!(report.lines().any(|line| line.split(' ').next() == Some(name)), "{report}");
    }
}
