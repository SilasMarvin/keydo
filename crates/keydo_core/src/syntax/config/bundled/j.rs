use crate::syntax::EditorConfigOverride;
use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::javascript_grammar;
use crate::syntax::config::bundled::jinja2_grammar;
use crate::syntax::config::bundled::json_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::toml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "janet".into(),
            grammar: Some(Grammar::git(
                "janet-simple",
                "https://github.com/sogaiu/tree-sitter-janet-simple",
                "3c1bdcfff374138da03a1db25c75efce623910fe",
            )),
            file_types: extensions(&["cgen", "janet", "jdn"]),
            shebangs: strings(&["janet"]),
            injection_regex: Some("janet".into()),
            queries: Queries {
                highlights: query!(highlights: "janet"),
                injections: query!(injections: "janet"),
                indents: query!(indents: "janet"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "java".into(),
            grammar: Some(Grammar::git(
                "java",
                "https://github.com/tree-sitter/tree-sitter-java",
                "e10607b45ff745f5f876bfa3e94fbcc6b44bdc11",
            )),
            file_types: extensions(&["java", "jav", "pde"]),
            injection_regex: Some("java".into()),
            queries: Queries {
                highlights: query!(highlights: "java"),
                injections: query!(injections: "java"),
                locals: query!(locals: "java"),
                indents: query!(indents: "java"),
                textobjects: query!(textobjects: "java"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["jdtls"]),
            ..blank()
        },
        LanguageConfig {
            name: "javascript".into(),
            grammar: Some(javascript_grammar()),
            file_types: files(
                &["js", "mjs", "cjs", "rules", "es6", "pac", "gs"],
                &[".node_repl_history", "jakefile"],
            ),
            shebangs: strings(&["node"]),
            injection_regex: Some("(js|javascript)".into()),
            queries: Queries {
                highlights: query!(highlights: "ecma", "_javascript", "javascript"),
                injections: query!(injections: "ecma", "javascript"),
                locals: query!(locals: "_javascript", "ecma", "javascript"),
                indents: query!(indents: "ecma", "javascript"),
                textobjects: query!(textobjects: "ecma", "javascript"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["typescript-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "jinja".into(),
            grammar: Some(jinja2_grammar()),
            file_types: extensions(&["jinja", "jinja2", "j2"]),
            injection_regex: Some("jinja".into()),
            queries: Queries {
                highlights: query!(highlights: "jinja"),
                injections: query!(injections: "jinja"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("{#", "#}")]),
            ..blank()
        },
        LanguageConfig {
            name: "jjconfig".into(),
            grammar: Some(toml_grammar()),
            file_types: files(&[], &["jj/config.toml", "jj/**/*.toml", ".jj/repo/*.toml"]),
            injection_regex: Some("jjconfig".into()),
            queries: Queries {
                highlights: query!(highlights: "toml", "jjconfig"),
                injections: query!(injections: "jjconfig"),
                indents: query!(indents: "toml", "jjconfig"),
                textobjects: query!(textobjects: "toml", "jjconfig"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["taplo", "tombi"]),
            ..blank()
        },
        LanguageConfig {
            name: "jjdescription".into(),
            grammar: Some(Grammar::git(
                "jjdescription",
                "https://github.com/kareigu/tree-sitter-jjdescription",
                "1613b8c85b6ead48464d73668f39910dcbb41911",
            )),
            file_types: files(&[], &["*.jjdescription"]),
            queries: Queries {
                highlights: query!(highlights: "jjdescription"),
                injections: query!(injections: "jjdescription"),
                ..Queries::default()
            },
            editor: EditorConfigOverride {
                text_width: Some(72),
                ..EditorConfigOverride::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["JJ:"]),
            ..blank()
        },
        LanguageConfig {
            name: "jjrevset".into(),
            grammar: Some(Grammar::git(
                "jjrevset",
                "https://github.com/bryceberger/tree-sitter-jjrevset",
                "d9af23944b884ec528b505f41d81923bb3136a51",
            )),
            file_types: extensions(&["jjrevset"]),
            queries: Queries { highlights: query!(highlights: "jjrevset"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "jjtemplate".into(),
            grammar: Some(Grammar::git(
                "jjtemplate",
                "https://github.com/bryceberger/tree-sitter-jjtemplate",
                "4313eda8ac31c60e550e3ad5841b100a0a686715",
            )),
            file_types: extensions(&["jjtemplate"]),
            queries: Queries { highlights: query!(highlights: "jjtemplate"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "jq".into(),
            grammar: Some(Grammar::git(
                "jq",
                "https://github.com/flurie/tree-sitter-jq",
                "13990f530e8e6709b7978503da9bc8701d366791",
            )),
            file_types: extensions(&["jq"]),
            injection_regex: Some("jq".into()),
            queries: Queries {
                highlights: query!(highlights: "jq"),
                injections: query!(injections: "jq"),
                locals: query!(locals: "jq"),
                textobjects: query!(textobjects: "jq"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["jq-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "jsdoc".into(),
            grammar: Some(Grammar::git(
                "jsdoc",
                "https://github.com/tree-sitter/tree-sitter-jsdoc",
                "658d18dcdddb75c760363faa4963427a7c6b52db",
            )),
            file_types: extensions(&["jsdoc"]),
            injection_regex: Some("jsdoc".into()),
            queries: Queries {
                highlights: query!(highlights: "jsdoc"),
                injections: query!(injections: "jsdoc"),
                ..Queries::default()
            },
            indent: spaces(2),
            ..blank()
        },
        LanguageConfig {
            name: "json".into(),
            grammar: Some(json_grammar()),
            file_types: files(
                &[
                    "json",
                    "arb",
                    "ipynb",
                    "geojson",
                    "gltf",
                    "webmanifest",
                    "jsonl",
                    "avsc",
                    "ldtk",
                    "ldtkl",
                    "sublime-build",
                    "sublime-color-scheme",
                    "sublime-commands",
                    "sublime-completions",
                    "sublime-keymap",
                    "sublime-macro",
                    "sublime-menu",
                    "sublime-mousemap",
                    "sublime-project",
                    "sublime-settings",
                    "sublime-theme",
                    "sublime-workspace",
                    "code-workspace",
                    "tfstate",
                ],
                &[
                    "flake.lock",
                    ".babelrc",
                    ".bowerrc",
                    ".jscrc",
                    "*.js.map",
                    "*.ts.map",
                    "*.css.map",
                    ".jslintrc",
                    ".vuerc",
                    "composer.lock",
                    ".watchmanconfig",
                    ".swift-format",
                    ".pytest_cache/v/cache/*",
                    "devenv.lock",
                    "devbox.lock",
                    "manifest.lock",
                    "deno.lock",
                    "*.tfstate.backup",
                ],
            ),
            injection_regex: Some("json".into()),
            queries: Queries {
                highlights: query!(highlights: "json"),
                injections: query!(injections: "json"),
                indents: query!(indents: "json"),
                textobjects: query!(textobjects: "json"),
                ..Queries::default()
            },
            indent: spaces(2),
            language_servers: strings(&["vscode-json-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "json-ld".into(),
            grammar: Some(json_grammar()),
            file_types: extensions(&["jsonld"]),
            injection_regex: Some("json-ld".into()),
            queries: Queries {
                highlights: query!(highlights: "json", "json-ld"),
                injections: query!(injections: "json", "json-ld"),
                indents: query!(indents: "json", "json-ld"),
                textobjects: query!(textobjects: "json", "json-ld"),
                ..Queries::default()
            },
            indent: spaces(2),
            language_servers: strings(&["vscode-json-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "json5".into(),
            grammar: Some(Grammar::git(
                "json5",
                "https://github.com/Joakker/tree-sitter-json5",
                "248b8564567087d7866be76569b182f6dd7e14e9",
            )),
            file_types: extensions(&["json5"]),
            injection_regex: Some("json5".into()),
            queries: Queries {
                highlights: query!(highlights: "json5"),
                injections: query!(injections: "json5"),
                indents: query!(indents: "json5"),
                textobjects: query!(textobjects: "json5"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "jsonc".into(),
            grammar: Some(json_grammar()),
            file_types: files(
                &["jsonc"],
                &[
                    "{t,j}sconfig.json",
                    "bun.lock",
                    ".devcontainer.json",
                    "devcontainer.json",
                    ".vscode/*.json",
                ],
            ),
            injection_regex: Some("jsonc".into()),
            queries: Queries {
                highlights: query!(highlights: "json", "jsonc"),
                injections: query!(injections: "json", "jsonc"),
                indents: query!(indents: "json", "jsonc"),
                textobjects: query!(textobjects: "json", "jsonc"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["vscode-json-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "jsonnet".into(),
            grammar: Some(Grammar::git(
                "jsonnet",
                "https://github.com/sourcegraph/tree-sitter-jsonnet",
                "ddd075f1939aed8147b7aa67f042eda3fce22790",
            )),
            file_types: extensions(&["libsonnet", "jsonnet"]),
            queries: Queries {
                highlights: query!(highlights: "jsonnet"),
                injections: query!(injections: "jsonnet"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["jsonnet-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "jsx".into(),
            grammar: Some(javascript_grammar()),
            file_types: extensions(&["jsx"]),
            injection_regex: Some("jsx".into()),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_id: Some("javascriptreact".into()),
            queries: Queries {
                highlights: query!(highlights: "ecma", "_javascript", "_jsx", "jsx"),
                injections: query!(injections: "ecma", "jsx"),
                locals: query!(locals: "_javascript", "ecma", "jsx"),
                indents: query!(indents: "_jsx", "ecma", "jsx"),
                textobjects: query!(textobjects: "_jsx", "ecma", "jsx"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["typescript-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "julia".into(),
            grammar: Some(Grammar::git(
                "julia",
                "https://github.com/tree-sitter/tree-sitter-julia",
                "e0f9dcd180fdcfcfa8d79a3531e11d99e79321d3",
            )),
            file_types: extensions(&["jl"]),
            shebangs: strings(&["julia"]),
            injection_regex: Some("julia".into()),
            queries: Queries {
                highlights: query!(highlights: "julia"),
                injections: query!(injections: "julia"),
                locals: query!(locals: "julia"),
                indents: query!(indents: "julia"),
                textobjects: query!(textobjects: "julia"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            block_comment_tokens: blocks(&[("#=", "=#")]),
            language_servers: strings(&["julia"]),
            ..blank()
        },
        LanguageConfig {
            name: "just".into(),
            grammar: Some(Grammar::git(
                "just",
                "https://github.com/poliorcetics/tree-sitter-just",
                "00859eebfb774d371af174ea1e582d46e697b469",
            )),
            file_types: files(&["just"], &["justfile", "Justfile", ".justfile", ".Justfile"]),
            injection_regex: Some("just".into()),
            queries: Queries {
                highlights: query!(highlights: "just"),
                injections: query!(injections: "just"),
                locals: query!(locals: "just"),
                indents: query!(indents: "just"),
                textobjects: query!(textobjects: "just"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["just-lsp"]),
            ..blank()
        },
    ]
}
