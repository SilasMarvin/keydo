use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::hcl_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::scheme_grammar;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;
use crate::syntax::config::bundled::yaml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "d".into(),
            grammar: Some(Grammar::git(
                "d",
                "https://github.com/gdamore/tree-sitter-d",
                "8bcb13dbddf16ca44a42f8e98e8cf3d86b2b2e48",
            )),
            file_types: extensions(&["d", "dd"]),
            injection_regex: Some("d".into()),
            queries: Queries {
                highlights: query!(highlights: "d"),
                injections: query!(injections: "d"),
                locals: query!(locals: "d"),
                indents: query!(indents: "d"),
                textobjects: query!(textobjects: "d"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["serve-d"]),
            ..blank()
        },
        LanguageConfig {
            name: "dart".into(),
            grammar: Some(Grammar::git(
                "dart",
                "https://github.com/UserNobody14/tree-sitter-dart",
                "a9bdfa3db2fbc9b9f12c93450d04a671f33a5102",
            )),
            file_types: extensions(&["dart"]),
            queries: Queries {
                highlights: query!(highlights: "dart"),
                injections: query!(injections: "dart"),
                locals: query!(locals: "dart"),
                indents: query!(indents: "dart"),
                textobjects: query!(textobjects: "dart"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//", "///"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["dart"]),
            ..blank()
        },
        LanguageConfig {
            name: "dbml".into(),
            grammar: Some(Grammar::git(
                "dbml",
                "https://github.com/dynamotn/tree-sitter-dbml",
                "2e2fa5640268c33c3d3f27f7e676f631a9c68fd9",
            )),
            file_types: extensions(&["dbml"]),
            injection_regex: Some("dbml".into()),
            queries: Queries { highlights: query!(highlights: "dbml"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "debian".into(),
            grammar: Some(Grammar::git(
                "debian",
                "https://gitlab.com/MggMuggins/tree-sitter-debian",
                "9b3f4b78c45aab8a2f25a5f9e7bbc00995bc3dde",
            )),
            file_types: files(
                &["dsc", "changes"],
                &[
                    "debian/control",
                    "debian/copyright",
                    "debian/watch",
                    "debian/changelog",
                    "debian/source/format",
                    "debian/source/options",
                    "debian/source/local-options",
                    "debian/tests/control",
                    "debian/upstream/metadata",
                    "debian/rules",
                    "etc/apt/sources.list.d/*.sources",
                ],
            ),
            queries: Queries { highlights: query!(highlights: "debian"), ..Queries::default() },
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["debian-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "devicetree".into(),
            grammar: Some(Grammar::git(
                "devicetree",
                "https://github.com/joelspadin/tree-sitter-devicetree",
                "e78bf56f206cb47bee28a217423acb651e076848",
            )),
            file_types: extensions(&["dts", "dtsi"]),
            injection_regex: Some("(dtsi?|devicetree|fdt)".into()),
            queries: Queries { highlights: query!(highlights: "devicetree"), ..Queries::default() },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["dts-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "dhall".into(),
            grammar: Some(Grammar::git(
                "dhall",
                "https://github.com/jbellerb/tree-sitter-dhall",
                "affb6ee38d629c9296749767ab832d69bb0d9ea8",
            )),
            file_types: extensions(&["dhall"]),
            injection_regex: Some("dhall".into()),
            queries: Queries {
                highlights: query!(highlights: "dhall"),
                injections: query!(injections: "dhall"),
                textobjects: query!(textobjects: "dhall"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("{-", "-}")]),
            language_servers: strings(&["dhall-lsp-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "diff".into(),
            grammar: Some(Grammar::git(
                "diff",
                "https://github.com/the-mikedavis/tree-sitter-diff",
                "2520c3f934b3179bb540d23e0ef45f75304b5fed",
            )),
            file_types: extensions(&["diff", "patch", "rej"]),
            injection_regex: Some("diff".into()),
            queries: Queries { highlights: query!(highlights: "diff"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "djot".into(),
            grammar: Some(Grammar::git(
                "djot",
                "https://github.com/treeman/tree-sitter-djot",
                "759a61896ccb2200a4becec4443e768638a21d58",
            )),
            file_types: extensions(&["dj", "djot"]),
            injection_regex: Some("dj|djot".into()),
            queries: Queries {
                highlights: query!(highlights: "djot"),
                injections: query!(injections: "djot"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("{%", "%}")]),
            ..blank()
        },
        LanguageConfig {
            name: "docker-bake".into(),
            grammar: Some(hcl_grammar()),
            file_types: files(&[], &["docker-bake.hcl", "docker-bake.override.hcl"]),
            injection_regex: Some("docker-bake".into()),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_id: Some("dockerbake".into()),
            queries: Queries {
                highlights: query!(highlights: "hcl", "docker-bake"),
                injections: query!(injections: "docker-bake"),
                indents: query!(indents: "hcl", "docker-bake"),
                textobjects: query!(textobjects: "hcl", "docker-bake"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["docker-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "docker-compose".into(),
            grammar: Some(yaml_grammar()),
            file_types: files(
                &[],
                &["docker-compose.yaml", "docker-compose.yml", "compose.yaml", "compose.yml"],
            ),
            language_id: Some("dockercompose".into()),
            queries: Queries {
                highlights: query!(highlights: "yaml", "docker-compose"),
                injections: query!(injections: "yaml", "docker-compose"),
                indents: query!(indents: "yaml", "docker-compose"),
                textobjects: query!(textobjects: "yaml", "docker-compose"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&[
                "docker-compose-langserver",
                "yaml-language-server",
                "docker-language-server",
            ]),
            ..blank()
        },
        LanguageConfig {
            name: "dockerfile".into(),
            grammar: Some(Grammar::git(
                "dockerfile",
                "https://github.com/camdencheek/tree-sitter-dockerfile",
                "971acdd908568b4531b0ba28a445bf0bb720aba5",
            )),
            file_types: files(
                &["Dockerfile", "dockerfile", "Containerfile", "containerfile"],
                &[
                    "Dockerfile",
                    "Dockerfile.*",
                    "dockerfile",
                    "dockerfile.*",
                    "Containerfile",
                    "Containerfile.*",
                    "containerfile",
                    "containerfile.*",
                ],
            ),
            injection_regex: Some("docker|dockerfile".into()),
            queries: Queries {
                highlights: query!(highlights: "dockerfile"),
                injections: query!(injections: "dockerfile"),
                textobjects: query!(textobjects: "dockerfile"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["docker-langserver", "docker-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "dot".into(),
            grammar: Some(Grammar::git(
                "dot",
                "https://github.com/rydesun/tree-sitter-dot",
                "917230743aa10f45a408fea2ddb54bbbf5fbe7b7",
            )),
            file_types: extensions(&["dot"]),
            injection_regex: Some("dot".into()),
            queries: Queries {
                highlights: query!(highlights: "dot"),
                injections: query!(injections: "dot"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["dot-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "doxyfile".into(),
            grammar: Some(Grammar::git(
                "doxyfile",
                "https://github.com/tingerrr/tree-sitter-doxyfile",
                "18e44c6da639632a4e42264c7193df34be915f34",
            )),
            file_types: files(&[], &["Doxyfile"]),
            injection_regex: Some("[Dd]oxyfile".into()),
            queries: Queries {
                highlights: query!(highlights: "doxyfile"),
                injections: query!(injections: "doxyfile"),
                indents: query!(indents: "doxyfile"),
                textobjects: query!(textobjects: "doxyfile"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "drools".into(),
            file_types: extensions(&["drl"]),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["drools-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "dtd".into(),
            grammar: Some(Grammar::git(
                "dtd",
                "https://github.com/KMikeeU/tree-sitter-dtd",
                "6116becb02a6b8e9588ef73d300a9ba4622e156f",
            )),
            file_types: extensions(&["dtd", "ent"]),
            injection_regex: Some("dtd".into()),
            queries: Queries {
                highlights: query!(highlights: "dtd"),
                injections: query!(injections: "dtd"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            ..blank()
        },
        LanguageConfig {
            name: "dune".into(),
            grammar: Some(scheme_grammar()),
            file_types: files(&[], &["dune-project", "dune"]),
            queries: Queries {
                highlights: query!(highlights: "scheme", "dune"),
                ..Queries::default()
            },
            indent: spaces(1),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "dunstrc".into(),
            grammar: Some(Grammar::git(
                "dunstrc",
                "https://github.com/rotmh/tree-sitter-dunstrc",
                "9cb9d5cc51cf5e2a47bb2a0e2f2e519ff11c1431",
            )),
            file_types: files(&[], &["dunst/dunstrc"]),
            queries: Queries { highlights: query!(highlights: "dunstrc"), ..Queries::default() },
            comment_tokens: strings(&["#", ";"]),
            ..blank()
        },
    ]
}
