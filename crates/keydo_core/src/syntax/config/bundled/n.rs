use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::jinja2_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::yaml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "nasm".into(),
            grammar: Some(Grammar::git(
                "nasm",
                "https://github.com/naclsn/tree-sitter-nasm",
                "570f3d7be01fffc751237f4cfcf52d04e20532d1",
            )),
            file_types: extensions(&["asm", "S", "nasm"]),
            injection_regex: Some("n?asm".into()),
            queries: Queries {
                highlights: query!(highlights: "nasm"),
                injections: query!(injections: "nasm"),
                textobjects: query!(textobjects: "nasm"),
                ..Queries::default()
            },
            indent: spaces(8),
            comment_tokens: strings(&[";"]),
            language_servers: strings(&["asm-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "nearley".into(),
            grammar: Some(Grammar::git(
                "nearley",
                "https://github.com/mi2ebi/tree-sitter-nearley",
                "12d01113e194c8e83f6341aab8c2a5f21db9cac9",
            )),
            file_types: extensions(&["ne"]),
            queries: Queries {
                highlights: query!(highlights: "nearley"),
                injections: query!(injections: "nearley"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "nestedtext".into(),
            grammar: Some(yaml_grammar()),
            file_types: extensions(&["nt"]),
            injection_regex: Some("nestedtext".into()),
            queries: Queries {
                highlights: query!(highlights: "yaml", "nestedtext"),
                injections: query!(injections: "yaml", "nestedtext"),
                indents: query!(indents: "yaml", "nestedtext"),
                textobjects: query!(textobjects: "yaml", "nestedtext"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "nginx".into(),
            grammar: Some(Grammar::git(
                "nginx",
                "https://gitlab.com/joncoole/tree-sitter-nginx",
                "f6d13cf6281b25f2ce342a49a41a10a0381e00f0",
            )),
            file_types: files(
                &[],
                &["sites-available/*.conf", "sites-enabled/*.conf", "nginx.conf", "conf.d/*.conf"],
            ),
            injection_regex: Some("nginx".into()),
            queries: Queries {
                highlights: query!(highlights: "nginx"),
                injections: query!(injections: "nginx"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["nginx-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "nickel".into(),
            grammar: Some(Grammar::git(
                "nickel",
                "https://github.com/nickel-lang/tree-sitter-nickel",
                "88d836a24b3b11c8720874a1a9286b8ae838d30a",
            )),
            file_types: extensions(&["ncl"]),
            injection_regex: Some("nickel".into()),
            queries: Queries {
                highlights: query!(highlights: "nickel"),
                injections: query!(injections: "nickel"),
                indents: query!(indents: "nickel"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["nls"]),
            ..blank()
        },
        LanguageConfig {
            name: "nim".into(),
            grammar: Some(Grammar::git(
                "nim",
                "https://github.com/alaviss/tree-sitter-nim",
                "c5f0ce3b65222f5dbb1a12f9fe894524881ad590",
            )),
            file_types: extensions(&["nim", "nims", "nimble"]),
            injection_regex: Some("nim".into()),
            queries: Queries {
                highlights: query!(highlights: "nim"),
                injections: query!(injections: "nim"),
                indents: query!(indents: "nim"),
                textobjects: query!(textobjects: "nim"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            block_comment_tokens: blocks(&[("#[", "]#")]),
            language_servers: strings(&["nimlangserver"]),
            ..blank()
        },
        LanguageConfig {
            name: "nix".into(),
            grammar: Some(Grammar::git(
                "nix",
                "https://github.com/numtide/tree-sitter-nix",
                "70f34e95e30b7ebcc40815d4385d68576c4a15cd",
            )),
            file_types: extensions(&["nix"]),
            injection_regex: Some("nix".into()),
            queries: Queries {
                highlights: query!(highlights: "nix"),
                injections: query!(injections: "nix"),
                locals: query!(locals: "nix"),
                indents: query!(indents: "nix"),
                textobjects: query!(textobjects: "nix"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["nil", "nixd"]),
            ..blank()
        },
        LanguageConfig {
            name: "nu".into(),
            grammar: Some(Grammar::git(
                "nu",
                "https://github.com/nushell/tree-sitter-nu",
                "cc4624fbc6ec3563d98fbe8f215a8b8e10b16f32",
            )),
            file_types: extensions(&["nu", "nuon"]),
            shebangs: strings(&["nu"]),
            injection_regex: Some("nu".into()),
            queries: Queries {
                highlights: query!(highlights: "nu"),
                injections: query!(injections: "nu"),
                indents: query!(indents: "nu"),
                textobjects: query!(textobjects: "nu"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["nu-lsp", "nu-lint"]),
            ..blank()
        },
        LanguageConfig {
            name: "nunjucks".into(),
            grammar: Some(jinja2_grammar()),
            file_types: extensions(&["njk"]),
            injection_regex: Some("nunjucks".into()),
            queries: Queries {
                highlights: query!(highlights: "jinja", "nunjucks"),
                injections: query!(injections: "jinja", "nunjucks"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("{#", "#}")]),
            ..blank()
        },
    ]
}
