use std::path::Path;

use super::*;
use crate::indent::IndentWidth;
use crate::indent::Indentation;
use crate::indent::TabWidth;
use crate::indent::skip_without_grammar;
use crate::syntax::LanguageRegistry;

fn bundled(name: &str) -> LanguageConfig {
    LanguageConfig::bundled().into_iter().find(|language| language.name == name).expect(name)
}

#[test]
fn every_bundled_grammar_has_highlights_and_a_full_commit_hash() {
    for language in LanguageConfig::bundled() {
        let name = &language.name;
        let Some(grammar) = &language.grammar else { continue };
        let GrammarSource::Git { revision, .. } = &grammar.source else { panic!("{name}") };
        let hash = revision.len() == 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
        assert!(hash, "{name}: {revision}");
        assert!(!language.queries.highlights.as_str().trim().is_empty(), "{name}");
    }
}

#[test]
fn no_two_bundled_languages_share_a_name_or_claim_a_file() {
    let mut claims = HashMap::new();
    for language in LanguageConfig::bundled() {
        let name = &language.name;
        let files = language.file_types.iter().map(|file_type| format!("{file_type:?}"));
        let shebangs = language.shebangs.iter().map(|shebang| format!("#!{shebang}"));
        for claim in files.chain(shebangs).chain([format!("name {name}")]) {
            if let Some(other) = claims.insert(claim.clone(), name.clone()) {
                panic!("{other} and {name} both claim {claim}");
            }
        }
    }
}

#[test]
fn a_named_injection_is_a_bundled_language() {
    // Helix's queries name these, which it does not define either.
    const UNDEFINED: &[&str] = &["printf", "velocity"];
    let languages = LanguageConfig::bundled();
    for language in &languages {
        for named in language.queries.embedded_languages() {
            let known = languages.iter().any(|other| other.name == named);
            assert!(known || UNDEFINED.contains(&named), "{}: {named}", language.name);
        }
    }
    assert!(bundled("html").queries.embedded_languages().any(|named| named == "css"));
}

#[test]
fn a_language_builds_on_the_queries_it_inherits() {
    let highlights = bundled("tsx").queries.highlights;
    let positions = ["(regex) @string.regexp", "(internal_module", "jsx_attribute"]
        .map(|pattern| highlights.as_str().find(pattern).expect(pattern));
    assert!(positions.is_sorted(), "what a language builds on comes first: {positions:?}");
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
        "queries/d/LICENSE",
        "queries/lean/LICENSE",
        "queries/python/LICENSE",
        "queries/rust/LICENSE",
        "queries/snakemake/LICENSE",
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

#[test]
fn every_bundled_indent_query_compiles_against_its_grammar() {
    let languages =
        LanguageRegistry::new(LanguageConfig::bundled()).expect("the bundled languages");
    let (mut failures, mut unbuilt) = (Vec::new(), Vec::new());
    for language in LanguageConfig::bundled() {
        if language.queries.indents.as_str().trim().is_empty() {
            continue;
        }
        let id = languages.language_for_name(language.name.as_str()).expect("a bundled language");
        match languages.language(id).check_syntax() {
            Ok(true) => {}
            Ok(false) => unbuilt.push(language.name),
            Err(error) => failures.push(error.to_string()),
        }
    }
    assert!(failures.is_empty(), "{} failed:\n{}", failures.len(), failures.join("\n"));
    if !unbuilt.is_empty() {
        skip_without_grammar(&unbuilt.join(", "));
    }
}
