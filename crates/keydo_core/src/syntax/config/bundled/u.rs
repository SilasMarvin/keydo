use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "ungrammar".into(),
            grammar: Some(Grammar::git(
                "ungrammar",
                "https://github.com/tree-sitter-grammars/tree-sitter-ungrammar",
                "debd26fed283d80456ebafa33a06957b0c52e451",
            )),
            file_types: extensions(&["ungram", "ungrammar"]),
            injection_regex: Some("ungrammar".into()),
            queries: Queries { highlights: query!(highlights: "ungrammar"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "unison".into(),
            grammar: Some(Grammar::git(
                "unison",
                "https://github.com/kylegoetz/tree-sitter-unison",
                "3c97db76d3cdbd002dfba493620c2d5df2fd6fa9",
            )),
            file_types: extensions(&["u"]),
            injection_regex: Some("unison".into()),
            queries: Queries {
                highlights: query!(highlights: "unison"),
                injections: query!(injections: "unison"),
                indents: query!(indents: "unison"),
                textobjects: query!(textobjects: "unison"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["--"]),
            ..blank()
        },
        LanguageConfig {
            name: "uxntal".into(),
            grammar: Some(Grammar::git(
                "uxntal",
                "https://github.com/Jummit/tree-sitter-uxntal",
                "1a44f8d31053096b79c52f10a39da12479edbf64",
            )),
            file_types: extensions(&["tal"]),
            injection_regex: Some("tal".into()),
            queries: Queries { highlights: query!(highlights: "uxntal"), ..Queries::default() },
            block_comment_tokens: blocks(&[("(", ")")]),
            ..blank()
        },
    ]
}
