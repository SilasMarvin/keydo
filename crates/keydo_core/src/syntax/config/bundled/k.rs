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

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "kcl".into(),
            grammar: Some(Grammar::git(
                "kcl",
                "https://github.com/KittyCAD/tree-sitter-kcl",
                "8905e0bdbf5870b50bc3f24345f1af27746f42e8",
            )),
            file_types: extensions(&["kcl"]),
            injection_regex: Some("kcl".into()),
            queries: Queries { highlights: query!(highlights: "kcl"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["kcl-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "kconfig".into(),
            grammar: Some(Grammar::git(
                "kconfig",
                "https://github.com/tree-sitter-grammars/tree-sitter-kconfig",
                "9ac99fe4c0c27a35dc6f757cef534c646e944881",
            )),
            file_types: files(&["Kconfig"], &["Kconfig.*"]),
            queries: Queries {
                highlights: query!(highlights: "kconfig"),
                injections: query!(injections: "kconfig"),
                locals: query!(locals: "kconfig"),
                indents: query!(indents: "kconfig"),
                ..Queries::default()
            },
            ..blank()
        },
        LanguageConfig {
            name: "kdl".into(),
            grammar: Some(Grammar::git(
                "kdl",
                "https://github.com/amaanq/tree-sitter-kdl",
                "b37e3d58e5c5cf8d739b315d6114e02d42e66664",
            )),
            file_types: extensions(&["kdl"]),
            injection_regex: Some("kdl".into()),
            queries: Queries {
                highlights: query!(highlights: "kdl"),
                injections: query!(injections: "kdl"),
                indents: query!(indents: "kdl"),
                textobjects: query!(textobjects: "kdl"),
                ..Queries::default()
            },
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "klog".into(),
            grammar: Some(Grammar::git(
                "klog",
                "https://github.com/Ansimorph/tree-sitter-klog",
                "0b215fe75bdeb8368546e3cee36aca8c19212d06",
            )),
            file_types: extensions(&["klg"]),
            injection_regex: Some("klg".into()),
            queries: Queries { highlights: query!(highlights: "klog"), ..Queries::default() },
            indent: spaces(4),
            ..blank()
        },
        LanguageConfig {
            name: "koka".into(),
            grammar: Some(Grammar::git(
                "koka",
                "https://github.com/koka-community/tree-sitter-koka",
                "fd3b482274d6988349ba810ea5740e29153b1baf",
            )),
            file_types: extensions(&["kk"]),
            injection_regex: Some("koka".into()),
            queries: Queries {
                highlights: query!(highlights: "koka"),
                injections: query!(injections: "koka"),
                indents: query!(indents: "koka"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["koka"]),
            ..blank()
        },
        LanguageConfig {
            name: "kotlin".into(),
            grammar: Some(Grammar::git(
                "kotlin",
                "https://github.com/fwcd/tree-sitter-kotlin",
                "f66d2908542e93c0204c6c241f794afe4e9cd5d1",
            )),
            file_types: extensions(&["kt", "kts"]),
            queries: Queries {
                highlights: query!(highlights: "kotlin"),
                injections: query!(injections: "kotlin"),
                locals: query!(locals: "kotlin"),
                indents: query!(indents: "kotlin"),
                textobjects: query!(textobjects: "kotlin"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["kotlin-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "koto".into(),
            grammar: Some(Grammar::git(
                "koto",
                "https://github.com/koto-lang/tree-sitter-koto",
                "633744bca404ae4edb961a3c2d7bc947a987afa4",
            )),
            file_types: extensions(&["koto"]),
            injection_regex: Some("koto".into()),
            queries: Queries {
                highlights: query!(highlights: "koto"),
                injections: query!(injections: "koto"),
                locals: query!(locals: "koto"),
                indents: query!(indents: "koto"),
                textobjects: query!(textobjects: "koto"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            block_comment_tokens: blocks(&[("#-", "-#")]),
            language_servers: strings(&["koto-ls"]),
            ..blank()
        },
    ]
}
