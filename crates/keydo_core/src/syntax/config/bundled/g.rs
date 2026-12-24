use crate::syntax::EditorConfigOverride;
use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::gitcommit_grammar;
use crate::syntax::config::bundled::gotmpl_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;
use crate::syntax::config::bundled::toml_grammar;
use crate::syntax::config::bundled::yaml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "gas".into(),
            grammar: Some(Grammar::git(
                "gas",
                "https://github.com/sirius94/tree-sitter-gas",
                "5d6c0a0b4d7b6f35913906ba922fe38064a9bede",
            )),
            file_types: extensions(&["s"]),
            injection_regex: Some("gas".into()),
            queries: Queries {
                highlights: query!(highlights: "gas"),
                injections: query!(injections: "gas"),
                textobjects: query!(textobjects: "gas"),
                ..Queries::default()
            },
            indent: spaces(8),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["asm-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "gdscript".into(),
            grammar: Some(Grammar::git(
                "gdscript",
                "https://github.com/PrestonKnopp/tree-sitter-gdscript",
                "1f1e782fe2600f50ae57b53876505b8282388d77",
            )),
            file_types: extensions(&["gd"]),
            injection_regex: Some("gdscript".into()),
            queries: Queries {
                highlights: query!(highlights: "gdscript"),
                injections: query!(injections: "gdscript"),
                indents: query!(indents: "gdscript"),
                textobjects: query!(textobjects: "gdscript"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["#", "##"]),
            language_servers: strings(&["godot"]),
            ..blank()
        },
        LanguageConfig {
            name: "gemini".into(),
            grammar: Some(Grammar::git(
                "gemini",
                "https://git.sr.ht/~nbsp/tree-sitter-gemini",
                "3cc5e4bdf572d5df4277fc2e54d6299bd59a54b3",
            )),
            file_types: extensions(&["gmi"]),
            queries: Queries { highlights: query!(highlights: "gemini"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "gherkin".into(),
            grammar: Some(Grammar::git(
                "gherkin",
                "https://github.com/SamyAB/tree-sitter-gherkin",
                "43873ee8de16476635b48d52c46f5b6407cb5c09",
            )),
            file_types: extensions(&["feature"]),
            queries: Queries { highlights: query!(highlights: "gherkin"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "ghostty".into(),
            grammar: Some(Grammar::git(
                "ghostty",
                "https://github.com/bezhermoso/tree-sitter-ghostty",
                "4a0fd2ae492c6bbfd13a134067ee4258f0e0f189",
            )),
            file_types: files(&["ghostty"], &["ghostty/config"]),
            queries: Queries {
                highlights: query!(highlights: "ghostty"),
                injections: query!(injections: "ghostty"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["ghostty-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "git-attributes".into(),
            grammar: Some(Grammar::git(
                "gitattributes",
                "https://github.com/mtoohey31/tree-sitter-gitattributes",
                "3dd50808e3096f93dccd5e9dc7dc3dba2eb12dc4",
            )),
            file_types: files(&[], &[".gitattributes", ".config/git/attributes"]),
            injection_regex: Some("git-attributes".into()),
            queries: Queries {
                highlights: query!(highlights: "git-ignore", "git-attributes"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "git-cliff-config".into(),
            grammar: Some(toml_grammar()),
            file_types: files(&[], &["cliff.toml"]),
            injection_regex: Some("git-cliff(-config)".into()),
            queries: Queries {
                highlights: query!(highlights: "toml", "git-cliff-config"),
                injections: query!(injections: "git-cliff-config"),
                textobjects: query!(textobjects: "toml", "git-cliff-config"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["taplo", "tombi"]),
            ..blank()
        },
        LanguageConfig {
            name: "git-commit".into(),
            grammar: Some(gitcommit_grammar()),
            file_types: files(&[], &["COMMIT_EDITMSG", "MERGE_MSG", "TAG_EDITMSG"]),
            queries: Queries {
                highlights: query!(highlights: "git-commit"),
                injections: query!(injections: "git-commit"),
                textobjects: query!(textobjects: "git-commit"),
                ..Queries::default()
            },
            editor: EditorConfigOverride {
                text_width: Some(72),
                ..EditorConfigOverride::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["commit-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "git-config".into(),
            grammar: Some(Grammar::git(
                "git-config",
                "https://github.com/the-mikedavis/tree-sitter-git-config",
                "0fbc9f99d5a28865f9de8427fb0672d66f9d83a5",
            )),
            file_types: files(
                &["gitconfig"],
                &[
                    ".gitmodules",
                    "gitconfig",
                    ".gitconfig",
                    ".git/config",
                    ".config/git/config",
                    ".git/modules/*/config",
                    "config.worktree",
                    ".lfsconfig",
                ],
            ),
            injection_regex: Some("git-config".into()),
            queries: Queries {
                highlights: query!(highlights: "git-config"),
                injections: query!(injections: "git-config"),
                textobjects: query!(textobjects: "git-config"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "git-ignore".into(),
            grammar: Some(Grammar::git(
                "gitignore",
                "https://github.com/shunsambongi/tree-sitter-gitignore",
                "f4685bf11ac466dd278449bcfe5fd014e94aa504",
            )),
            file_types: files(
                &[],
                &[
                    ".gitignore_global",
                    "git/ignore",
                    ".git/info/exclude",
                    ".ignore",
                    "CODEOWNERS",
                    ".config/helix/ignore",
                    ".helix/ignore",
                    ".*ignore",
                    ".git-blame-ignore-revs",
                ],
            ),
            injection_regex: Some("git-ignore".into()),
            queries: Queries {
                highlights: query!(highlights: "git-ignore"),
                injections: query!(injections: "git-ignore"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "git-notes".into(),
            grammar: Some(gitcommit_grammar()),
            file_types: files(&[], &["NOTES_EDITMSG", "EDIT_DESCRIPTION"]),
            queries: Queries { highlights: query!(highlights: "git-notes"), ..Queries::default() },
            editor: EditorConfigOverride {
                text_width: Some(72),
                ..EditorConfigOverride::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "git-rebase".into(),
            grammar: Some(Grammar::git(
                "git-rebase",
                "https://github.com/the-mikedavis/tree-sitter-git-rebase",
                "32686d6b72980b36f876ae2d07719c9c3ed154e2",
            )),
            file_types: files(&[], &["git-rebase-todo"]),
            injection_regex: Some("git-rebase".into()),
            queries: Queries {
                highlights: query!(highlights: "git-rebase"),
                injections: query!(injections: "git-rebase"),
                ..Queries::default()
            },
            indent: tabs(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "github-action".into(),
            grammar: Some(yaml_grammar()),
            file_types: files(&[], &[".github/workflows/*.yaml", ".github/workflows/*.yml"]),
            queries: Queries {
                highlights: query!(highlights: "yaml", "github-action"),
                injections: query!(injections: "yaml", "github-action"),
                indents: query!(indents: "yaml", "github-action"),
                textobjects: query!(textobjects: "yaml", "github-action"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&[
                "actions-language-server",
                "yaml-language-server",
                "zizmor",
            ]),
            ..blank()
        },
        LanguageConfig {
            name: "gitlab-ci".into(),
            grammar: Some(yaml_grammar()),
            file_types: files(&[], &[".gitlab-ci.yml"]),
            injection_regex: Some("^gitlab-ci$".into()),
            queries: Queries {
                highlights: query!(highlights: "gitlab-ci"),
                injections: query!(injections: "gitlab-ci"),
                indents: query!(indents: "yaml", "gitlab-ci"),
                textobjects: query!(textobjects: "yaml", "gitlab-ci"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["yaml-language-server", "gitlab-ci-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "gjs".into(),
            grammar: Some(Grammar::git(
                "glimmer-javascript",
                "https://github.com/ember-tooling/tree-sitter-glimmer-javascript",
                "d9cf7a2f1dad3c6b660148eaf77e955d418fdb8b",
            )),
            file_types: extensions(&["gjs"]),
            queries: Queries {
                highlights: query!(highlights: "ecma", "_javascript", "_gjs", "gjs"),
                injections: query!(injections: "_gjs", "ecma", "gjs"),
                locals: query!(locals: "_javascript", "ecma", "gjs"),
                indents: query!(indents: "ecma", "gjs"),
                textobjects: query!(textobjects: "ecma", "gjs"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["vscode-eslint-language-server", "ember-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "gleam".into(),
            grammar: Some(Grammar::git(
                "gleam",
                "https://github.com/gleam-lang/tree-sitter-gleam",
                "c610c282ef73f830d80c1f0999dce8e83f024ef5",
            )),
            file_types: extensions(&["gleam"]),
            injection_regex: Some("gleam".into()),
            queries: Queries {
                highlights: query!(highlights: "gleam"),
                injections: query!(injections: "gleam"),
                locals: query!(locals: "gleam"),
                textobjects: query!(textobjects: "gleam"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//", "///", "////"]),
            language_servers: strings(&["gleam"]),
            ..blank()
        },
        LanguageConfig {
            name: "glimmer".into(),
            grammar: Some(Grammar::git(
                "glimmer",
                "https://github.com/ember-tooling/tree-sitter-glimmer",
                "88af85568bde3b91acb5d4c352ed094d0c1f9d84",
            )),
            file_types: files(&[], &["{app,addon}/{components,templates}/*.hbs"]),
            injection_regex: Some("hbs".into()),
            queries: Queries {
                highlights: query!(highlights: "glimmer"),
                injections: query!(injections: "glimmer"),
                ..Queries::default()
            },
            block_comment_tokens: blocks(&[("{{!", "}}")]),
            language_servers: strings(&["ember-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "glsl".into(),
            grammar: Some(Grammar::git(
                "glsl",
                "https://github.com/theHamsta/tree-sitter-glsl",
                "24a6c8ef698e4480fecf8340d771fbcb5de8fbb4",
            )),
            file_types: extensions(&["glsl", "vert", "tesc", "tese", "geom", "frag", "comp"]),
            injection_regex: Some("glsl".into()),
            queries: Queries {
                highlights: query!(highlights: "c", "glsl"),
                injections: query!(injections: "c", "glsl"),
                locals: query!(locals: "c", "glsl"),
                indents: query!(indents: "c", "glsl"),
                textobjects: query!(textobjects: "c", "glsl"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["glsl_analyzer", "glsld"]),
            ..blank()
        },
        LanguageConfig {
            name: "gn".into(),
            grammar: Some(Grammar::git(
                "gn",
                "https://github.com/willcassella/tree-sitter-gn",
                "fbaa7b3d52b958e3ac06e15416e1785138bde063",
            )),
            file_types: extensions(&["gn", "gni"]),
            injection_regex: Some("gn".into()),
            queries: Queries {
                highlights: query!(highlights: "gn"),
                injections: query!(injections: "gn"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "gnuplot".into(),
            grammar: Some(Grammar::git(
                "gnuplot",
                "https://codeberg.org/maribu/tree-sitter-gnuplot",
                "21a3a3929facb964b3592daeb69119294ff84cf2",
            )),
            file_types: extensions(&["gnuplot", "plot", "plt"]),
            injection_regex: Some("gnuplot".into()),
            queries: Queries { highlights: query!(highlights: "gnuplot"), ..Queries::default() },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "go".into(),
            grammar: Some(Grammar::git(
                "go",
                "https://github.com/tree-sitter/tree-sitter-go",
                "2346a3ab1bb3857b48b29d779a1ef9799a248cd7",
            )),
            file_types: extensions(&["go"]),
            injection_regex: Some("go".into()),
            queries: Queries {
                highlights: query!(highlights: "go"),
                injections: query!(injections: "go"),
                locals: query!(locals: "go"),
                indents: query!(indents: "go"),
                textobjects: query!(textobjects: "go"),
            },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["gopls", "golangci-lint-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "go-format-string".into(),
            grammar: Some(Grammar::git(
                "go-format-string",
                "https://codeberg.org/kpbaks/tree-sitter-go-format-string",
                "06587ea641155db638f46a32c959d68796cd36bb",
            )),
            injection_regex: Some("go-format-string".into()),
            queries: Queries {
                highlights: query!(highlights: "go-format-string"),
                ..Queries::default()
            },
            ..blank()
        },
        LanguageConfig {
            name: "godot-resource".into(),
            grammar: Some(Grammar::git(
                "godot-resource",
                "https://github.com/PrestonKnopp/tree-sitter-godot-resource",
                "2ffb90de47417018651fc3b970e5f6b67214dc9d",
            )),
            file_types: extensions(&["tscn", "tres", "godot", "gdextension"]),
            injection_regex: Some("godot".into()),
            queries: Queries {
                highlights: query!(highlights: "godot-resource"),
                injections: query!(injections: "godot-resource"),
                textobjects: query!(textobjects: "godot-resource"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "gomod".into(),
            grammar: Some(Grammar::git(
                "gomod",
                "https://github.com/camdencheek/tree-sitter-go-mod",
                "6efb59652d30e0e9cd5f3b3a669afd6f1a926d3c",
            )),
            file_types: files(&[], &["go.mod"]),
            injection_regex: Some("gomod".into()),
            queries: Queries {
                highlights: query!(highlights: "gomod"),
                injections: query!(injections: "gomod"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["gopls"]),
            ..blank()
        },
        LanguageConfig {
            name: "gotmpl".into(),
            grammar: Some(gotmpl_grammar()),
            file_types: extensions(&["gotmpl"]),
            injection_regex: Some("gotmpl".into()),
            queries: Queries {
                highlights: query!(highlights: "gotmpl"),
                injections: query!(injections: "gotmpl"),
                locals: query!(locals: "gotmpl"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["gopls"]),
            ..blank()
        },
        LanguageConfig {
            name: "gowork".into(),
            grammar: Some(Grammar::git(
                "gowork",
                "https://github.com/omertuc/tree-sitter-go-work",
                "6dd9dd79fb51e9f2abc829d5e97b15015b6a8ae2",
            )),
            file_types: files(&[], &["go.work"]),
            injection_regex: Some("gowork".into()),
            queries: Queries {
                highlights: query!(highlights: "gowork"),
                injections: query!(injections: "gowork"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["gopls"]),
            ..blank()
        },
        LanguageConfig {
            name: "gpr".into(),
            grammar: Some(Grammar::git(
                "gpr",
                "https://github.com/brownts/tree-sitter-gpr",
                "cea857d3c18d1385d1f5b66cd09ea1e44173945c",
            )),
            file_types: extensions(&["gpr"]),
            injection_regex: Some("gpr".into()),
            queries: Queries { highlights: query!(highlights: "gpr"), ..Queries::default() },
            indent: spaces(3),
            comment_tokens: strings(&["--"]),
            language_servers: strings(&["ada-gpr-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "graphql".into(),
            grammar: Some(Grammar::git(
                "graphql",
                "https://github.com/bkegley/tree-sitter-graphql",
                "5e66e961eee421786bdda8495ed1db045e06b5fe",
            )),
            file_types: extensions(&["gql", "graphql", "graphqls"]),
            injection_regex: Some("graphql".into()),
            queries: Queries {
                highlights: query!(highlights: "graphql"),
                injections: query!(injections: "graphql"),
                textobjects: query!(textobjects: "graphql"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            block_comment_tokens: blocks(&[("\"\"\"", "\"\"\"")]),
            language_servers: strings(&["graphql-language-service"]),
            ..blank()
        },
        LanguageConfig {
            name: "gren".into(),
            grammar: Some(Grammar::git(
                "gren",
                "https://github.com/MaeBrooks/tree-sitter-gren",
                "76554f4f2339f5a24eed19c58f2079b51c694152",
            )),
            file_types: extensions(&["gren"]),
            injection_regex: Some("gren".into()),
            queries: Queries {
                highlights: query!(highlights: "gren"),
                locals: query!(locals: "gren"),
                textobjects: query!(textobjects: "gren"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("{-", "-}")]),
            ..blank()
        },
        LanguageConfig {
            name: "groovy".into(),
            grammar: Some(Grammar::git(
                "groovy",
                "https://github.com/murtaza64/tree-sitter-groovy",
                "235009aad0f580211fc12014bb0846c3910130c1",
            )),
            file_types: files(
                &["gradle", "groovy", "jenkinsfile"],
                &["Jenkinsfile", "Jenkinsfile.*"],
            ),
            shebangs: strings(&["groovy"]),
            queries: Queries {
                highlights: query!(highlights: "groovy"),
                injections: query!(injections: "groovy"),
                locals: query!(locals: "groovy"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "gts".into(),
            grammar: Some(Grammar::git(
                "glimmer-typescript",
                "https://github.com/ember-tooling/tree-sitter-glimmer-typescript",
                "12d98944c1d5077b957cbdb90d663a7c4d50118c",
            )),
            file_types: extensions(&["gts"]),
            queries: Queries {
                highlights: query!(highlights: "ecma", "_typescript", "_gjs", "gts"),
                injections: query!(injections: "_gjs", "ecma", "gts"),
                locals: query!(locals: "_typescript", "ecma", "gts"),
                indents: query!(indents: "_typescript", "ecma", "gts"),
                textobjects: query!(textobjects: "_typescript", "ecma", "gts"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["vscode-eslint-language-server", "ember-language-server"]),
            ..blank()
        },
    ]
}
