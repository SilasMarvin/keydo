use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::hcl_grammar;
use crate::syntax::config::bundled::python_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::toml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "t32".into(),
            grammar: Some(Grammar::git(
                "t32",
                "https://gitlab.com/xasc/tree-sitter-t32",
                "6da5e3cbabd376b566d04282005e52ffe67ef74a",
            )),
            file_types: extensions(&["cmm", "t32"]),
            injection_regex: Some("t32".into()),
            queries: Queries {
                highlights: query!(highlights: "t32"),
                injections: query!(injections: "t32"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "tablegen".into(),
            grammar: Some(Grammar::git(
                "tablegen",
                "https://github.com/Flakebi/tree-sitter-tablegen",
                "3e9c4822ab5cdcccf4f8aa9dcd42117f736d51d9",
            )),
            file_types: extensions(&["td"]),
            injection_regex: Some("tablegen".into()),
            queries: Queries {
                highlights: query!(highlights: "tablegen"),
                injections: query!(injections: "tablegen"),
                indents: query!(indents: "tablegen"),
                textobjects: query!(textobjects: "tablegen"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "tact".into(),
            grammar: Some(Grammar::git(
                "tact",
                "https://github.com/tact-lang/tree-sitter-tact",
                "ec57ab29c86d632639726631fb2bb178d23e1c91",
            )),
            file_types: extensions(&["tact"]),
            injection_regex: Some("tact".into()),
            queries: Queries {
                highlights: query!(highlights: "tact"),
                injections: query!(injections: "tact"),
                locals: query!(locals: "tact"),
                indents: query!(indents: "tact"),
                textobjects: query!(textobjects: "tact"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "task".into(),
            grammar: Some(Grammar::git(
                "task",
                "https://github.com/alexanderbrevig/tree-sitter-task",
                "f2cb435c5dbf3ee19493e224485d977cb2d36d8b",
            )),
            file_types: extensions(&["task"]),
            injection_regex: Some("task".into()),
            queries: Queries {
                highlights: query!(highlights: "task"),
                injections: query!(injections: "task"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "tcl".into(),
            grammar: Some(Grammar::git(
                "tcl",
                "https://github.com/tree-sitter-grammars/tree-sitter-tcl",
                "56ad1fa6a34ba800e5495d1025a9b0fda338d5b8",
            )),
            file_types: extensions(&["tcl"]),
            shebangs: strings(&["tclsh", "tclish", "jimsh", "wish"]),
            injection_regex: Some("tcl".into()),
            queries: Queries {
                highlights: query!(highlights: "tcl"),
                indents: query!(indents: "tcl"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "teal".into(),
            grammar: Some(Grammar::git(
                "teal",
                "https://github.com/euclidianAce/tree-sitter-teal",
                "3db655924b2ff1c54fdf6371b5425ea6b5dccefe",
            )),
            file_types: extensions(&["tl"]),
            injection_regex: Some("teal".into()),
            queries: Queries {
                highlights: query!(highlights: "teal"),
                locals: query!(locals: "teal"),
                ..Queries::default()
            },
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("--[[", "--]]"), ("--[[", "]]")]),
            language_servers: strings(&["teal-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "templ".into(),
            grammar: Some(Grammar::git(
                "templ",
                "https://github.com/vrischmann/tree-sitter-templ",
                "68d6707ed20159ae7525241b8161c126dc1c620c",
            )),
            file_types: extensions(&["templ"]),
            queries: Queries {
                highlights: query!(highlights: "go", "templ"),
                injections: query!(injections: "go", "templ"),
                textobjects: query!(textobjects: "go", "templ"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["templ"]),
            ..blank()
        },
        LanguageConfig {
            name: "tera".into(),
            grammar: Some(Grammar::git(
                "tera",
                "https://github.com/uncenter/tree-sitter-tera",
                "3a38c368e806268daac9923a27e72bcafbbc16bb",
            )),
            file_types: extensions(&["tera"]),
            queries: Queries {
                highlights: query!(highlights: "tera"),
                injections: query!(injections: "tera"),
                locals: query!(locals: "tera"),
                ..Queries::default()
            },
            indent: spaces(4),
            block_comment_tokens: blocks(&[
                ("{#", "#}"),
                ("{#-", "-#}"),
                ("{#", "-#}"),
                ("{#-", "#}"),
            ]),
            ..blank()
        },
        LanguageConfig {
            name: "textproto".into(),
            grammar: Some(Grammar::git(
                "textproto",
                "https://github.com/PorterAtGoogle/tree-sitter-textproto",
                "568471b80fd8793d37ed01865d8c2208a9fefd1b",
            )),
            file_types: extensions(&["txtpb", "textpb", "textproto"]),
            queries: Queries {
                highlights: query!(highlights: "textproto"),
                indents: query!(indents: "textproto"),
                textobjects: query!(textobjects: "textproto"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "tfvars".into(),
            grammar: Some(hcl_grammar()),
            file_types: extensions(&["tfvars"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_id: Some("terraform-vars".into()),
            queries: Queries {
                highlights: query!(highlights: "hcl", "tfvars"),
                injections: query!(injections: "hcl", "tfvars"),
                indents: query!(indents: "hcl", "tfvars"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["terraform-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "thrift".into(),
            grammar: Some(Grammar::git(
                "thrift",
                "https://github.com/tree-sitter-grammars/tree-sitter-thrift",
                "68fd0d80943a828d9e6f49c58a74be1e9ca142cf",
            )),
            file_types: extensions(&["thrift"]),
            queries: Queries {
                highlights: query!(highlights: "thrift"),
                injections: query!(injections: "thrift"),
                locals: query!(locals: "thrift"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "tilt".into(),
            grammar: Some(python_grammar()),
            file_types: files(&["tiltfile"], &["Tiltfile"]),
            injection_regex: Some("[Tt]ilt(file)?".into()),
            queries: Queries {
                highlights: query!(highlights: "python", "tilt"),
                injections: query!(injections: "tilt"),
                indents: query!(indents: "python", "tilt"),
                textobjects: query!(textobjects: "python", "tilt"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["tilt"]),
            ..blank()
        },
        LanguageConfig {
            name: "tlaplus".into(),
            grammar: Some(Grammar::git(
                "tlaplus",
                "https://github.com/tlaplus-community/tree-sitter-tlaplus",
                "add40814fda369f6efd989977b2c498aaddde984",
            )),
            file_types: extensions(&["tla"]),
            injection_regex: Some("tla".into()),
            queries: Queries {
                highlights: query!(highlights: "tlaplus"),
                locals: query!(locals: "tlaplus"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["\\*"]),
            block_comment_tokens: blocks(&[("(*", "*)")]),
            ..blank()
        },
        LanguageConfig {
            name: "todotxt".into(),
            grammar: Some(Grammar::git(
                "todotxt",
                "https://github.com/arnarg/tree-sitter-todotxt",
                "3937c5cd105ec4127448651a21aef45f52d19609",
            )),
            file_types: files(&["todotxt"], &["*.todo.txt"]),
            queries: Queries { highlights: query!(highlights: "todotxt"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "tolk".into(),
            grammar: Some(
                Grammar::git(
                    "tolk",
                    "https://github.com/ton-blockchain/ton-language-server",
                    "e90dbb89f8ec8fbf8a16b61a31d6cc19a840de4f",
                )
                .subpath("server/src/languages/tolk/tree-sitter-tolk"),
            ),
            file_types: extensions(&["tolk"]),
            injection_regex: Some("tolk".into()),
            queries: Queries {
                highlights: query!(highlights: "tolk"),
                injections: query!(injections: "tolk"),
                indents: query!(indents: "tolk"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "toml".into(),
            grammar: Some(toml_grammar()),
            file_types: files(
                &["toml"],
                &[
                    "pdm.lock",
                    "poetry.lock",
                    "Cargo.lock",
                    "uv.lock",
                    "containers.conf",
                    "containers.conf.d/*.conf",
                    "containers.conf.modules/*.conf",
                    "mounts.conf",
                    "policy.conf",
                    "registries.conf",
                    "storage.conf",
                    "staticcheck.conf",
                ],
            ),
            injection_regex: Some("toml".into()),
            queries: Queries {
                highlights: query!(highlights: "toml"),
                injections: query!(injections: "toml"),
                indents: query!(indents: "toml"),
                textobjects: query!(textobjects: "toml"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["taplo", "tombi"]),
            ..blank()
        },
        LanguageConfig {
            name: "tql".into(),
            grammar: Some(Grammar::git(
                "tql",
                "https://github.com/tenzir/tree-sitter-tql",
                "477e8ba230867b9135deb7af88ea96f160900173",
            )),
            file_types: extensions(&["tql"]),
            injection_regex: Some("tql".into()),
            queries: Queries {
                highlights: query!(highlights: "tql"),
                indents: query!(indents: "tql"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "tsq".into(),
            grammar: Some(Grammar::git(
                "query",
                "https://github.com/tree-sitter-grammars/tree-sitter-query",
                "a6674e279b14958625d7a530cabe06119c7a1532",
            )),
            file_types: files(
                &[],
                &[
                    "queries/*.scm",
                    "injections.scm",
                    "highlights.scm",
                    "indents.scm",
                    "textobjects.scm",
                    "locals.scm",
                    "tags.scm",
                ],
            ),
            injection_regex: Some("tsq".into()),
            queries: Queries {
                highlights: query!(highlights: "tsq"),
                injections: query!(injections: "tsq"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            language_servers: strings(&["ts_query_ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "tsx".into(),
            grammar: Some(
                Grammar::git(
                    "tsx",
                    "https://github.com/tree-sitter/tree-sitter-typescript",
                    "75b3874edb2dc714fb1fd77a32013d0f8699989f",
                )
                .subpath("tsx"),
            ),
            file_types: extensions(&["tsx"]),
            injection_regex: Some("(tsx)".into()),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_id: Some("typescriptreact".into()),
            queries: Queries {
                highlights: query!(highlights: "ecma", "_typescript", "_jsx", "tsx"),
                injections: query!(injections: "ecma", "tsx"),
                locals: query!(locals: "_typescript", "ecma", "tsx"),
                indents: query!(indents: "_jsx", "_typescript", "ecma", "tsx"),
                textobjects: query!(textobjects: "_jsx", "_typescript", "ecma", "tsx"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["typescript-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "twig".into(),
            grammar: Some(Grammar::git(
                "twig",
                "https://github.com/gbprod/tree-sitter-twig",
                "0afd9a6d808944e65a7be393e31868b85345735f",
            )),
            file_types: extensions(&["twig"]),
            injection_regex: Some("twig".into()),
            queries: Queries {
                highlights: query!(highlights: "twig"),
                injections: query!(injections: "twig"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("{#", "#}")]),
            ..blank()
        },
        LanguageConfig {
            name: "typescript".into(),
            grammar: Some(
                Grammar::git(
                    "typescript",
                    "https://github.com/tree-sitter/tree-sitter-typescript",
                    "75b3874edb2dc714fb1fd77a32013d0f8699989f",
                )
                .subpath("typescript"),
            ),
            file_types: extensions(&["ts", "mts", "cts"]),
            shebangs: strings(&["deno", "bun", "ts-node"]),
            injection_regex: Some("(ts|typescript)".into()),
            queries: Queries {
                highlights: query!(highlights: "ecma", "_typescript", "typescript"),
                injections: query!(injections: "ecma", "typescript"),
                locals: query!(locals: "_typescript", "ecma", "typescript"),
                indents: query!(indents: "_typescript", "ecma", "typescript"),
                textobjects: query!(textobjects: "_typescript", "ecma", "typescript"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["typescript-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "typespec".into(),
            grammar: Some(Grammar::git(
                "typespec",
                "https://github.com/happenslol/tree-sitter-typespec",
                "0ee05546d73d8eb64635ed8125de6f35c77759fe",
            )),
            file_types: extensions(&["tsp"]),
            injection_regex: Some("(tsp|typespec)".into()),
            queries: Queries {
                highlights: query!(highlights: "typespec"),
                injections: query!(injections: "typespec"),
                indents: query!(indents: "typespec"),
                textobjects: query!(textobjects: "typespec"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["typespec"]),
            ..blank()
        },
        LanguageConfig {
            name: "typst".into(),
            grammar: Some(Grammar::git(
                "typst",
                "https://github.com/uben0/tree-sitter-typst",
                "13863ddcbaa7b68ee6221cea2e3143415e64aea4",
            )),
            file_types: extensions(&["typst", "typ"]),
            injection_regex: Some("typ(st)?".into()),
            queries: Queries {
                highlights: query!(highlights: "typst"),
                injections: query!(injections: "typst"),
                textobjects: query!(textobjects: "typst"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["tinymist"]),
            ..blank()
        },
    ]
}
