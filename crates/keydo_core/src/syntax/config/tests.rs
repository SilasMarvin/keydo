use std::path::Path;

use super::*;
use crate::indent::IndentWidth;
use crate::indent::Indentation;
use crate::indent::TabWidth;

fn bundled(name: &str) -> LanguageConfig {
    LanguageConfig::bundled().into_iter().find(|language| language.name == name).expect(name)
}

#[test]
fn every_bundled_language_has_a_grammar_and_highlights() {
    for language in LanguageConfig::bundled() {
        assert!(language.grammar.is_some(), "{}", language.name);
        assert!(!language.queries.highlights.as_str().trim().is_empty(), "{}", language.name);
    }
}

#[test]
fn markdown_injects_the_bundled_inline_language() {
    let inline = bundled("markdown_inline");
    let target = format!(r#"(#set! injection.language "{}")"#, inline.name);
    let injections = bundled("markdown").queries.injections;
    assert_eq!(injections.as_str().matches(&target).count(), 2, "{injections:?}");
}

#[test]
fn appended_patterns_follow_the_bundled_ones() {
    let mut query = Query::from("(a) @a ; comment");
    query.append("(b) @b");
    assert_eq!(query.as_str(), "(a) @a ; comment\n(b) @b");
}

#[test]
fn one_grammar_from_two_sources_is_an_error() {
    let mut catalogs = Catalogs::new();
    let mut other = LanguageConfig::new("rust-script");
    other.grammar = bundled("rust").grammar;
    catalogs.catalog_mut().set(other.clone());
    catalogs.validate().expect("two languages can share a grammar");

    other.grammar = Some(Grammar::local("rust", "/elsewhere"));
    catalogs.catalog_mut().set(other);
    let error = catalogs.validate().unwrap_err().to_string();
    assert!(error.contains("rust and rust-script build the grammar 'rust'"), "{error}");
}

#[test]
fn adapted_queries_and_themes_keep_their_notices() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for notice in [
        "queries/lean/LICENSE",
        "queries/python/LICENSE",
        "queries/rust/LICENSE",
        "queries/licenses/tree-sitter-markdown.license",
        "queries/licenses/nvim-treesitter.license",
        "licenses/noctis.LICENSE",
    ] {
        assert!(root.join(notice).is_file(), "{notice}");
    }
}

#[test]
fn the_bundled_languages_say_how_they_indent() {
    let editor = Indentation::tabs(TabWidth::new(8).expect("1 to 16"));
    // The tab width is left to the editor.
    let spaces = |width| {
        let spaces = Indentation::spaces(IndentWidth::new(width).expect("1 to 16"));
        spaces.with_tab_width(editor.tab_width())
    };
    for (name, width) in [("rust", 4), ("python", 4), ("markdown", 2), ("lean", 2)] {
        assert_eq!(bundled(name).indent.over(editor), spaces(width), "{name}");
    }
}
