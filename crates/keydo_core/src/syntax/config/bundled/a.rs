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
            name: "ada".into(),
            grammar: Some(Grammar::git(
                "ada",
                "https://github.com/briot/tree-sitter-ada",
                "ba0894efa03beb70780156b91e28c716b7a4764d",
            )),
            file_types: extensions(&["adb", "ads"]),
            injection_regex: Some("ada".into()),
            queries: Queries {
                highlights: query!(highlights: "ada"),
                injections: query!(injections: "ada"),
                locals: query!(locals: "ada"),
                textobjects: query!(textobjects: "ada"),
                ..Queries::default()
            },
            indent: spaces(3),
            comment_tokens: strings(&["--"]),
            language_servers: strings(&["ada-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "adl".into(),
            grammar: Some(Grammar::git(
                "adl",
                "https://github.com/adl-lang/tree-sitter-adl",
                "2787d04beadfbe154d3f2da6e98dc45a1b134bbf",
            )),
            file_types: extensions(&["adl"]),
            injection_regex: Some("adl".into()),
            queries: Queries {
                highlights: query!(highlights: "adl"),
                indents: query!(indents: "adl"),
                textobjects: query!(textobjects: "adl"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "agda".into(),
            grammar: Some(Grammar::git(
                "agda",
                "https://github.com/tree-sitter/tree-sitter-agda",
                "e8d47a6987effe34d5595baf321d82d3519a8527",
            )),
            file_types: extensions(&["agda"]),
            injection_regex: Some("agda".into()),
            queries: Queries { highlights: query!(highlights: "agda"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            ..blank()
        },
        LanguageConfig {
            name: "alloy".into(),
            grammar: Some(Grammar::git(
                "alloy",
                "https://github.com/mattsre/tree-sitter-alloy",
                "58d462b1cdb077682b130caa324f3822aeb00b8e",
            )),
            file_types: extensions(&["alloy"]),
            injection_regex: Some("alloy".into()),
            queries: Queries { highlights: query!(highlights: "alloy"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "amber".into(),
            grammar: Some(Grammar::git(
                "amber",
                "https://github.com/amber-lang/tree-sitter-amber",
                "107c6d4a420fb0c5962b62ebd9347b7eb0015957",
            )),
            file_types: extensions(&["ab"]),
            queries: Queries {
                highlights: query!(highlights: "amber"),
                injections: query!(injections: "amber"),
                indents: query!(indents: "amber"),
                textobjects: query!(textobjects: "amber"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//", "///"]),
            language_servers: strings(&["amber-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "astro".into(),
            grammar: Some(Grammar::git(
                "astro",
                "https://github.com/virchau13/tree-sitter-astro",
                "947e93089e60c66e681eba22283f4037841451e7",
            )),
            file_types: extensions(&["astro"]),
            injection_regex: Some("astro".into()),
            queries: Queries {
                highlights: query!(highlights: "astro"),
                injections: query!(injections: "html", "astro"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_servers: strings(&["astro-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "awk".into(),
            grammar: Some(Grammar::git(
                "awk",
                "https://github.com/Beaglefoot/tree-sitter-awk",
                "34bbdc7cce8e803096f47b625979e34c1be38127",
            )),
            file_types: extensions(&["awk", "gawk", "nawk", "mawk"]),
            injection_regex: Some("awk".into()),
            queries: Queries {
                highlights: query!(highlights: "awk"),
                injections: query!(injections: "awk"),
                locals: query!(locals: "awk"),
                textobjects: query!(textobjects: "awk"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["awk-language-server"]),
            ..blank()
        },
    ]
}
