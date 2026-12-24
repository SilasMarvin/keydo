use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::yaml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "yaml".into(),
            grammar: Some(yaml_grammar()),
            file_types: files(
                &["yml", "yaml", "sublime-syntax", "bu"],
                &[
                    ".prettierrc",
                    ".clangd",
                    ".clang-format",
                    ".clang-tidy",
                    ".gem/credentials",
                    ".kube/config",
                    ".kube/kuberc",
                    "yarn.lock",
                    ".stylelintrc",
                    ".puppeteerrc",
                    ".bundle/config",
                ],
            ),
            injection_regex: Some("yml|yaml".into()),
            queries: Queries {
                highlights: query!(highlights: "yaml"),
                injections: query!(injections: "yaml"),
                indents: query!(indents: "yaml"),
                textobjects: query!(textobjects: "yaml"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["yaml-language-server", "ansible-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "yara".into(),
            grammar: Some(Grammar::git(
                "yara",
                "https://github.com/egibs/tree-sitter-yara",
                "eb3ede203275c38000177f72ec0f9965312806ef",
            )),
            file_types: extensions(&["yara", "yar"]),
            queries: Queries {
                highlights: query!(highlights: "yara"),
                injections: query!(injections: "yara"),
                locals: query!(locals: "yara"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["yls"]),
            ..blank()
        },
        LanguageConfig {
            name: "yuck".into(),
            grammar: Some(Grammar::git(
                "yuck",
                "https://github.com/Philipp-M/tree-sitter-yuck",
                "6c60112b3b3e739fb1ca4a8ea4bea2b6ffe11318",
            )),
            file_types: extensions(&["yuck"]),
            injection_regex: Some("yuck".into()),
            queries: Queries {
                highlights: query!(highlights: "yuck"),
                injections: query!(injections: "yuck"),
                indents: query!(indents: "yuck"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
    ]
}
