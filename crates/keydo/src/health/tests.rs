use keydo_core::catalog::Catalogs;
use keydo_core::catalog::Entry;
use keydo_core::config::ThemeConfig;
use keydo_core::syntax::config::Grammar;
use keydo_core::syntax::config::Queries;
use keydo_core::test::skip_without_grammar;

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
fn a_local_grammar_that_is_not_there_is_a_problem() {
    let row = row(|language| {
        language.grammar = Some(Grammar::local("health_test_no_such_grammar", "/no/such/source"));
    });
    assert_eq!((row.source, row.grammar, row.queries), ("MISSING", "MISSING", "-"));
    assert!(row.problems[0].contains("/no/such/source does not exist"), "{:?}", row.problems);
}

#[test]
fn the_report_lists_every_language() {
    let report = report(&GlobalRuntime::built_in().unwrap(), &[]).unwrap();
    for name in ["rust", "python", "markdown", "markdown.inline", "lean"] {
        assert!(report.lines().any(|line| line.split(' ').next() == Some(name)), "{report}");
    }
}

#[test]
fn the_report_can_be_limited_to_some_languages() {
    let runtime = GlobalRuntime::built_in().unwrap();
    let only_rust = report(&runtime, &["rust".into()]).unwrap();
    assert!(only_rust.contains("\nrust "), "{only_rust}");
    assert!(!only_rust.contains("\npython "), "{only_rust}");
    assert!(report(&runtime, &["no_such_language".into()]).is_err());
}

/// Rust with `edit` made to its queries. `None` when its grammar isn't built.
fn rust_row(edit: impl FnOnce(&mut Queries)) -> Option<Row> {
    let rust = LanguageConfig::bundled().into_iter().find(|language| language.name() == "rust");
    let rust = rust.expect("rust is bundled");
    let row = row(|language| {
        language.grammar = rust.grammar.clone();
        language.queries.highlights = rust.queries.highlights.clone();
        edit(&mut language.queries);
    });
    if row.grammar != "LOADED" {
        skip_without_grammar("rust");
        return None;
    }
    Some(row)
}

#[test]
fn a_query_that_does_not_compile_is_reported() {
    let broken = "(no_such_node) @function.around";
    for (row, kind) in [
        (rust_row(|queries| queries.indents = broken.into()), "indent query"),
        (rust_row(|queries| queries.textobjects = broken.into()), "text object query"),
    ] {
        let Some(row) = row else { return };
        assert_eq!(row.queries, "ERROR");
        assert!(row.problems.iter().any(|problem| problem.contains(kind)), "{:?}", row.problems);
    }
}
