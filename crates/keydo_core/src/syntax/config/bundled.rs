//! The languages every editor starts with.

use crate::indent::IndentSettings;
use crate::indent::IndentStyle;
use crate::indent::IndentWidth;
use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;

macro_rules! query {
    ($path:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/queries/", $path)).into()
    };
}

/// Levels of `width` spaces, leaving the tab width to the editor.
fn spaces(width: u8) -> IndentSettings {
    IndentStyle::Spaces(IndentWidth::new(width).expect("1 to 16")).into()
}

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![rust(), python(), markdown(), markdown_inline(), lean()]
}

fn rust() -> LanguageConfig {
    let mut rust = LanguageConfig::new("rust");
    rust.file_types = vec!["rs".into()];
    rust.shebangs = vec!["rust".into()];
    rust.grammar = Some(Grammar::git(
        "rust",
        "https://github.com/tree-sitter/tree-sitter-rust",
        "261b20226c04ef601adbdf185a800512a5f66291",
    ));
    rust.queries.highlights = query!("rust/highlights.scm");
    rust.queries.injections = query!("rust/injections.scm");
    rust.queries.locals = query!("rust/locals.scm");
    rust.queries.indents = query!("rust/indents.scm");
    rust.indent = spaces(4);
    rust.comment_tokens = ["//", "///", "//!"].map(Into::into).to_vec();
    rust.language_servers = vec!["rust-analyzer".into()];
    rust
}

fn python() -> LanguageConfig {
    let mut python = LanguageConfig::new("python");
    python.file_types = vec!["py".into(), "pyi".into()];
    python.shebangs = vec!["python".into()];
    python.grammar = Some(Grammar::git(
        "python",
        "https://github.com/tree-sitter/tree-sitter-python",
        "26855eabccb19c6abf499fbc5b8dc7cc9ab8bc64",
    ));
    python.queries.highlights = query!("python/highlights.scm");
    python.queries.indents = query!("python/indents.scm");
    python.indent = spaces(4);
    python.comment_tokens = vec!["#".into()];
    python
}

/// Markdown's block and inline grammars share a repository.
fn markdown_grammar(name: &str, directory: &str) -> Grammar {
    Grammar::git(
        name,
        "https://github.com/tree-sitter-grammars/tree-sitter-markdown",
        "f969cd3ae3f9fbd4e43205431d0ae286014c05b5",
    )
    .subpath(directory)
}

fn markdown() -> LanguageConfig {
    let mut markdown = LanguageConfig::new("markdown");
    markdown.file_types =
        ["md", "markdown", "mkd", "mkdn", "mdwn", "mdown"].map(Into::into).to_vec();
    markdown.injection_regex = Some("md|markdown".into());
    markdown.grammar = Some(markdown_grammar("markdown", "tree-sitter-markdown"));
    markdown.queries.highlights = query!("markdown/highlights.scm");
    markdown.queries.injections = query!("markdown/injections.scm");
    markdown.indent = spaces(2);
    markdown
}

fn markdown_inline() -> LanguageConfig {
    let mut inline = LanguageConfig::new("markdown_inline");
    inline.injection_regex = Some(r"markdown\.inline".into());
    inline.grammar = Some(markdown_grammar("markdown_inline", "tree-sitter-markdown-inline"));
    inline.queries.highlights = query!("markdown_inline/highlights.scm");
    inline.queries.injections = query!("markdown_inline/injections.scm");
    inline
}

fn lean() -> LanguageConfig {
    let mut lean = LanguageConfig::new("lean");
    lean.file_types = vec!["lean".into()];
    lean.grammar = Some(Grammar::git(
        "lean",
        "https://github.com/Julian/tree-sitter-lean",
        "0d28e5d6e8c4755f5df7ef9bde3b6ec6f59fae94",
    ));
    lean.queries.highlights = query!("lean/highlights.scm");
    lean.queries.injections = query!("lean/injections.scm");
    lean.queries.locals = query!("lean/locals.scm");
    lean.queries.indents = query!("lean/indents.scm");
    lean.indent = spaces(2);
    lean.comment_tokens = vec!["--".into()];
    lean.editor.text_width = Some(100);
    lean.language_servers = vec!["lean".into()];
    lean
}
