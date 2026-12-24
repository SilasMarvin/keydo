use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "ocaml".into(),
            grammar: Some(
                Grammar::git(
                    "ocaml",
                    "https://github.com/tree-sitter/tree-sitter-ocaml",
                    "59e2b9f63526db8b95cf59dde6b2402ec2e48b52",
                )
                .subpath("grammars/ocaml"),
            ),
            file_types: extensions(&["ml"]),
            shebangs: strings(&["ocaml", "ocamlrun", "ocamlscript"]),
            injection_regex: Some("ocaml".into()),
            queries: Queries {
                highlights: query!(highlights: "ocaml"),
                injections: query!(injections: "ocaml"),
                locals: query!(locals: "ocaml"),
                indents: query!(indents: "ocaml"),
                textobjects: query!(textobjects: "ocaml"),
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("(*", "*)")]),
            language_servers: strings(&["ocamllsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "ocaml-interface".into(),
            grammar: Some(
                Grammar::git(
                    "ocaml-interface",
                    "https://github.com/tree-sitter/tree-sitter-ocaml",
                    "59e2b9f63526db8b95cf59dde6b2402ec2e48b52",
                )
                .subpath("grammars/interface"),
            ),
            file_types: extensions(&["mli"]),
            queries: Queries {
                highlights: query!(highlights: "ocaml", "ocaml-interface"),
                injections: query!(injections: "ocaml-interface"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["(**)"]),
            block_comment_tokens: blocks(&[("(*", "*)")]),
            language_servers: strings(&["ocamllsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "odin".into(),
            grammar: Some(Grammar::git(
                "odin",
                "https://github.com/tree-sitter-grammars/tree-sitter-odin",
                "6c6b07e354a52f8f2a9bc776cbc262a74e74fd26",
            )),
            file_types: extensions(&["odin"]),
            queries: Queries {
                highlights: query!(highlights: "odin"),
                injections: query!(injections: "odin"),
                indents: query!(indents: "odin"),
                textobjects: query!(textobjects: "odin"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["ols"]),
            ..blank()
        },
        LanguageConfig {
            name: "ohm".into(),
            grammar: Some(Grammar::git(
                "ohm",
                "https://github.com/novusnota/tree-sitter-ohm",
                "a1de3e748a185a335b446613aaeff1eb10e83cdf",
            )),
            file_types: extensions(&["ohm"]),
            injection_regex: Some("ohm".into()),
            queries: Queries {
                highlights: query!(highlights: "ohm"),
                injections: query!(injections: "ohm"),
                indents: query!(indents: "ohm"),
                textobjects: query!(textobjects: "ohm"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/"), ("/**", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "opencl".into(),
            grammar: Some(Grammar::git(
                "opencl",
                "https://github.com/lefp/tree-sitter-opencl",
                "8e1d24a57066b3cd1bb9685bbc1ca9de5c1b78fb",
            )),
            file_types: extensions(&["cl"]),
            injection_regex: Some("(cl|opencl)".into()),
            queries: Queries {
                highlights: query!(highlights: "opencl"),
                injections: query!(injections: "c", "opencl"),
                indents: query!(indents: "c", "opencl"),
                textobjects: query!(textobjects: "c", "opencl"),
                ..Queries::default()
            },
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["clangd"]),
            ..blank()
        },
        LanguageConfig {
            name: "openscad".into(),
            grammar: Some(Grammar::git(
                "openscad",
                "https://github.com/openscad/tree-sitter-openscad",
                "4c36a4fb569688c97cfa28090031e039a6079244",
            )),
            file_types: extensions(&["scad"]),
            injection_regex: Some("openscad".into()),
            queries: Queries {
                highlights: query!(highlights: "openscad"),
                injections: query!(injections: "openscad"),
                locals: query!(locals: "openscad"),
                ..Queries::default()
            },
            indent: tabs(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["openscad-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "org".into(),
            grammar: Some(Grammar::git(
                "org",
                "https://github.com/milisims/tree-sitter-org",
                "698bb1a34331e68f83fc24bdd1b6f97016bb30de",
            )),
            file_types: extensions(&["org"]),
            injection_regex: Some("org".into()),
            queries: Queries {
                highlights: query!(highlights: "org"),
                injections: query!(injections: "org"),
                ..Queries::default()
            },
            indent: spaces(2),
            ..blank()
        },
    ]
}
