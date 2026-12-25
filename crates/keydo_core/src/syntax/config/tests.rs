use std::path::Path;

use super::*;
use crate::indent::IndentWidth;
use crate::indent::Indentation;
use crate::indent::TabWidth;
use crate::syntax::LanguageData;
use crate::syntax::grammar::get_language;
use crate::test::skip_without_grammar;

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
    let error = keydo_stdx::error::with_causes(&catalogs.validate().unwrap_err());
    assert!(error.contains("rust and rust-script build the grammar 'rust'"), "{error}");
}

#[test]
fn an_empty_comment_token_is_an_error() {
    let set = |change: fn(&mut LanguageConfig)| {
        let mut catalogs = Catalogs::new();
        let mut language = LanguageConfig::new("roc");
        change(&mut language);
        catalogs.catalog_mut().set(language);
        catalogs.validate().map_err(|error| keydo_stdx::error::with_causes(&error))
    };
    let error = Err("Invalid language: roc has an empty comment token".to_owned());
    assert_eq!(set(|roc| roc.comment_tokens = vec!["#".into(), String::new()]), error);
    assert_eq!(set(|roc| roc.block_comment_tokens = vec![BlockComment::new("#", "")]), error);
    assert_eq!(set(|roc| roc.comment_tokens = vec!["#".into()]), Ok(()));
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
    for theme in std::fs::read_dir(root.join("src/theme")).expect("the themes") {
        let source = std::fs::read_to_string(theme.expect("a theme").path()).expect("its source");
        for name in source.split("`licenses/").skip(1).filter_map(|rest| rest.split('`').next()) {
            assert!(root.join("licenses").join(name).is_file(), "{name}");
        }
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

/// A language's query in `file` as Helix assembles it: the queries its file inherits, each
/// assembled the same way, then the file itself. `None` when it has no file.
fn helix_query(queries: &Path, name: &str, file: &str) -> Option<String> {
    let text = std::fs::read_to_string(queries.join(name).join(file)).ok()?;
    let inherits = regex::Regex::new(r"^;+\s*inherits\s*:?\s*([a-z_,()-]+)").expect("a regex");
    let mut assembled = String::new();
    let mut code_seen = false;
    for line in text.lines() {
        if let Some(parents) = inherits.captures(line) {
            // `query!` concatenates files, which matches Helix's splice only above any pattern.
            assert!(!code_seen, "{name}: `; inherits:` below a pattern");
            for parent in parents[1].split(',') {
                assembled.push_str(&helix_query(queries, parent, file).unwrap_or_default());
            }
        } else if !line.trim().is_empty() && !line.trim_start().starts_with(';') {
            code_seen = true;
        }
    }
    Some(assembled + text.as_str() + "\n")
}

#[test]
fn every_bundled_indent_query_is_its_files_and_their_inherits() {
    // These files only inherit Markdown's, which has none.
    wired_as_inherited("indents.scm", &["quarto", "rmarkdown"], |queries| &queries.indents);
}

#[test]
fn every_bundled_text_object_query_is_its_files_and_their_inherits() {
    wired_as_inherited("textobjects.scm", &[], |queries| &queries.textobjects);
}

#[track_caller]
fn wired_as_inherited(file: &str, empty: &[&str], query: fn(&Queries) -> &Query) {
    let queries = Path::new(env!("CARGO_MANIFEST_DIR")).join("queries");
    let languages = LanguageConfig::bundled();
    for language in &languages {
        let name = language.name.as_str();
        let wired = query(&language.queries).as_str();
        match helix_query(&queries, name, file) {
            Some(_) if empty.contains(&name) => assert!(wired.is_empty(), "{name}"),
            Some(expected) => assert_eq!(wired, expected, "{name}"),
            None => assert!(wired.is_empty(), "{name} has no queries/{name}/{file}"),
        }
    }
    for entry in std::fs::read_dir(&queries).expect("the queries directory") {
        let dir = entry.expect("a directory entry").file_name().into_string().expect("UTF-8");
        let part = dir.starts_with('_') || dir == "ecma";
        if part || !queries.join(&dir).join(file).is_file() {
            continue;
        }
        assert!(languages.iter().any(|language| language.name == dir), "{dir} is no language");
    }
}

#[test]
fn every_bundled_indent_and_text_object_query_compiles_against_its_grammar() {
    let (mut failures, mut unbuilt) = (Vec::new(), Vec::new());
    for language in LanguageConfig::bundled() {
        let Some(grammar) = &language.grammar else { continue };
        let Queries { indents, textobjects, .. } = &language.queries;
        if [indents, textobjects].iter().all(|query| query.as_str().trim().is_empty()) {
            continue;
        }
        match get_language(&grammar.name) {
            Ok(Some(grammar)) => {
                let indents = LanguageData::compile_indent_query(grammar, &language).err();
                let objects = LanguageData::compile_textobject_query(grammar, &language).err();
                failures.extend(indents.into_iter().chain(objects).map(|error| error.to_string()));
            }
            Ok(None) => unbuilt.push(language.name),
            Err(error) => failures.push(format!("{}: {error}", language.name)),
        }
    }
    assert!(failures.is_empty(), "{} failed:\n{}", failures.len(), failures.join("\n"));
    if !unbuilt.is_empty() {
        skip_without_grammar(&unbuilt.join(", "));
    }
}
