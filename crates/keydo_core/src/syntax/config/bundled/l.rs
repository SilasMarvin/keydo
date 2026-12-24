use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::lean;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;
use crate::syntax::config::bundled::yaml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "latex".into(),
            grammar: Some(Grammar::git(
                "latex",
                "https://github.com/latex-lsp/tree-sitter-latex",
                "8c75e93cd08ccb7ce1ccab22c1fbd6360e3bcea6",
            )),
            file_types: extensions(&["tex", "dtx", "ins", "sty", "cls", "Rd", "bbx", "cbx"]),
            injection_regex: Some("tex".into()),
            queries: Queries {
                highlights: query!(highlights: "latex"),
                injections: query!(injections: "latex"),
                indents: query!(indents: "latex"),
                textobjects: query!(textobjects: "latex"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["%"]),
            language_servers: strings(&["texlab"]),
            ..blank()
        },
        LanguageConfig {
            name: "ld".into(),
            grammar: Some(Grammar::git(
                "ld",
                "https://github.com/mtoohey31/tree-sitter-ld",
                "0e9695ae0ede47b8744a8e2ad44d4d40c5d4e4c9",
            )),
            file_types: extensions(&["ld"]),
            injection_regex: Some("ld".into()),
            queries: Queries {
                highlights: query!(highlights: "ld"),
                injections: query!(injections: "ld"),
                indents: query!(indents: "ld"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "ldif".into(),
            grammar: Some(Grammar::git(
                "ldif",
                "https://github.com/kepet19/tree-sitter-ldif",
                "0a917207f65ba3e3acfa9cda16142ee39c4c1aaa",
            )),
            file_types: extensions(&["ldif"]),
            injection_regex: Some("ldif".into()),
            queries: Queries { highlights: query!(highlights: "ldif"), ..Queries::default() },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        lean(),
        LanguageConfig {
            name: "ledger".into(),
            grammar: Some(Grammar::git(
                "ledger",
                "https://github.com/cbarrete/tree-sitter-ledger",
                "1f864fb2bf6a87fe1b48545cc6adc6d23090adf7",
            )),
            file_types: extensions(&["ldg", "ledger", "journal"]),
            injection_regex: Some("ledger".into()),
            queries: Queries {
                highlights: query!(highlights: "ledger"),
                injections: query!(injections: "ledger"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "less".into(),
            grammar: Some(Grammar::git(
                "less",
                "https://github.com/jimliang/tree-sitter-less",
                "e5ae6245f841b5778c79ac93b28fa4f56b679c5d",
            )),
            file_types: extensions(&["less"]),
            injection_regex: Some("less".into()),
            queries: Queries {
                highlights: query!(highlights: "less"),
                injections: query!(injections: "less"),
                indents: query!(indents: "less"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["vscode-css-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "llvm".into(),
            grammar: Some(Grammar::git(
                "llvm",
                "https://github.com/benwilliamgraham/tree-sitter-llvm",
                "c14cb839003348692158b845db9edda201374548",
            )),
            file_types: extensions(&["ll"]),
            injection_regex: Some("llvm".into()),
            queries: Queries {
                highlights: query!(highlights: "llvm"),
                injections: query!(injections: "llvm"),
                locals: query!(locals: "llvm"),
                indents: query!(indents: "llvm"),
                textobjects: query!(textobjects: "llvm"),
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "llvm-mir".into(),
            grammar: Some(Grammar::git(
                "llvm-mir",
                "https://github.com/Flakebi/tree-sitter-llvm-mir",
                "d166ff8c5950f80b0a476956e7a0ad2f27c12505",
            )),
            injection_regex: Some("mir".into()),
            queries: Queries {
                highlights: query!(highlights: "llvm-mir"),
                injections: query!(injections: "llvm-mir"),
                indents: query!(indents: "llvm-mir"),
                textobjects: query!(textobjects: "llvm-mir"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "llvm-mir-yaml".into(),
            grammar: Some(yaml_grammar()),
            file_types: extensions(&["mir"]),
            queries: Queries {
                highlights: query!(highlights: "yaml", "llvm-mir-yaml"),
                injections: query!(injections: "yaml", "llvm-mir-yaml"),
                indents: query!(indents: "llvm-mir-yaml"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "log".into(),
            grammar: Some(Grammar::git(
                "log",
                "https://github.com/Tudyx/tree-sitter-log",
                "62cfe307e942af3417171243b599cc7deac5eab9",
            )),
            file_types: extensions(&["log"]),
            queries: Queries { highlights: query!(highlights: "log"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "lpf".into(),
            grammar: Some(Grammar::git(
                "lpf",
                "https://gitlab.com/TheZoq2/tree-sitter-lpf",
                "db7372e60c722ca7f12ab359e57e6bf7611ab126",
            )),
            file_types: extensions(&["lpf"]),
            queries: Queries { highlights: query!(highlights: "lpf"), ..Queries::default() },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "lua".into(),
            grammar: Some(Grammar::git(
                "lua",
                "https://github.com/tree-sitter-grammars/tree-sitter-lua",
                "10fe0054734eec83049514ea2e718b2a56acd0c9",
            )),
            file_types: extensions(&["lua", "rockspec"]),
            shebangs: strings(&["lua", "luajit"]),
            injection_regex: Some("lua".into()),
            queries: Queries {
                highlights: query!(highlights: "lua"),
                injections: query!(injections: "lua"),
                locals: query!(locals: "lua"),
                indents: query!(indents: "lua"),
                textobjects: query!(textobjects: "lua"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["--", "---"]),
            block_comment_tokens: blocks(&[("--[[", "--]]"), ("--[[", "]]")]),
            language_servers: strings(&["lua-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "lua-format-string".into(),
            grammar: Some(Grammar::git(
                "lua-format-string",
                "https://codeberg.org/kpbaks/tree-sitter-lua-format-string",
                "b667c8cab109df307e1b4d56b0b43f5c4a353533",
            )),
            injection_regex: Some("lua-format-string".into()),
            queries: Queries {
                highlights: query!(highlights: "lua-format-string"),
                ..Queries::default()
            },
            ..blank()
        },
        LanguageConfig {
            name: "luap".into(),
            grammar: Some(Grammar::git(
                "luap",
                "https://github.com/tree-sitter-grammars/tree-sitter-luap",
                "c134aaec6acf4fa95fe4aa0dc9aba3eacdbbe55a",
            )),
            injection_regex: Some("luap".into()),
            queries: Queries { highlights: query!(highlights: "luap"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "luau".into(),
            grammar: Some(Grammar::git(
                "luau",
                "https://github.com/polychromatist/tree-sitter-luau",
                "ec187cafba510cddac265329ca7831ec6f3b9955",
            )),
            file_types: extensions(&["luau"]),
            injection_regex: Some("^luau$".into()),
            queries: Queries {
                highlights: query!(highlights: "luau"),
                injections: query!(injections: "luau"),
                locals: query!(locals: "luau"),
                indents: query!(indents: "luau"),
                textobjects: query!(textobjects: "luau"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["--", "---"]),
            block_comment_tokens: blocks(&[("--[[", "]]"), ("--[=[", "]=]"), ("--[==[", "]==]")]),
            language_servers: strings(&["luau"]),
            ..blank()
        },
    ]
}
