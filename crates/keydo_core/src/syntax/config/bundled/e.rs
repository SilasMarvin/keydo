use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::bash_grammar;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::embedded_template_grammar;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "earthfile".into(),
            grammar: Some(Grammar::git(
                "earthfile",
                "https://github.com/glehmann/tree-sitter-earthfile",
                "dbfb970a59cd87b628d087eb8e3fbe19c8e20601",
            )),
            file_types: files(&[], &["Earthfile"]),
            injection_regex: Some("earthfile".into()),
            queries: Queries {
                highlights: query!(highlights: "earthfile"),
                injections: query!(injections: "earthfile"),
                indents: query!(indents: "earthfile"),
                textobjects: query!(textobjects: "earthfile"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["earthlyls"]),
            ..blank()
        },
        LanguageConfig {
            name: "ebnf".into(),
            grammar: Some(
                Grammar::git(
                    "ebnf",
                    "https://github.com/RubixDev/ebnf",
                    "8e635b0b723c620774dfb8abf382a7f531894b40",
                )
                .subpath("crates/tree-sitter-ebnf"),
            ),
            file_types: extensions(&["ebnf"]),
            injection_regex: Some("ebnf".into()),
            queries: Queries { highlights: query!(highlights: "ebnf"), ..Queries::default() },
            indent: spaces(4),
            block_comment_tokens: blocks(&[("(*", "*)")]),
            language_servers: strings(&["ebnfer"]),
            ..blank()
        },
        LanguageConfig {
            name: "edoc".into(),
            grammar: Some(Grammar::git(
                "edoc",
                "https://github.com/the-mikedavis/tree-sitter-edoc",
                "74774af7b45dd9cefbf9510328fc6ff2374afc50",
            )),
            file_types: files(&["edoc"], &["*.edoc.in"]),
            injection_regex: Some("edoc".into()),
            queries: Queries {
                highlights: query!(highlights: "edoc"),
                injections: query!(injections: "edoc"),
                ..Queries::default()
            },
            indent: spaces(4),
            ..blank()
        },
        LanguageConfig {
            name: "eex".into(),
            grammar: Some(Grammar::git(
                "eex",
                "https://github.com/connorlay/tree-sitter-eex",
                "f742f2fe327463335e8671a87c0b9b396905d1d1",
            )),
            file_types: extensions(&["eex"]),
            injection_regex: Some("eex".into()),
            queries: Queries {
                highlights: query!(highlights: "eex"),
                injections: query!(injections: "eex"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            ..blank()
        },
        LanguageConfig {
            name: "eiffel".into(),
            grammar: Some(Grammar::git(
                "eiffel",
                "https://github.com/imustafin/tree-sitter-eiffel",
                "d934fb44f1d22bb76be6b56a7b2425ab3b1daf8b",
            )),
            file_types: extensions(&["e"]),
            queries: Queries {
                highlights: query!(highlights: "eiffel"),
                indents: query!(indents: "eiffel"),
                textobjects: query!(textobjects: "eiffel"),
                ..Queries::default()
            },
            comment_tokens: strings(&["--"]),
            language_servers: strings(&["eiffel-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "ejs".into(),
            grammar: Some(embedded_template_grammar()),
            file_types: extensions(&["ejs"]),
            injection_regex: Some("ejs".into()),
            queries: Queries {
                highlights: query!(highlights: "ejs"),
                injections: query!(injections: "ejs"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            ..blank()
        },
        LanguageConfig {
            name: "elisp".into(),
            grammar: Some(Grammar::git(
                "elisp",
                "https://github.com/Wilfred/tree-sitter-elisp",
                "29b4e49275f4a947ce17c8533bc20a1f97768c70",
            )),
            file_types: extensions(&["el"]),
            queries: Queries {
                highlights: query!(highlights: "elisp"),
                locals: query!(locals: "elisp"),
                ..Queries::default()
            },
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "elixir".into(),
            grammar: Some(Grammar::git(
                "elixir",
                "https://github.com/elixir-lang/tree-sitter-elixir",
                "7937d3b4d65fa574163cfa59394515d3c1cf16f4",
            )),
            file_types: files(&["ex", "exs"], &["mix.lock"]),
            shebangs: strings(&["elixir"]),
            injection_regex: Some("(elixir|ex)".into()),
            queries: Queries {
                highlights: query!(highlights: "elixir"),
                injections: query!(injections: "elixir"),
                locals: query!(locals: "elixir"),
                indents: query!(indents: "elixir"),
                textobjects: query!(textobjects: "elixir"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["elixir-ls", "expert"]),
            ..blank()
        },
        LanguageConfig {
            name: "elm".into(),
            grammar: Some(Grammar::git(
                "elm",
                "https://github.com/elm-tooling/tree-sitter-elm",
                "6d9511c28181db66daee4e883f811f6251220943",
            )),
            file_types: extensions(&["elm"]),
            injection_regex: Some("elm".into()),
            queries: Queries {
                highlights: query!(highlights: "elm"),
                injections: query!(injections: "elm"),
                locals: query!(locals: "elm"),
                textobjects: query!(textobjects: "elm"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("{-", "-}")]),
            language_servers: strings(&["elm-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "elvish".into(),
            grammar: Some(Grammar::git(
                "elvish",
                "https://github.com/ckafi/tree-sitter-elvish",
                "e50787cadd3bc54f6d9c0704493a79078bb8a4e5",
            )),
            file_types: extensions(&["elv"]),
            shebangs: strings(&["elvish"]),
            queries: Queries {
                highlights: query!(highlights: "elvish"),
                injections: query!(injections: "elvish"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["elvish"]),
            ..blank()
        },
        LanguageConfig {
            name: "embedded-perl".into(),
            grammar: Some(Grammar::git(
                "embedded-perl",
                "https://github.com/jobindex-open/tree-sitter-embedded-perl",
                "5557a53f1f59a67cbd54c25bacd0c56d43158818",
            )),
            file_types: files(&["ep"], &["*.html.ep"]),
            injection_regex: Some("embedded-perl".into()),
            queries: Queries {
                highlights: query!(highlights: "embedded-perl"),
                injections: query!(injections: "embedded-perl"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["%#"]),
            ..blank()
        },
        LanguageConfig {
            name: "env".into(),
            grammar: Some(bash_grammar()),
            file_types: files(
                &[],
                &[
                    ".env",
                    ".env.*",
                    ".envrc",
                    ".envrc.*",
                    "_environment",
                    "_environment-*",
                    "_environment.local",
                    "_environment.required",
                    ".bazeliskrc",
                    ".gitlab-ci-local-env",
                ],
            ),
            injection_regex: Some("env".into()),
            queries: Queries {
                highlights: query!(highlights: "bash", "env"),
                textobjects: query!(textobjects: "env"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "erb".into(),
            grammar: Some(embedded_template_grammar()),
            file_types: extensions(&["erb"]),
            injection_regex: Some("erb".into()),
            queries: Queries {
                highlights: query!(highlights: "ejs", "erb"),
                injections: query!(injections: "erb"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            ..blank()
        },
        LanguageConfig {
            name: "erlang".into(),
            grammar: Some(Grammar::git(
                "erlang",
                "https://github.com/the-mikedavis/tree-sitter-erlang",
                "d85b18e76962d6a3ba131bc5b514d77558e82762",
            )),
            file_types: files(&["erl", "hrl", "app"], &["rebar.config", "rebar.lock", "*.app.src"]),
            shebangs: strings(&["escript"]),
            injection_regex: Some("erl(ang)?".into()),
            queries: Queries {
                highlights: query!(highlights: "erlang"),
                injections: query!(injections: "erlang"),
                locals: query!(locals: "erlang"),
                indents: query!(indents: "erlang"),
                textobjects: query!(textobjects: "erlang"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["%%"]),
            language_servers: strings(&["erlang-ls", "elp"]),
            ..blank()
        },
        LanguageConfig {
            name: "esdl".into(),
            grammar: Some(Grammar::git(
                "esdl",
                "https://github.com/hongquan/tree-sitter-esdl",
                "c824fe2bbbed6b29e50c694420aa2b377782f80a",
            )),
            file_types: extensions(&["gel", "esdl"]),
            injection_regex: Some("esdl".into()),
            queries: Queries { highlights: query!(highlights: "esdl"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
    ]
}
