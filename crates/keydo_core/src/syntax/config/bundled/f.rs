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
            name: "fennel".into(),
            grammar: Some(Grammar::git(
                "fennel",
                "https://github.com/alexmozaidze/tree-sitter-fennel",
                "3f0f6b24d599e92460b969aabc4f4c5a914d15a0",
            )),
            file_types: extensions(&["fnl", "fnlm"]),
            shebangs: strings(&["fennel"]),
            queries: Queries {
                highlights: query!(highlights: "fennel"),
                locals: query!(locals: "fennel"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            language_servers: strings(&["fennel-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "fga".into(),
            grammar: Some(Grammar::git(
                "fga",
                "https://github.com/matoous/tree-sitter-fga",
                "ce72d1c484ba133a18e966d67be66bce85695451",
            )),
            file_types: files(&["fga"], &["fga.mod"]),
            injection_regex: Some("fga".into()),
            queries: Queries {
                highlights: query!(highlights: "fga"),
                injections: query!(injections: "fga"),
                locals: query!(locals: "fga"),
                indents: query!(indents: "fga"),
                textobjects: query!(textobjects: "fga"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "fidl".into(),
            grammar: Some(Grammar::git(
                "fidl",
                "https://github.com/google/tree-sitter-fidl",
                "0a8910f293268e27ff554357c229ba172b0eaed2",
            )),
            file_types: extensions(&["fidl"]),
            injection_regex: Some("fidl".into()),
            queries: Queries {
                highlights: query!(highlights: "fidl"),
                injections: query!(injections: "fidl"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "fish".into(),
            grammar: Some(Grammar::git(
                "fish",
                "https://github.com/ram02z/tree-sitter-fish",
                "f435b0bd772578c70e5d158b85267bb886316f88",
            )),
            file_types: extensions(&["fish"]),
            shebangs: strings(&["fish"]),
            injection_regex: Some("fish".into()),
            queries: Queries {
                highlights: query!(highlights: "fish"),
                injections: query!(injections: "fish"),
                locals: query!(locals: "fish"),
                indents: query!(indents: "fish"),
                textobjects: query!(textobjects: "fish"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["fish-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "flatbuffers".into(),
            grammar: Some(Grammar::git(
                "flatbuffers",
                "https://github.com/yuanchenxi95/tree-sitter-flatbuffers",
                "95e6f9ef101ea97e870bf6eebc0bd1fdfbaf5490",
            )),
            file_types: extensions(&["fbs"]),
            injection_regex: Some("(flatbuffers?|fbs)".into()),
            queries: Queries {
                highlights: query!(highlights: "flatbuffers"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "forth".into(),
            grammar: Some(Grammar::git(
                "forth",
                "https://github.com/alexanderbrevig/tree-sitter-forth",
                "360ef13f8c609ec6d2e80782af69958b84e36cd0",
            )),
            file_types: extensions(&["forth", "fth", "4th"]),
            injection_regex: Some("forth".into()),
            queries: Queries {
                highlights: query!(highlights: "forth"),
                injections: query!(injections: "forth"),
                ..Queries::default()
            },
            indent: spaces(3),
            comment_tokens: strings(&["\\"]),
            language_servers: strings(&["forth-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "fortran".into(),
            grammar: Some(Grammar::git(
                "fortran",
                "https://github.com/stadelmanma/tree-sitter-fortran",
                "2880b7aab4fb7cc618de1ef3d4c6d93b2396c031",
            )),
            file_types: extensions(&["f", "for", "f90", "f95", "f03", "F", "F90", "F95", "F03"]),
            injection_regex: Some("fortran".into()),
            queries: Queries {
                highlights: query!(highlights: "fortran"),
                injections: query!(injections: "fortran"),
                indents: query!(indents: "fortran"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["!"]),
            language_servers: strings(&["fortls"]),
            ..blank()
        },
        LanguageConfig {
            name: "freebasic".into(),
            grammar: Some(Grammar::git(
                "freebasic",
                "https://github.com/Ra77a3l3-jar/tree-sitter-freebasic",
                "dbf696adb4c0b9c020074e75043c90592981ee7f",
            )),
            file_types: extensions(&["bas", "bi"]),
            injection_regex: Some("freebasic".into()),
            queries: Queries {
                highlights: query!(highlights: "freebasic"),
                indents: query!(indents: "freebasic"),
                textobjects: query!(textobjects: "freebasic"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["'", "REM"]),
            ..blank()
        },
        LanguageConfig {
            name: "fsharp".into(),
            grammar: Some(
                Grammar::git(
                    "fsharp",
                    "https://github.com/ionide/tree-sitter-fsharp",
                    "cfc12456941da47b64b7a3994f8dccdc9fe7d2c9",
                )
                .subpath("fsharp"),
            ),
            file_types: extensions(&["fs", "fsx", "fsi", "fsscript"]),
            injection_regex: Some("fsharp".into()),
            queries: Queries {
                highlights: query!(highlights: "fsharp"),
                injections: query!(injections: "fsharp"),
                locals: query!(locals: "fsharp"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//", "///"]),
            block_comment_tokens: blocks(&[("(*", "*)")]),
            language_servers: strings(&["fsharp-ls"]),
            ..blank()
        },
    ]
}
