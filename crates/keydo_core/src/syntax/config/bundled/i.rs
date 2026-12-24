use crate::syntax::EditorConfigOverride;
use crate::syntax::SoftWrapConfigOverride;
use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::ini_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "idris".into(),
            file_types: extensions(&["idr"]),
            injection_regex: Some("idr".into()),
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("{-", "-}")]),
            language_servers: strings(&["idris2-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "iex".into(),
            grammar: Some(Grammar::git(
                "iex",
                "https://github.com/elixir-lang/tree-sitter-iex",
                "39f20bb51f502e32058684e893c0c0b00bb2332c",
            )),
            file_types: extensions(&["iex"]),
            injection_regex: Some("iex".into()),
            queries: Queries {
                highlights: query!(highlights: "iex"),
                injections: query!(injections: "iex"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "ini".into(),
            grammar: Some(ini_grammar()),
            file_types: files(
                &["ini", "desktop", "cfg", "directory"],
                &[
                    "mimeapps.list",
                    ".editorconfig",
                    ".npmrc",
                    "hgrc",
                    "npmrc",
                    "rclone.conf",
                    ".aws/config",
                    ".wslconfig",
                    ".buckconfig",
                    ".buckconfig.local",
                    ".buckconfig.d/*",
                    "/etc/buckconfig",
                    "/etc/buckconfig.d/*",
                    "aerc/*.conf",
                ],
            ),
            injection_regex: Some("ini".into()),
            queries: Queries {
                highlights: query!(highlights: "ini"),
                injections: query!(injections: "ini"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "ink".into(),
            grammar: Some(Grammar::git(
                "ink",
                "https://github.com/wldmr/tree-sitter-ink",
                "632072bab485ab4c705c39cb9aae9eaeac6893ba",
            )),
            file_types: extensions(&["ink"]),
            injection_regex: Some("ink".into()),
            queries: Queries {
                highlights: query!(highlights: "ink"),
                locals: query!(locals: "ink"),
                indents: query!(indents: "ink"),
                textobjects: query!(textobjects: "ink"),
                ..Queries::default()
            },
            editor: EditorConfigOverride {
                soft_wrap: Some(SoftWrapConfigOverride {
                    enable: Some(true),
                    ..Default::default()
                }),
                ..EditorConfigOverride::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "inko".into(),
            grammar: Some(Grammar::git(
                "inko",
                "https://github.com/inko-lang/tree-sitter-inko",
                "f58a87ac4dc6a7955c64c9e4408fbd693e804686",
            )),
            file_types: extensions(&["inko"]),
            injection_regex: Some("inko".into()),
            queries: Queries {
                highlights: query!(highlights: "inko"),
                injections: query!(injections: "inko"),
                locals: query!(locals: "inko"),
                indents: query!(indents: "inko"),
                textobjects: query!(textobjects: "inko"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
    ]
}
