use crate::syntax::EditorConfigOverride;
use crate::syntax::SoftWrapConfigOverride;
use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::markdown_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "qml".into(),
            grammar: Some(Grammar::git(
                "qmljs",
                "https://github.com/yuja/tree-sitter-qmljs",
                "de96ed62abded51fcdfcbeaaa120e0dd0d20c697",
            )),
            file_types: extensions(&["qml"]),
            queries: Queries {
                highlights: query!(highlights: "qml"),
                injections: query!(injections: "qml"),
                indents: query!(indents: "qml"),
                textobjects: query!(textobjects: "qml"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["qmlls"]),
            ..blank()
        },
        LanguageConfig {
            name: "qmv".into(),
            file_types: files(&[], &["/tmp/qmv*"]),
            editor: EditorConfigOverride {
                soft_wrap: Some(SoftWrapConfigOverride {
                    enable: Some(false),
                    ..Default::default()
                }),
                ..EditorConfigOverride::default()
            },
            indent: spaces(8),
            ..blank()
        },
        LanguageConfig {
            name: "quarto".into(),
            grammar: Some(markdown_grammar()),
            file_types: extensions(&["qmd"]),
            injection_regex: Some("qmd".into()),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_id: Some("qmd".into()),
            queries: Queries {
                highlights: query!(highlights: "markdown", "quarto"),
                injections: query!(injections: "markdown", "quarto"),
                ..Queries::default()
            },
            indent: spaces(2),
            ..blank()
        },
        LanguageConfig {
            name: "quint".into(),
            grammar: Some(Grammar::git(
                "quint",
                "https://github.com/gruhn/tree-sitter-quint",
                "eebbd01edfeff6404778c92efe5554e42e506a18",
            )),
            file_types: extensions(&["qnt"]),
            queries: Queries {
                highlights: query!(highlights: "quint"),
                injections: query!(injections: "quint"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["quint-language-server"]),
            ..blank()
        },
    ]
}
