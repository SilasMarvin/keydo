use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::markdown_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::rust_grammar;
use crate::syntax::config::bundled::scheme_grammar;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "r".into(),
            grammar: Some(Grammar::git(
                "r",
                "https://github.com/r-lib/tree-sitter-r",
                "0e6ef7741712c09dc3ee6e81c42e919820cc65ef",
            )),
            file_types: files(
                &["r", "R"],
                &[".Rprofile", "Rprofile.site", ".RHistory", "radian/profile", ".radian_profile"],
            ),
            shebangs: strings(&["r", "R"]),
            injection_regex: Some("(r|R)".into()),
            queries: Queries {
                highlights: query!(highlights: "r"),
                injections: query!(injections: "r"),
                locals: query!(locals: "r"),
                indents: query!(indents: "r"),
                textobjects: query!(textobjects: "r"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#", "#'"]),
            language_servers: strings(&["r"]),
            ..blank()
        },
        LanguageConfig {
            name: "racket".into(),
            grammar: Some(scheme_grammar()),
            file_types: extensions(&["rkt", "rktd", "rktl", "scrbl", "zuo"]),
            shebangs: strings(&["racket", "zuo"]),
            queries: Queries {
                highlights: query!(highlights: "scheme", "racket"),
                injections: query!(injections: "scheme", "racket"),
                indents: query!(indents: "scheme", "racket"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            block_comment_tokens: blocks(&[("#|", "|#")]),
            language_servers: strings(&["racket"]),
            ..blank()
        },
        LanguageConfig {
            name: "regex".into(),
            grammar: Some(Grammar::git(
                "regex",
                "https://github.com/tree-sitter/tree-sitter-regex",
                "b2ac15e27fce703d2f37a79ccd94a5c0cbe9720b",
            )),
            file_types: files(&["regex"], &[".Rbuildignore"]),
            injection_regex: Some("regex".into()),
            queries: Queries { highlights: query!(highlights: "regex"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "rego".into(),
            grammar: Some(Grammar::git(
                "rego",
                "https://github.com/FallenAngel97/tree-sitter-rego",
                "ddd39af81fe8b0288102a7cb97959dfce723e0f3",
            )),
            file_types: extensions(&["rego"]),
            injection_regex: Some("rego".into()),
            queries: Queries {
                highlights: query!(highlights: "rego"),
                injections: query!(injections: "rego"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["regols"]),
            ..blank()
        },
        LanguageConfig {
            name: "rescript".into(),
            grammar: Some(Grammar::git(
                "rescript",
                "https://github.com/rescript-lang/tree-sitter-rescript",
                "5e2a44a9d886b0a509f5bfd0437d33b4871fbac5",
            )),
            file_types: extensions(&["res"]),
            injection_regex: Some("rescript".into()),
            queries: Queries {
                highlights: query!(highlights: "rescript"),
                injections: query!(injections: "rescript"),
                textobjects: query!(textobjects: "rescript"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["rescript-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "ripple".into(),
            grammar: Some(
                Grammar::git(
                    "ripple",
                    "https://github.com/Ripple-TS/ripple",
                    "49762f0a63de0d1845fcd2e6632639c095995336",
                )
                .subpath("packages/tree-sitter"),
            ),
            file_types: extensions(&["ripple"]),
            queries: Queries {
                highlights: query!(highlights: "ripple"),
                injections: query!(injections: "ripple"),
                locals: query!(locals: "ripple"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["ripple-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "rmarkdown".into(),
            grammar: Some(markdown_grammar()),
            file_types: extensions(&["rmd", "Rmd"]),
            injection_regex: Some("(r|R)md".into()),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_id: Some("rmd".into()),
            queries: Queries {
                highlights: query!(highlights: "markdown", "rmarkdown"),
                injections: query!(injections: "markdown", "rmarkdown"),
                ..Queries::default()
            },
            indent: spaces(2),
            language_servers: strings(&["r"]),
            ..blank()
        },
        LanguageConfig {
            name: "robot".into(),
            grammar: Some(Grammar::git(
                "robot",
                "https://github.com/Hubro/tree-sitter-robot",
                "93c48ca74274a60688a3beda7f6c8ae3145efce7",
            )),
            file_types: extensions(&["robot", "resource"]),
            injection_regex: Some("robot".into()),
            language_id: Some("robotframework".into()),
            queries: Queries {
                highlights: query!(highlights: "robot"),
                indents: query!(indents: "robot"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["robotcode", "robotframework_ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "robots.txt".into(),
            grammar: Some(Grammar::git(
                "robots-txt",
                "https://github.com/opa-oz/tree-sitter-robots-txt",
                "0c066107e3548de79316a6a4ec771e2f7cf7c468",
            )),
            file_types: files(&[], &["robots.txt"]),
            injection_regex: Some(r"robots[\.-]txt".into()),
            queries: Queries {
                highlights: query!(highlights: "robots.txt"),
                injections: query!(injections: "robots.txt"),
                textobjects: query!(textobjects: "robots.txt"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "ron".into(),
            grammar: Some(Grammar::git(
                "ron",
                "https://github.com/tree-sitter-grammars/tree-sitter-ron",
                "78938553b93075e638035f624973083451b29055",
            )),
            file_types: extensions(&["ron"]),
            injection_regex: Some("ron".into()),
            queries: Queries {
                highlights: query!(highlights: "ron"),
                injections: query!(injections: "ron"),
                indents: query!(indents: "ron"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["ron-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "rpmspec".into(),
            grammar: Some(Grammar::git(
                "rpmspec",
                "https://gitlab.com/cryptomilk/tree-sitter-rpmspec",
                "d0275cd1316d9b7a2e0fae028ce95a5a18741e1d",
            )),
            file_types: extensions(&["spec"]),
            queries: Queries { highlights: query!(highlights: "rpmspec"), ..Queries::default() },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "rshtml".into(),
            grammar: Some(Grammar::git(
                "rshtml",
                "https://github.com/rshtml/tree-sitter-rshtml",
                "a1499c58d4692ec5bc0faed790b4e90ab0fb8996",
            )),
            file_types: files(&[], &["*.rs.html"]),
            queries: Queries {
                highlights: query!(highlights: "rshtml"),
                injections: query!(injections: "rshtml"),
                textobjects: query!(textobjects: "rshtml"),
                ..Queries::default()
            },
            indent: spaces(2),
            language_servers: strings(&[
                "rshtml-analyzer",
                "vscode-html-language-server",
                "superhtml",
            ]),
            ..blank()
        },
        LanguageConfig {
            name: "rst".into(),
            grammar: Some(Grammar::git(
                "rst",
                "https://github.com/stsewd/tree-sitter-rst",
                "6322f2629f29d8b442f4ca897904d407672ebb78",
            )),
            file_types: extensions(&["rst"]),
            queries: Queries { highlights: query!(highlights: "rst"), ..Queries::default() },
            comment_tokens: strings(&[".."]),
            ..blank()
        },
        LanguageConfig {
            name: "ruby".into(),
            grammar: Some(Grammar::git(
                "ruby",
                "https://github.com/tree-sitter/tree-sitter-ruby",
                "ad907a69da0c8a4f7a943a7fe012712208da6dee",
            )),
            file_types: files(
                &[
                    "rb", "rake", "irb", "gemspec", "rabl", "jbuilder", "jb", "podspec", "rjs",
                    "rbi", "rbs",
                ],
                &[
                    "rakefile",
                    "gemfile",
                    "Rakefile",
                    "Gemfile",
                    "Podfile",
                    "Vagrantfile",
                    "Brewfile",
                    "*.Brewfile",
                    "Guardfile",
                    "Capfile",
                    "Cheffile",
                    "Hobofile",
                    "Appraisals",
                    "Rantfile",
                    "Berksfile",
                    "Berksfile.lock",
                    "Thorfile",
                    "Puppetfile",
                    "Fastfile",
                    "Appfile",
                    "Deliverfile",
                    "Matchfile",
                    "Scanfile",
                    "Snapfile",
                    "Gymfile",
                    ".irbrc",
                    ".simplecov",
                ],
            ),
            shebangs: strings(&["ruby"]),
            injection_regex: Some("ruby".into()),
            queries: Queries {
                highlights: query!(highlights: "ruby"),
                injections: query!(injections: "ruby"),
                locals: query!(locals: "ruby"),
                indents: query!(indents: "ruby"),
                textobjects: query!(textobjects: "ruby"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["ruby-lsp", "solargraph"]),
            ..blank()
        },
        LanguageConfig {
            name: "rust".into(),
            grammar: Some(rust_grammar()),
            file_types: extensions(&["rs"]),
            shebangs: strings(&["rust-script", "cargo"]),
            injection_regex: Some("rs|rust".into()),
            queries: Queries {
                highlights: query!(highlights: "rust"),
                injections: query!(injections: "rust"),
                locals: query!(locals: "rust"),
                indents: query!(indents: "rust"),
                textobjects: query!(textobjects: "rust"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//", "///", "//!"]),
            block_comment_tokens: blocks(&[("/*", "*/"), ("/**", "*/"), ("/*!", "*/")]),
            language_servers: strings(&["rust-analyzer"]),
            ..blank()
        },
        LanguageConfig {
            name: "rust-format-args".into(),
            grammar: Some(Grammar::git(
                "rust-format-args",
                "https://github.com/nik-rev/tree-sitter-rust-format-args",
                "84ffe550e261cf5ea40a0ec31849ba2443bae99f",
            )),
            injection_regex: Some("rust-format-args".into()),
            queries: Queries {
                highlights: query!(highlights: "rust-format-args"),
                ..Queries::default()
            },
            ..blank()
        },
        LanguageConfig {
            name: "rust-format-args-macro".into(),
            grammar: Some(rust_grammar()),
            queries: Queries {
                highlights: query!(highlights: "rust", "rust-format-args-macro"),
                injections: query!(injections: "rust", "rust-format-args-macro"),
                locals: query!(locals: "rust", "rust-format-args-macro"),
                indents: query!(indents: "rust", "rust-format-args-macro"),
                textobjects: query!(textobjects: "rust", "rust-format-args-macro"),
            },
            ..blank()
        },
    ]
}
