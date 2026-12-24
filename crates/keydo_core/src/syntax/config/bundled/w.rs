use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::html_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::yaml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "wast".into(),
            grammar: Some(
                Grammar::git(
                    "wast",
                    "https://github.com/wasm-lsp/tree-sitter-wasm",
                    "2ca28a9f9d709847bf7a3de0942a84e912f59088",
                )
                .subpath("wast"),
            ),
            file_types: extensions(&["wast"]),
            queries: Queries {
                highlights: query!(highlights: "wat", "wast"),
                ..Queries::default()
            },
            comment_tokens: strings(&[";;"]),
            block_comment_tokens: blocks(&[("(;", ";)")]),
            ..blank()
        },
        LanguageConfig {
            name: "wat".into(),
            grammar: Some(
                Grammar::git(
                    "wat",
                    "https://github.com/wasm-lsp/tree-sitter-wasm",
                    "2ca28a9f9d709847bf7a3de0942a84e912f59088",
                )
                .subpath("wat"),
            ),
            file_types: extensions(&["wat"]),
            queries: Queries { highlights: query!(highlights: "wat"), ..Queries::default() },
            comment_tokens: strings(&[";;"]),
            block_comment_tokens: blocks(&[("(;", ";)")]),
            language_servers: strings(&["wasm-language-tools"]),
            ..blank()
        },
        LanguageConfig {
            name: "webc".into(),
            grammar: Some(html_grammar()),
            file_types: extensions(&["webc"]),
            injection_regex: Some("webc".into()),
            queries: Queries {
                highlights: query!(highlights: "html", "webc"),
                injections: query!(injections: "html", "webc"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            ..blank()
        },
        LanguageConfig {
            name: "werk".into(),
            grammar: Some(Grammar::git(
                "werk",
                "https://github.com/little-bonsai/tree-sitter-werk",
                "92b0f7fe98465c4c435794a58e961306193d1c1e",
            )),
            file_types: files(&["werk"], &["Werkfile"]),
            queries: Queries { highlights: query!(highlights: "werk"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "wesl".into(),
            grammar: Some(Grammar::git(
                "wesl",
                "https://github.com/wgsl-tooling-wg/tree-sitter-wesl",
                "94ee6122680ef8ce2173853ca7c99f7aaeeda8ce",
            )),
            file_types: extensions(&["wesl"]),
            queries: Queries {
                highlights: query!(highlights: "wesl"),
                injections: query!(injections: "wesl"),
                locals: query!(locals: "wesl"),
                textobjects: query!(textobjects: "wesl"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "wgsl".into(),
            grammar: Some(Grammar::git(
                "wgsl",
                "https://github.com/szebniok/tree-sitter-wgsl",
                "272e89ef2aeac74178edb9db4a83c1ffef80a463",
            )),
            file_types: extensions(&["wgsl"]),
            queries: Queries {
                highlights: query!(highlights: "wgsl"),
                injections: query!(injections: "wgsl"),
                indents: query!(indents: "wgsl"),
                textobjects: query!(textobjects: "wgsl"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["wgsl-analyzer"]),
            ..blank()
        },
        LanguageConfig {
            name: "wikitext".into(),
            grammar: Some(Grammar::git(
                "wikitext",
                "https://github.com/santhoshtr/tree-sitter-wikitext",
                "444214b31695e9dd4d32fb06247397fb8778a9d2",
            )),
            file_types: extensions(&["wikimedia", "mediawiki", "wikitext"]),
            queries: Queries { highlights: query!(highlights: "wikitext"), ..Queries::default() },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_servers: strings(&["wikitext-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "wit".into(),
            grammar: Some(Grammar::git(
                "wit",
                "https://github.com/hh9527/tree-sitter-wit",
                "c917790ab9aec50c5fd664cbfad8dd45110cfff3",
            )),
            file_types: extensions(&["wit"]),
            injection_regex: Some("wit".into()),
            queries: Queries {
                highlights: query!(highlights: "wit"),
                indents: query!(indents: "wit"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "woodpecker-ci".into(),
            grammar: Some(yaml_grammar()),
            file_types: files(
                &[],
                &[".woodpecker.yaml", ".woodpecker/*.yaml", ".woodpecker/*.yml"],
            ),
            injection_regex: Some("^woodpecker-ci$".into()),
            queries: Queries {
                highlights: query!(highlights: "woodpecker-ci"),
                injections: query!(injections: "woodpecker-ci"),
                indents: query!(indents: "yaml", "woodpecker-ci"),
                textobjects: query!(textobjects: "yaml", "woodpecker-ci"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["yaml-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "wren".into(),
            grammar: Some(Grammar::git(
                "wren",
                "https://git.sr.ht/~jummit/tree-sitter-wren",
                "6748694be32f11e7ec6b5faeb1b48ca6156d4e06",
            )),
            file_types: extensions(&["wren"]),
            injection_regex: Some("wren".into()),
            queries: Queries {
                highlights: query!(highlights: "wren"),
                injections: query!(injections: "wren"),
                locals: query!(locals: "wren"),
                indents: query!(indents: "wren"),
                textobjects: query!(textobjects: "wren"),
            },
            indent: spaces(2),
            ..blank()
        },
    ]
}
