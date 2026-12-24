use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::bash_grammar;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::python_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "p".into(),
            grammar: Some(Grammar::git(
                "p",
                "https://github.com/battesonb/tree-sitter-p",
                "701dcc1c72f425f78bc128d2b8031686a60ae058",
            )),
            file_types: extensions(&["p"]),
            injection_regex: Some("p".into()),
            queries: Queries {
                highlights: query!(highlights: "p"),
                locals: query!(locals: "p"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "pascal".into(),
            grammar: Some(Grammar::git(
                "pascal",
                "https://github.com/Isopod/tree-sitter-pascal",
                "042119eca2e18a60e56317fb06ee3ba5c32cb447",
            )),
            file_types: extensions(&["pas", "lpr", "lfm"]),
            injection_regex: Some("pascal".into()),
            queries: Queries {
                highlights: query!(highlights: "pascal"),
                injections: query!(injections: "pascal"),
                locals: query!(locals: "pascal"),
                textobjects: query!(textobjects: "pascal"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("{", "}")]),
            language_servers: strings(&["pasls"]),
            ..blank()
        },
        LanguageConfig {
            name: "passwd".into(),
            grammar: Some(Grammar::git(
                "passwd",
                "https://github.com/ath3/tree-sitter-passwd",
                "20239395eacdc2e0923a7e5683ad3605aee7b716",
            )),
            file_types: files(&[], &["passwd"]),
            queries: Queries { highlights: query!(highlights: "passwd"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "pem".into(),
            grammar: Some(Grammar::git(
                "pem",
                "https://github.com/mtoohey31/tree-sitter-pem",
                "62842ea106ff66876f9af4cccdf87913d1ed912e",
            )),
            file_types: extensions(&["pem", "cert", "crt"]),
            injection_regex: Some("pem".into()),
            queries: Queries { highlights: query!(highlights: "pem"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "penrose".into(),
            grammar: Some(Grammar::git(
                "penrose",
                "https://github.com/klukaszek/tree-sitter-penrose",
                "d9368ff7f743b2ac2145a3342db13b1ad950cba5",
            )),
            file_types: extensions(&["substance", "style", "domain"]),
            queries: Queries {
                highlights: query!(highlights: "penrose"),
                injections: query!(injections: "penrose"),
                textobjects: query!(textobjects: "penrose"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            ..blank()
        },
        LanguageConfig {
            name: "perl".into(),
            grammar: Some(Grammar::git(
                "perl",
                "https://github.com/tree-sitter-perl/tree-sitter-perl",
                "72a08a496a23212f23802490ef6f4700d68cfd0e",
            )),
            file_types: files(
                &[
                    "pl", "pm", "t", "psgi", "raku", "rakumod", "rakutest", "rakudoc", "nqp", "p6",
                    "pl6", "pm6",
                ],
                &["latexmkrc", ".latexmkrc"],
            ),
            shebangs: strings(&["perl"]),
            queries: Queries {
                highlights: query!(highlights: "perl"),
                injections: query!(injections: "perl"),
                indents: query!(indents: "perl"),
                textobjects: query!(textobjects: "perl"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["perlnavigator"]),
            ..blank()
        },
        LanguageConfig {
            name: "pest".into(),
            grammar: Some(Grammar::git(
                "pest",
                "https://github.com/pest-parser/tree-sitter-pest",
                "c19629a0c50e6ca2485c3b154b1dde841a08d169",
            )),
            file_types: extensions(&["pest"]),
            injection_regex: Some("pest".into()),
            queries: Queries {
                highlights: query!(highlights: "pest"),
                injections: query!(injections: "pest"),
                indents: query!(indents: "pest"),
                textobjects: query!(textobjects: "pest"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//", "///", "//!"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["pest-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "php".into(),
            grammar: Some(
                Grammar::git(
                    "php",
                    "https://github.com/tree-sitter/tree-sitter-php",
                    "3f2465c217d0a966d41e584b42d75522f2a3149e",
                )
                .subpath("php"),
            ),
            file_types: extensions(&["php", "php4", "php5", "phtml", "ctp"]),
            shebangs: strings(&["php"]),
            injection_regex: Some("php".into()),
            queries: Queries {
                highlights: query!(highlights: "php"),
                injections: query!(injections: "php"),
                locals: query!(locals: "php"),
                indents: query!(indents: "php"),
                textobjects: query!(textobjects: "php"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/"), ("/**", "*/")]),
            language_servers: strings(&["intelephense"]),
            ..blank()
        },
        LanguageConfig {
            name: "php-only".into(),
            grammar: Some(
                Grammar::git(
                    "php-only",
                    "https://github.com/tree-sitter/tree-sitter-php",
                    "3f2465c217d0a966d41e584b42d75522f2a3149e",
                )
                .subpath("php_only"),
            ),
            injection_regex: Some("php-only".into()),
            queries: Queries {
                highlights: query!(highlights: "php-only"),
                injections: query!(injections: "php-only"),
                locals: query!(locals: "php-only"),
                ..Queries::default()
            },
            indent: spaces(4),
            ..blank()
        },
        LanguageConfig {
            name: "picat".into(),
            grammar: Some(Grammar::git(
                "picat",
                "https://github.com/dlr-ft/tree-sitter-picat",
                "ecb6b07d280f2cef8214bc4b999ad83ac1d9205c",
            )),
            file_types: extensions(&["pi", "picat"]),
            shebangs: strings(&["picat"]),
            injection_regex: Some("(pi|picat)".into()),
            queries: Queries {
                highlights: query!(highlights: "picat"),
                locals: query!(locals: "picat"),
                indents: query!(indents: "picat"),
                textobjects: query!(textobjects: "picat"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["%"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "pip-requirements".into(),
            grammar: Some(Grammar::git(
                "requirements",
                "https://github.com/tree-sitter-grammars/tree-sitter-requirements",
                "2c3bb291f497258ba417d052faa14a2dfee6d401",
            )),
            file_types: files(&[], &["requirements.txt", "constraints.txt"]),
            injection_regex: Some(r"(pip-)?requirements(\.txt)?".into()),
            queries: Queries {
                highlights: query!(highlights: "pip-requirements"),
                injections: query!(injections: "pip-requirements"),
                ..Queries::default()
            },
            ..blank()
        },
        LanguageConfig {
            name: "pkgbuild".into(),
            grammar: Some(bash_grammar()),
            file_types: files(&[], &["PKGBUILD"]),
            queries: Queries {
                highlights: query!(highlights: "bash", "pkgbuild"),
                injections: query!(injections: "bash", "pkgbuild"),
                indents: query!(indents: "bash", "pkgbuild"),
                textobjects: query!(textobjects: "bash", "pkgbuild"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["termux-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "pkl".into(),
            grammar: Some(Grammar::git(
                "pkl",
                "https://github.com/apple/tree-sitter-pkl",
                "c03f04a313b712f8ab00a2d862c10b37318699ae",
            )),
            file_types: files(&["pkl", "pcf"], &["PklProject"]),
            injection_regex: Some("pkl".into()),
            queries: Queries {
                highlights: query!(highlights: "pkl"),
                injections: query!(injections: "pkl"),
                indents: query!(indents: "pkl"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["pkl-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "po".into(),
            grammar: Some(Grammar::git(
                "po",
                "https://github.com/erasin/tree-sitter-po",
                "417cee9abb2053ed26b19e7de972398f2da9b29e",
            )),
            file_types: extensions(&["po", "pot"]),
            queries: Queries {
                highlights: query!(highlights: "po"),
                textobjects: query!(textobjects: "po"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "pod".into(),
            grammar: Some(Grammar::git(
                "pod",
                "https://github.com/tree-sitter-perl/tree-sitter-pod",
                "cd1931314beafeebc957964c65802961e283411e",
            )),
            file_types: extensions(&["pod"]),
            injection_regex: Some("pod".into()),
            queries: Queries { highlights: query!(highlights: "pod"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "ponylang".into(),
            grammar: Some(Grammar::git(
                "ponylang",
                "https://github.com/mfelsche/tree-sitter-ponylang",
                "ef66b151bc2604f431b5668fcec4747db4290e11",
            )),
            file_types: extensions(&["pony"]),
            injection_regex: Some("pony".into()),
            queries: Queries {
                highlights: query!(highlights: "ponylang"),
                locals: query!(locals: "ponylang"),
                indents: query!(indents: "ponylang"),
                textobjects: query!(textobjects: "ponylang"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["pony-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "powershell".into(),
            grammar: Some(Grammar::git(
                "powershell",
                "https://github.com/airbus-cert/tree-sitter-powershell",
                "c9316be0faca5d5b9fd3b57350de650755f42dc0",
            )),
            file_types: extensions(&["ps1", "psm1", "psd1", "pscc", "psrc"]),
            shebangs: strings(&["pwsh", "powershell"]),
            injection_regex: Some("(pwsh|powershell)".into()),
            queries: Queries {
                highlights: query!(highlights: "powershell"),
                injections: query!(injections: "powershell"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            block_comment_tokens: blocks(&[("<#", "#>")]),
            ..blank()
        },
        LanguageConfig {
            name: "prisma".into(),
            grammar: Some(Grammar::git(
                "prisma",
                "https://github.com/victorhqc/tree-sitter-prisma",
                "eca2596a355b1a9952b4f80f8f9caed300a272b5",
            )),
            file_types: extensions(&["prisma"]),
            injection_regex: Some("prisma".into()),
            queries: Queries {
                highlights: query!(highlights: "prisma"),
                textobjects: query!(textobjects: "prisma"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["prisma-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "prolog".into(),
            grammar: Some(
                Grammar::git(
                    "prolog",
                    "https://codeberg.org/foxy/tree-sitter-prolog",
                    "d8d415f6a1cf80ca138524bcc395810b176d40fa",
                )
                .subpath("grammars/prolog"),
            ),
            file_types: extensions(&["prolog"]),
            shebangs: strings(&["swipl"]),
            queries: Queries {
                highlights: query!(highlights: "prolog"),
                injections: query!(injections: "prolog"),
                indents: query!(indents: "prolog"),
                ..Queries::default()
            },
            comment_tokens: strings(&["%"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["swipl"]),
            ..blank()
        },
        LanguageConfig {
            name: "properties".into(),
            grammar: Some(Grammar::git(
                "properties",
                "https://github.com/tree-sitter-grammars/tree-sitter-properties",
                "6310671b24d4e04b803577b1c675d765cbd5773b",
            )),
            file_types: extensions(&["properties", "prefs"]),
            injection_regex: Some("properties".into()),
            queries: Queries {
                highlights: query!(highlights: "properties"),
                injections: query!(injections: "properties"),
                locals: query!(locals: "properties"),
                textobjects: query!(textobjects: "properties"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "protobuf".into(),
            grammar: Some(Grammar::git(
                "proto",
                "https://github.com/sdoerner/tree-sitter-proto",
                "35a6a3b543e418b7037328261f40e912c767c598",
            )),
            file_types: extensions(&["proto"]),
            injection_regex: Some("proto".into()),
            queries: Queries {
                highlights: query!(highlights: "protobuf"),
                injections: query!(injections: "protobuf"),
                indents: query!(indents: "protobuf"),
                textobjects: query!(textobjects: "protobuf"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["buf", "pbkit", "protols"]),
            ..blank()
        },
        LanguageConfig {
            name: "proverif".into(),
            grammar: Some(Grammar::git(
                "proverif",
                "https://codeberg.org/maribu/tree-sitter-proverif",
                "7741807092c4009c1fe4c3648da60ca72b1b80f1",
            )),
            file_types: extensions(&["pv"]),
            injection_regex: Some("proverif".into()),
            queries: Queries { highlights: query!(highlights: "proverif"), ..Queries::default() },
            indent: spaces(8),
            block_comment_tokens: blocks(&[("(*", "*)")]),
            ..blank()
        },
        LanguageConfig {
            name: "prql".into(),
            grammar: Some(Grammar::git(
                "prql",
                "https://github.com/PRQL/tree-sitter-prql",
                "09e158cd3650581c0af4c49c2e5b10c4834c8646",
            )),
            file_types: extensions(&["prql"]),
            injection_regex: Some("prql".into()),
            queries: Queries {
                highlights: query!(highlights: "prql"),
                injections: query!(injections: "prql"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "ptx".into(),
            grammar: Some(Grammar::git(
                "ptx",
                "https://codeberg.org/jer-gremlin/tree-sitter-ptx",
                "3dfa6758d4c15832d051f933101992b9e01d6611",
            )),
            file_types: extensions(&["ptx"]),
            injection_regex: Some("ptx".into()),
            queries: Queries {
                highlights: query!(highlights: "ptx"),
                indents: query!(indents: "ptx"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "pug".into(),
            grammar: Some(Grammar::git(
                "pug",
                "https://github.com/zealot128/tree-sitter-pug",
                "13e9195370172c86a8b88184cc358b23b677cc46",
            )),
            file_types: extensions(&["pug"]),
            queries: Queries {
                highlights: query!(highlights: "pug"),
                injections: query!(injections: "pug"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//", "//-"]),
            ..blank()
        },
        LanguageConfig {
            name: "puppet".into(),
            grammar: Some(Grammar::git(
                "puppet",
                "https://github.com/tree-sitter-grammars/tree-sitter-puppet",
                "15f192929b7d317f5914de2b4accd37b349182a6",
            )),
            file_types: extensions(&["pp"]),
            injection_regex: Some("puppet".into()),
            queries: Queries {
                highlights: query!(highlights: "puppet"),
                injections: query!(injections: "puppet"),
                locals: query!(locals: "puppet"),
                indents: query!(indents: "puppet"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["puppet-languageserver"]),
            ..blank()
        },
        LanguageConfig {
            name: "purescript".into(),
            grammar: Some(Grammar::git(
                "purescript",
                "https://github.com/postsolar/tree-sitter-purescript",
                "f541f95ffd6852fbbe88636317c613285bc105af",
            )),
            file_types: extensions(&["purs"]),
            injection_regex: Some("purescript".into()),
            queries: Queries {
                highlights: query!(highlights: "purescript"),
                injections: query!(injections: "purescript"),
                locals: query!(locals: "purescript"),
                textobjects: query!(textobjects: "purescript"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("{-", "-}")]),
            language_servers: strings(&["purescript-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "python".into(),
            grammar: Some(python_grammar()),
            file_types: files(
                &["py", "pyi", "py3", "pyw", "ptl", "rpy", "cpy", "ipy", "pyt"],
                &[
                    ".python_history",
                    ".pythonstartup",
                    ".pythonrc",
                    "*SConstruct",
                    "*SConscript",
                    "*sconstruct",
                ],
            ),
            shebangs: strings(&["python", "uv"]),
            injection_regex: Some("py(thon)?".into()),
            queries: Queries {
                highlights: query!(highlights: "python"),
                injections: query!(injections: "python"),
                locals: query!(locals: "python"),
                indents: query!(indents: "python"),
                textobjects: query!(textobjects: "python"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["ty", "ruff", "jedi", "pylsp", "zuban"]),
            ..blank()
        },
    ]
}
