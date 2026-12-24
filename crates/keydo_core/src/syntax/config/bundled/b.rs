use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::bash_grammar;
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
            name: "bash".into(),
            grammar: Some(bash_grammar()),
            file_types: files(
                &[
                    "sh",
                    "bash",
                    "ash",
                    "dash",
                    "ksh",
                    "mksh",
                    "zsh",
                    "zshenv",
                    "zlogin",
                    "zlogout",
                    "zprofile",
                    "zshrc",
                    "eclass",
                    "ebuild",
                    "bazelrc",
                    "Renviron",
                    "zsh-theme",
                    "cshrc",
                    "tcshrc",
                    "bashrc_Apple_Terminal",
                    "zshrc_Apple_Terminal",
                ],
                &[
                    "i3/config",
                    "sway/config",
                    ".tmux.conf",
                    "tmux.conf",
                    ".sh_history",
                    ".bash_history",
                    ".bash_login",
                    ".bash_logout",
                    ".bash_profile",
                    ".bashrc",
                    ".profile",
                    ".zshenv",
                    ".zlogin",
                    ".zlogout",
                    ".zprofile",
                    ".zshrc",
                    ".zimrc",
                    "APKBUILD",
                    ".bash_aliases",
                    "bash_completion",
                    "bash-completion/completions/*",
                    "bash_completion.d/*",
                    "bin/activate",
                    ".Renviron",
                    ".xprofile",
                    ".xsession",
                    ".xsessionrc",
                    ".yashrc",
                    ".yash_profile",
                    ".hushlogin",
                    ".xinitrc",
                    "xinitrc",
                    ".xserverrc",
                    "xserverrc",
                    "direnvrc",
                ],
            ),
            shebangs: strings(&["sh", "bash", "dash", "zsh"]),
            injection_regex: Some("(shell|bash|zsh|sh)".into()),
            queries: Queries {
                highlights: query!(highlights: "bash"),
                injections: query!(injections: "bash"),
                locals: query!(locals: "bash"),
                indents: query!(indents: "bash"),
                textobjects: query!(textobjects: "bash"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["bash-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "basic".into(),
            grammar: Some(Grammar::git(
                "basic",
                "https://github.com/Ra77a3l3-jar/tree-sitter-basic",
                "a98449c11d6c688b54c1ca132148a62d7e586a2a",
            )),
            injection_regex: Some("basic".into()),
            queries: Queries {
                highlights: query!(highlights: "basic"),
                indents: query!(indents: "basic"),
                textobjects: query!(textobjects: "basic"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["REM"]),
            ..blank()
        },
        LanguageConfig {
            name: "bass".into(),
            grammar: Some(Grammar::git(
                "bass",
                "https://github.com/vito/tree-sitter-bass",
                "501133e260d768ed4e1fd7374912ed5c86d6fd90",
            )),
            file_types: extensions(&["bass"]),
            injection_regex: Some("bass".into()),
            queries: Queries { highlights: query!(highlights: "bass"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            language_servers: strings(&["bass"]),
            ..blank()
        },
        LanguageConfig {
            name: "batch".into(),
            grammar: Some(Grammar::git(
                "batch",
                "https://github.com/wharflab/tree-sitter-batch",
                "5fc5f54267ef9a78e7a5319b80e092194252aabf",
            )),
            file_types: extensions(&["bat", "cmd", "btm"]),
            injection_regex: Some("(cmd|bat(ch)?)".into()),
            queries: Queries {
                highlights: query!(highlights: "batch"),
                injections: query!(injections: "batch"),
                indents: query!(indents: "batch"),
                textobjects: query!(textobjects: "batch"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["REM", "::"]),
            ..blank()
        },
        LanguageConfig {
            name: "beancount".into(),
            grammar: Some(Grammar::git(
                "beancount",
                "https://github.com/polarmutex/tree-sitter-beancount",
                "429cff869513cf9e34a2cf604fbfaaedc467e809",
            )),
            file_types: extensions(&["beancount", "bean"]),
            injection_regex: Some("beancount".into()),
            queries: Queries { highlights: query!(highlights: "beancount"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            language_servers: strings(&["beancount-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "bibtex".into(),
            grammar: Some(Grammar::git(
                "bibtex",
                "https://github.com/latex-lsp/tree-sitter-bibtex",
                "8d04ed27b3bc7929f14b7df9236797dab9f3fa66",
            )),
            file_types: extensions(&["bib"]),
            injection_regex: Some("bib".into()),
            queries: Queries { highlights: query!(highlights: "bibtex"), ..Queries::default() },
            indent: tabs(4),
            comment_tokens: strings(&["%"]),
            language_servers: strings(&["texlab"]),
            ..blank()
        },
        LanguageConfig {
            name: "bicep".into(),
            grammar: Some(Grammar::git(
                "bicep",
                "https://github.com/tree-sitter-grammars/tree-sitter-bicep",
                "bff59884307c0ab009bd5e81afd9324b46a6c0f9",
            )),
            file_types: extensions(&["bicep", "bicepparam"]),
            queries: Queries { highlights: query!(highlights: "bicep"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["bicep-langserver"]),
            ..blank()
        },
        LanguageConfig {
            name: "bitbake".into(),
            grammar: Some(Grammar::git(
                "bitbake",
                "https://github.com/tree-sitter-grammars/tree-sitter-bitbake",
                "10bacac929ff36a1e8f4056503fe4f8717b21b94",
            )),
            file_types: files(
                &["bb", "bbappend", "bbclass"],
                &["conf/*.conf", "conf/*/*.{inc,conf}", "recipe-*/*/*.inc"],
            ),
            queries: Queries {
                highlights: query!(highlights: "bitbake"),
                injections: query!(injections: "bitbake"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["bitbake-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "blade".into(),
            grammar: Some(Grammar::git(
                "blade",
                "https://github.com/EmranMR/tree-sitter-blade",
                "5dbdcb0ccbe91e64b038b41545d3acc26c74907a",
            )),
            file_types: files(&["blade"], &["*.blade.php"]),
            injection_regex: Some("blade".into()),
            queries: Queries {
                highlights: query!(highlights: "html", "blade"),
                injections: query!(injections: "html", "blade"),
                textobjects: query!(textobjects: "html", "blade"),
                ..Queries::default()
            },
            ..blank()
        },
        LanguageConfig {
            name: "blueprint".into(),
            grammar: Some(Grammar::git(
                "blueprint",
                "https://gitlab.com/gabmus/tree-sitter-blueprint",
                "355ef84ef8a958ac822117b652cf4d49bac16c79",
            )),
            file_types: extensions(&["blp"]),
            injection_regex: Some("blueprint".into()),
            queries: Queries { highlights: query!(highlights: "blueprint"), ..Queries::default() },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["blueprint-compiler"]),
            ..blank()
        },
        LanguageConfig {
            name: "bovex".into(),
            file_types: extensions(&["bovex", "bibvex"]),
            indent: spaces(2),
            block_comment_tokens: blocks(&[("(*", "*)"), ("[*", "*]")]),
            ..blank()
        },
    ]
}
