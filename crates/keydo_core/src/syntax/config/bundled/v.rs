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
use crate::syntax::config::bundled::tabs;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "v".into(),
            grammar: Some(
                Grammar::git(
                    "v",
                    "https://github.com/vlang/v-analyzer",
                    "59a8889d84a293d7c0366d14c8dbb0eec24fe889",
                )
                .subpath("tree_sitter_v"),
            ),
            file_types: extensions(&["vv", "vsh"]),
            shebangs: strings(&["v run"]),
            queries: Queries {
                highlights: query!(highlights: "v"),
                injections: query!(injections: "v"),
                indents: query!(indents: "v"),
                textobjects: query!(textobjects: "v"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["vlang-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "vala".into(),
            grammar: Some(Grammar::git(
                "vala",
                "https://github.com/vala-lang/tree-sitter-vala",
                "97e6db3c8c73b15a9541a458d8e797a07f588ef4",
            )),
            file_types: extensions(&["vala", "vapi"]),
            injection_regex: Some("vala".into()),
            queries: Queries {
                highlights: query!(highlights: "vala"),
                injections: query!(injections: "vala"),
                locals: query!(locals: "vala"),
                textobjects: query!(textobjects: "vala"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["vala-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "varlink".into(),
            grammar: Some(Grammar::git(
                "varlink",
                "https://github.com/bachorp/tree-sitter-varlink",
                "a80ecffda60b28612cbda652e38d97c1d8b90568",
            )),
            file_types: extensions(&["varlink"]),
            injection_regex: Some("varlink".into()),
            queries: Queries { highlights: query!(highlights: "varlink"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["varlink-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "vento".into(),
            grammar: Some(Grammar::git(
                "vento",
                "https://github.com/ventojs/tree-sitter-vento",
                "3b32474bc29584ea214e4e84b47102408263fe0e",
            )),
            file_types: extensions(&["vto"]),
            queries: Queries {
                highlights: query!(highlights: "vento"),
                injections: query!(injections: "vento"),
                ..Queries::default()
            },
            indent: spaces(4),
            block_comment_tokens: blocks(&[("{{#", "#}}")]),
            ..blank()
        },
        LanguageConfig {
            name: "verilog".into(),
            grammar: Some(Grammar::git(
                "verilog",
                "https://github.com/tree-sitter/tree-sitter-verilog",
                "4457145e795b363f072463e697dfe2f6973c9a52",
            )),
            file_types: extensions(&["v", "vh"]),
            injection_regex: Some("verilog".into()),
            queries: Queries {
                highlights: query!(highlights: "verilog"),
                injections: query!(injections: "verilog"),
                locals: query!(locals: "verilog"),
                textobjects: query!(textobjects: "verilog"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["verible-verilog-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "vhdl".into(),
            grammar: Some(Grammar::git(
                "vhdl",
                "https://github.com/jpt13653903/tree-sitter-vhdl",
                "b8e31d110c6b039899d0f307792bdb0ff50ece2c",
            )),
            file_types: extensions(&["vhd", "vhdl"]),
            injection_regex: Some("vhdl".into()),
            queries: Queries {
                highlights: query!(highlights: "vhdl"),
                locals: query!(locals: "vhdl"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            language_servers: strings(&["vhdl_ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "vhs".into(),
            grammar: Some(Grammar::git(
                "vhs",
                "https://github.com/charmbracelet/tree-sitter-vhs",
                "9534865e614c95eb9418e5e73f061c32fa4d9540",
            )),
            file_types: extensions(&["tape"]),
            queries: Queries { highlights: query!(highlights: "vhs"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "vim".into(),
            grammar: Some(Grammar::git(
                "vim",
                "https://github.com/tree-sitter-grammars/tree-sitter-vim",
                "f3cd62d8bd043ef20507e84bb6b4b53731ccf3a7",
            )),
            file_types: files(&["vim"], &[".vimrc", ".nvimrc", ".exrc"]),
            injection_regex: Some("vim".into()),
            queries: Queries {
                highlights: query!(highlights: "vim"),
                injections: query!(injections: "vim"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["\""]),
            ..blank()
        },
        LanguageConfig {
            name: "vue".into(),
            grammar: Some(Grammar::git(
                "vue",
                "https://github.com/ikatyang/tree-sitter-vue",
                "91fe2754796cd8fba5f229505a23fa08f3546c06",
            )),
            file_types: extensions(&["vue"]),
            injection_regex: Some("vue".into()),
            queries: Queries {
                highlights: query!(highlights: "vue"),
                injections: query!(injections: "vue"),
                indents: query!(indents: "vue"),
                textobjects: query!(textobjects: "vue"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_servers: strings(&["vuels"]),
            ..blank()
        },
    ]
}
