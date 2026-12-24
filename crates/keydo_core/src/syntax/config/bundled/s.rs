use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::ini_grammar;
use crate::syntax::config::bundled::python_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::scheme_grammar;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "sage".into(),
            grammar: Some(python_grammar()),
            file_types: extensions(&["sage"]),
            injection_regex: Some("sage".into()),
            queries: Queries {
                highlights: query!(highlights: "python", "sage"),
                injections: query!(injections: "sage"),
                textobjects: query!(textobjects: "python", "sage"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "scala".into(),
            grammar: Some(Grammar::git(
                "scala",
                "https://github.com/tree-sitter/tree-sitter-scala",
                "4d081d98670ff6e98ca42c085294fc75eec15e1d",
            )),
            file_types: extensions(&["scala", "sbt"]),
            queries: Queries {
                highlights: query!(highlights: "scala"),
                injections: query!(injections: "scala"),
                locals: query!(locals: "scala"),
                indents: query!(indents: "scala"),
                textobjects: query!(textobjects: "scala"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["metals"]),
            ..blank()
        },
        LanguageConfig {
            name: "scfg".into(),
            grammar: Some(Grammar::git(
                "scfg",
                "https://github.com/rockorager/tree-sitter-scfg",
                "d850fd470445d73de318a21d734d1e09e29b773c",
            )),
            file_types: files(&[], &["kanshi/config"]),
            queries: Queries { highlights: query!(highlights: "scfg"), ..Queries::default() },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "scheme".into(),
            grammar: Some(scheme_grammar()),
            file_types: extensions(&["ss", "scm", "sld"]),
            shebangs: strings(&["scheme", "guile", "chicken"]),
            injection_regex: Some("scheme".into()),
            queries: Queries {
                highlights: query!(highlights: "scheme"),
                injections: query!(injections: "scheme"),
                locals: query!(locals: "scheme"),
                indents: query!(indents: "scheme"),
                textobjects: query!(textobjects: "scheme"),
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            block_comment_tokens: blocks(&[("#|", "|#")]),
            ..blank()
        },
        LanguageConfig {
            name: "scss".into(),
            grammar: Some(Grammar::git(
                "scss",
                "https://github.com/serenadeai/tree-sitter-scss",
                "c478c6868648eff49eb04a4df90d703dc45b312a",
            )),
            file_types: extensions(&["scss"]),
            injection_regex: Some("scss".into()),
            queries: Queries {
                highlights: query!(highlights: "scss"),
                injections: query!(injections: "scss"),
                indents: query!(indents: "css", "scss"),
                textobjects: query!(textobjects: "css", "scss"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["vscode-css-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "sgf".into(),
            grammar: Some(Grammar::git(
                "sgf",
                "https://github.com/lykahb/tree-sitter-sgf",
                "b7e0fb713b29495722e056fdc3dc4f889f6d6ed2",
            )),
            file_types: extensions(&["sgf"]),
            injection_regex: Some("sgf".into()),
            queries: Queries {
                highlights: query!(highlights: "sgf"),
                indents: query!(indents: "sgf"),
                textobjects: query!(textobjects: "sgf"),
                ..Queries::default()
            },
            indent: spaces(2),
            ..blank()
        },
        LanguageConfig {
            name: "shellcheckrc".into(),
            grammar: Some(Grammar::git(
                "shellcheckrc",
                "https://codeberg.org/kpbaks/tree-sitter-shellcheckrc",
                "ad3da4e8f7fd72dcc5e93a6b89822c59a7cd10ff",
            )),
            file_types: files(&[], &["shellcheckrc", ".shellcheckrc"]),
            injection_regex: Some("shellcheck(rc)?".into()),
            queries: Queries {
                highlights: query!(highlights: "shellcheckrc"),
                injections: query!(injections: "shellcheckrc"),
                textobjects: query!(textobjects: "shellcheckrc"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "slang".into(),
            grammar: Some(Grammar::git(
                "slang",
                "https://github.com/tree-sitter-grammars/tree-sitter-slang",
                "327b1b821c255867a4fb724c8eee48887e3d014b",
            )),
            file_types: extensions(&["slang"]),
            injection_regex: Some("slang".into()),
            queries: Queries {
                highlights: query!(highlights: "c", "slang"),
                injections: query!(injections: "slang"),
                indents: query!(indents: "c", "slang"),
                textobjects: query!(textobjects: "slang"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["slangd"]),
            ..blank()
        },
        LanguageConfig {
            name: "slint".into(),
            grammar: Some(Grammar::git(
                "slint",
                "https://github.com/slint-ui/tree-sitter-slint",
                "f94f96ce093ec153f037228ac2fac5f1a3cd9ac6",
            )),
            file_types: extensions(&["slint"]),
            injection_regex: Some("slint".into()),
            queries: Queries {
                highlights: query!(highlights: "slint"),
                injections: query!(injections: "slint"),
                locals: query!(locals: "slint"),
                indents: query!(indents: "slint"),
                textobjects: query!(textobjects: "slint"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["slint-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "slisp".into(),
            grammar: Some(Grammar::git(
                "slisp",
                "https://git.sr.ht/~xguerin/tree-sitter-slisp",
                "e14f62169145d9661c1ab16790f527770d157bb8",
            )),
            file_types: extensions(&["sl"]),
            injection_regex: Some("sl".into()),
            queries: Queries { highlights: query!(highlights: "slisp"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "smali".into(),
            grammar: Some(Grammar::git(
                "smali",
                "https://github.com/tree-sitter-grammars/tree-sitter-smali",
                "fdfa6a1febc43c7467aa7e937b87b607956f2346",
            )),
            file_types: extensions(&["smali"]),
            injection_regex: Some("smali".into()),
            queries: Queries {
                highlights: query!(highlights: "smali"),
                injections: query!(injections: "smali"),
                locals: query!(locals: "smali"),
                indents: query!(indents: "smali"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["smalisp"]),
            ..blank()
        },
        LanguageConfig {
            name: "smithy".into(),
            grammar: Some(Grammar::git(
                "smithy",
                "https://github.com/indoorvivants/tree-sitter-smithy",
                "ec4fe14586f2b0a1bc65d6db17f8d8acd8a90433",
            )),
            file_types: extensions(&["smithy"]),
            injection_regex: Some("smithy".into()),
            queries: Queries { highlights: query!(highlights: "smithy"), ..Queries::default() },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["cs"]),
            ..blank()
        },
        LanguageConfig {
            name: "sml".into(),
            grammar: Some(Grammar::git(
                "sml",
                "https://github.com/Giorbo/tree-sitter-sml",
                "bd4055d5554614520d4a0706b34dc0c317c6b608",
            )),
            file_types: extensions(&["sml", "sig", "fun"]),
            injection_regex: Some("sml".into()),
            queries: Queries { highlights: query!(highlights: "sml"), ..Queries::default() },
            block_comment_tokens: blocks(&[("(*", "*)")]),
            language_servers: strings(&["millet"]),
            ..blank()
        },
        LanguageConfig {
            name: "snakemake".into(),
            grammar: Some(Grammar::git(
                "snakemake",
                "https://github.com/osthomas/tree-sitter-snakemake",
                "e909815acdbe37e69440261ebb1091ed52e1dec6",
            )),
            file_types: files(&["smk"], &["Snakefile"]),
            queries: Queries {
                highlights: query!(highlights: "python", "snakemake"),
                injections: query!(injections: "python", "snakemake"),
                locals: query!(locals: "python", "snakemake"),
                indents: query!(indents: "python", "snakemake"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#", "##"]),
            language_servers: strings(&["pylsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "solidity".into(),
            grammar: Some(Grammar::git(
                "solidity",
                "https://github.com/JoranHonig/tree-sitter-solidity",
                "048fe686cb1fde267243739b8bdbec8fc3a55272",
            )),
            file_types: extensions(&["sol"]),
            injection_regex: Some("(sol|solidity)".into()),
            queries: Queries {
                highlights: query!(highlights: "solidity"),
                locals: query!(locals: "solidity"),
                textobjects: query!(textobjects: "solidity"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["solc"]),
            ..blank()
        },
        LanguageConfig {
            name: "sourcepawn".into(),
            grammar: Some(Grammar::git(
                "sourcepawn",
                "https://github.com/nilshelmig/tree-sitter-sourcepawn",
                "5a8fdd446b516c81e218245c12129c6ad4bccfa2",
            )),
            file_types: extensions(&["sp", "inc"]),
            queries: Queries {
                highlights: query!(highlights: "sourcepawn"),
                injections: query!(injections: "sourcepawn"),
                locals: query!(locals: "sourcepawn"),
                textobjects: query!(textobjects: "sourcepawn"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["sourcepawn-studio"]),
            ..blank()
        },
        LanguageConfig {
            name: "spade".into(),
            grammar: Some(Grammar::git(
                "spade",
                "https://codeberg.org/spade-lang/tree-sitter-spade",
                "4eb2fc0173e48564421721f8e4f25a0fde89ac70",
            )),
            file_types: extensions(&["spade"]),
            injection_regex: Some("spade".into()),
            queries: Queries {
                highlights: query!(highlights: "spade"),
                indents: query!(indents: "spade"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//", "///"]),
            block_comment_tokens: blocks(&[("/*", "*/"), ("/**", "*/")]),
            language_servers: strings(&["spade-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "spicedb".into(),
            grammar: Some(Grammar::git(
                "spicedb",
                "https://github.com/jzelinskie/tree-sitter-spicedb",
                "a4e4645651f86d6684c15dfa9931b7841dc52a66",
            )),
            file_types: extensions(&["zed"]),
            injection_regex: Some("spicedb".into()),
            queries: Queries {
                highlights: query!(highlights: "spicedb"),
                injections: query!(injections: "spicedb"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "sql".into(),
            grammar: Some(Grammar::git(
                "sql",
                "https://github.com/DerekStride/tree-sitter-sql",
                "851e9cb257ba7c66cc8c14214a31c44d2f1e954e",
            )),
            file_types: extensions(&["sql", "dsql"]),
            injection_regex: Some("sql".into()),
            queries: Queries {
                highlights: query!(highlights: "sql"),
                textobjects: query!(textobjects: "sql"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "ssh_client_config".into(),
            grammar: Some(Grammar::git(
                "ssh_client_config",
                "https://github.com/metio/tree-sitter-ssh-client-config",
                "4abd07dc3884124d60e37e1f2dd98a1676859ae0",
            )),
            file_types: files(&[], &[".ssh/config", "/etc/ssh/ssh_config", "ssh_config.d/*.conf"]),
            queries: Queries {
                highlights: query!(highlights: "ssh_client_config"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "starlark".into(),
            grammar: Some(python_grammar()),
            file_types: files(
                &["bzl", "bazel", "star", "bxl"],
                &["BUILD", "BUCK", "BUILD.*", "WORKSPACE", "WORKSPACE.bzlmod", "PACKAGE"],
            ),
            injection_regex: Some("(starlark|bzl|bazel|buck)".into()),
            queries: Queries {
                highlights: query!(highlights: "python", "starlark"),
                injections: query!(injections: "starlark"),
                indents: query!(indents: "python", "starlark"),
                textobjects: query!(textobjects: "python", "starlark"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["starpls", "buck2"]),
            ..blank()
        },
        LanguageConfig {
            name: "strace".into(),
            grammar: Some(Grammar::git(
                "strace",
                "https://github.com/sigmaSd/tree-sitter-strace",
                "2b18fdf9a01e7ec292cc6006724942c81beb7fd5",
            )),
            file_types: extensions(&["strace"]),
            queries: Queries { highlights: query!(highlights: "strace"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "strictdoc".into(),
            grammar: Some(Grammar::git(
                "strictdoc",
                "https://github.com/manueldiagostino/tree-sitter-strictdoc",
                "bba07bd4d41835e3e5f456a9603ce601b1be1937",
            )),
            file_types: extensions(&["sdoc", "sgra"]),
            injection_regex: Some("strictdoc".into()),
            queries: Queries {
                highlights: query!(highlights: "strictdoc"),
                injections: query!(injections: "strictdoc"),
                ..Queries::default()
            },
            comment_tokens: strings(&[".."]),
            ..blank()
        },
        LanguageConfig {
            name: "styx".into(),
            grammar: Some(
                Grammar::git(
                    "styx",
                    "https://github.com/bearcove/styx",
                    "51feb2a67f211e806e5e2764bc5c06738a6c40d7",
                )
                .subpath("crates/tree-sitter-styx"),
            ),
            file_types: extensions(&["styx"]),
            injection_regex: Some("styx".into()),
            queries: Queries {
                highlights: query!(highlights: "styx"),
                injections: query!(injections: "styx"),
                indents: query!(indents: "styx"),
                textobjects: query!(textobjects: "styx"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//", "///"]),
            language_servers: strings(&["styx"]),
            ..blank()
        },
        LanguageConfig {
            name: "supercollider".into(),
            grammar: Some(Grammar::git(
                "supercollider",
                "https://github.com/madskjeldgaard/tree-sitter-supercollider",
                "3b35bd0fded4423c8fb30e9585c7bacbcd0e8095",
            )),
            file_types: extensions(&["scd", "sc", "quark"]),
            injection_regex: Some("supercollider".into()),
            queries: Queries {
                highlights: query!(highlights: "supercollider"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "svelte".into(),
            grammar: Some(
                Grammar::git(
                    "svelte",
                    "https://github.com/themixednuts/tree-sitter-htmlx",
                    "c9b9cc35709fff494a3a9e41cd9471b633649e45",
                )
                .subpath("crates/tree-sitter-svelte"),
            ),
            file_types: extensions(&["svelte"]),
            injection_regex: Some("svelte".into()),
            queries: Queries {
                highlights: query!(highlights: "svelte"),
                injections: query!(injections: "svelte"),
                locals: query!(locals: "svelte"),
                indents: query!(indents: "svelte"),
                textobjects: query!(textobjects: "svelte"),
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_servers: strings(&["svelteserver"]),
            ..blank()
        },
        LanguageConfig {
            name: "sway".into(),
            grammar: Some(Grammar::git(
                "sway",
                "https://github.com/FuelLabs/tree-sitter-sway",
                "e491a005ee1d310f4c138bf215afd44cfebf959c",
            )),
            file_types: extensions(&["sw"]),
            injection_regex: Some("sway".into()),
            queries: Queries {
                highlights: query!(highlights: "sway"),
                injections: query!(injections: "sway"),
                locals: query!(locals: "sway"),
                indents: query!(indents: "sway"),
                textobjects: query!(textobjects: "sway"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["forc"]),
            ..blank()
        },
        LanguageConfig {
            name: "swift".into(),
            grammar: Some(Grammar::git(
                "swift",
                "https://github.com/alex-pinkus/tree-sitter-swift",
                "7b7909f2f6b9414be0958275f4c8e5d69c3bca43",
            )),
            file_types: extensions(&["swift", "swiftinterface"]),
            injection_regex: Some("swift".into()),
            queries: Queries {
                highlights: query!(highlights: "swift"),
                injections: query!(injections: "swift"),
                locals: query!(locals: "swift"),
                indents: query!(indents: "swift"),
                textobjects: query!(textobjects: "swift"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["sourcekit-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "systemd".into(),
            grammar: Some(ini_grammar()),
            file_types: files(
                &[
                    "service",
                    "automount",
                    "device",
                    "mount",
                    "nspawn",
                    "path",
                    "scope",
                    "slice",
                    "socket",
                    "swap",
                    "target",
                    "timer",
                    "container",
                    "kube",
                    "network",
                    "volume",
                    "build",
                    "image",
                ],
                &["systemd/**/*.conf", "containers/systemd/**/*.pod"],
            ),
            injection_regex: Some("systemd".into()),
            queries: Queries {
                highlights: query!(highlights: "ini", "systemd"),
                injections: query!(injections: "ini", "systemd"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["systemd-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "systemverilog".into(),
            grammar: Some(Grammar::git(
                "systemverilog",
                "https://github.com/gmlarumbe/tree-sitter-systemverilog",
                "5f7a4121ef40e8d38317833968fe861fd6913d28",
            )),
            file_types: extensions(&["sv", "svh"]),
            queries: Queries {
                highlights: query!(highlights: "systemverilog"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["svlangserver", "verible-verilog-ls"]),
            ..blank()
        },
    ]
}
