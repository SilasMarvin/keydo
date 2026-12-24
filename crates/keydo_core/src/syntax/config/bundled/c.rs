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
use crate::syntax::config::bundled::toml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "c".into(),
            grammar: Some(Grammar::git(
                "c",
                "https://github.com/tree-sitter/tree-sitter-c",
                "b780e47fc780ddc8da13afa35a3f4ed5c157823d",
            )),
            file_types: extensions(&["c"]),
            injection_regex: Some("c".into()),
            queries: Queries {
                highlights: query!(highlights: "c"),
                injections: query!(injections: "c"),
                locals: query!(locals: "c"),
                indents: query!(indents: "c"),
                textobjects: query!(textobjects: "c"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["clangd"]),
            ..blank()
        },
        LanguageConfig {
            name: "c-sharp".into(),
            grammar: Some(Grammar::git(
                "c-sharp",
                "https://github.com/tree-sitter/tree-sitter-c-sharp",
                "cac6d5fb595f5811a076336682d5d595ac1c9e85",
            )),
            file_types: extensions(&["cs", "csx", "cake"]),
            injection_regex: Some("c-?sharp".into()),
            queries: Queries {
                highlights: query!(highlights: "c-sharp"),
                injections: query!(injections: "c-sharp"),
                locals: query!(locals: "c-sharp"),
                indents: query!(indents: "c-sharp"),
                textobjects: query!(textobjects: "c-sharp"),
            },
            indent: tabs(4),
            comment_tokens: strings(&["//", "///"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["roslyn-language-server", "omnisharp", "csharp-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "c3".into(),
            grammar: Some(Grammar::git(
                "c3",
                "https://github.com/c3lang/tree-sitter-c3",
                "15d3502510af0a6c888c663ec8d6aca8791216ce",
            )),
            file_types: extensions(&["c3", "c3i", "c3t"]),
            injection_regex: Some("c3".into()),
            queries: Queries {
                highlights: query!(highlights: "c3"),
                injections: query!(injections: "c3"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/"), ("<*", "*>")]),
            language_servers: strings(&["c3-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "cabal".into(),
            file_types: extensions(&["cabal"]),
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            language_servers: strings(&["haskell-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "caddyfile".into(),
            grammar: Some(Grammar::git(
                "caddyfile",
                "https://github.com/caddyserver/tree-sitter-caddyfile",
                "15437433b7deec0f0431fb4a5bedb64ecae01513",
            )),
            file_types: files(
                &["Caddyfile", "caddyfile"],
                &["Caddyfile", "Caddyfile.*", "caddyfile", "caddyfile.*"],
            ),
            injection_regex: Some("caddyfile".into()),
            queries: Queries {
                highlights: query!(highlights: "caddyfile"),
                injections: query!(injections: "caddyfile"),
                locals: query!(locals: "caddyfile"),
                indents: query!(indents: "caddyfile"),
                textobjects: query!(textobjects: "caddyfile"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "cairo".into(),
            grammar: Some(Grammar::git(
                "cairo",
                "https://github.com/starkware-libs/tree-sitter-cairo",
                "4c6a25680546761b80a710ead1dd34e76c203125",
            )),
            file_types: extensions(&["cairo"]),
            injection_regex: Some("cairo".into()),
            queries: Queries {
                highlights: query!(highlights: "cairo"),
                injections: query!(injections: "cairo"),
                locals: query!(locals: "cairo"),
                indents: query!(indents: "cairo"),
                textobjects: query!(textobjects: "cairo"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["cairo-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "capnp".into(),
            grammar: Some(Grammar::git(
                "capnp",
                "https://github.com/tree-sitter-grammars/tree-sitter-capnp",
                "7b0883c03e5edd34ef7bcf703194204299d7099f",
            )),
            file_types: extensions(&["capnp"]),
            injection_regex: Some("capnp".into()),
            queries: Queries {
                highlights: query!(highlights: "capnp"),
                injections: query!(injections: "capnp"),
                locals: query!(locals: "capnp"),
                indents: query!(indents: "capnp"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "cel".into(),
            grammar: Some(Grammar::git(
                "cel",
                "https://github.com/bufbuild/tree-sitter-cel",
                "9f2b65da14c216df53933748e489db0f11121464",
            )),
            file_types: extensions(&["cel"]),
            injection_regex: Some("cel".into()),
            queries: Queries { highlights: query!(highlights: "cel"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "chuck".into(),
            grammar: Some(Grammar::git(
                "chuck",
                "https://github.com/tymbalodeon/tree-sitter-chuck",
                "68fb7bdba480915d87177feaa5593a666c0bb602",
            )),
            file_types: files(&[], &["*.ck"]),
            injection_regex: Some("^chuck$|^ck$".into()),
            queries: Queries { highlights: query!(highlights: "chuck"), ..Queries::default() },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "circom".into(),
            grammar: Some(Grammar::git(
                "circom",
                "https://github.com/Decurity/tree-sitter-circom",
                "02150524228b1e6afef96949f2d6b7cc0aaf999e",
            )),
            file_types: extensions(&["circom"]),
            injection_regex: Some("circom".into()),
            queries: Queries {
                highlights: query!(highlights: "circom"),
                locals: query!(locals: "circom"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["circom-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "clarity".into(),
            grammar: Some(Grammar::git(
                "clarity",
                "https://github.com/xlittlerag/tree-sitter-clarity",
                "1436da3946359fcd7ac2d81917aaa78ef1e01755",
            )),
            file_types: extensions(&["clar"]),
            injection_regex: Some("clarity".into()),
            queries: Queries {
                highlights: query!(highlights: "clarity"),
                locals: query!(locals: "clarity"),
                indents: query!(indents: "clarity"),
                textobjects: query!(textobjects: "clarity"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";;"]),
            language_servers: strings(&["clarinet"]),
            ..blank()
        },
        LanguageConfig {
            name: "clojure".into(),
            grammar: Some(Grammar::git(
                "clojure",
                "https://github.com/sogaiu/tree-sitter-clojure",
                "e43eff80d17cf34852dcd92ca5e6986d23a7040f",
            )),
            file_types: extensions(&["clj", "cljs", "cljc", "clje", "cljr", "cljx", "edn", "boot"]),
            injection_regex: Some("(clojure|clj|edn|boot)".into()),
            queries: Queries {
                highlights: query!(highlights: "clojure"),
                injections: query!(injections: "clojure"),
                indents: query!(indents: "clojure"),
                textobjects: query!(textobjects: "clojure"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            language_servers: strings(&["clojure-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "cmake".into(),
            grammar: Some(Grammar::git(
                "cmake",
                "https://github.com/uyha/tree-sitter-cmake",
                "c7b2a71e7f8ecb167fad4c97227c838439280175",
            )),
            file_types: files(&["cmake"], &["CMakeLists.txt"]),
            injection_regex: Some("cmake".into()),
            queries: Queries {
                highlights: query!(highlights: "cmake"),
                injections: query!(injections: "cmake"),
                indents: query!(indents: "cmake"),
                textobjects: query!(textobjects: "cmake"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            block_comment_tokens: blocks(&[("#[[", "]]")]),
            language_servers: strings(&["neocmakelsp", "cmake-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "codeql".into(),
            grammar: Some(Grammar::git(
                "ql",
                "https://github.com/tree-sitter/tree-sitter-ql",
                "1fd627a4e8bff8c24c11987474bd33112bead857",
            )),
            file_types: extensions(&["ql", "qll"]),
            injection_regex: Some("codeql".into()),
            queries: Queries {
                highlights: query!(highlights: "codeql"),
                textobjects: query!(textobjects: "codeql"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["codeql"]),
            ..blank()
        },
        LanguageConfig {
            name: "comment".into(),
            grammar: Some(Grammar::git(
                "comment",
                "https://github.com/stsewd/tree-sitter-comment",
                "66272d2b6c73fb61157541b69dd0a7ce7b42a5ad",
            )),
            injection_regex: Some("comment".into()),
            queries: Queries { highlights: query!(highlights: "comment"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "common-lisp".into(),
            grammar: Some(Grammar::git(
                "commonlisp",
                "https://github.com/tree-sitter-grammars/tree-sitter-commonlisp",
                "32323509b3d9fe96607d151c2da2c9009eb13a2f",
            )),
            file_types: extensions(&["lisp", "asd", "l", "lsp", "ny", "podsl", "ros", "sexp"]),
            shebangs: strings(&["lisp", "sbcl", "ccl", "clisp", "ecl"]),
            queries: Queries {
                highlights: query!(highlights: "common-lisp"),
                injections: query!(injections: "common-lisp"),
                textobjects: query!(textobjects: "common-lisp"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&[";"]),
            language_servers: strings(&["cl-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "concerto".into(),
            grammar: Some(Grammar::git(
                "concerto",
                "https://github.com/accordproject/concerto-tree-sitter",
                "920ba23ea93af56b19dfc38fcddf80b3ddc62685",
            )),
            file_types: extensions(&["cto"]),
            injection_regex: Some("concerto".into()),
            queries: Queries {
                highlights: query!(highlights: "concerto"),
                locals: query!(locals: "concerto"),
                indents: query!(indents: "concerto"),
                textobjects: query!(textobjects: "concerto"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "cpon".into(),
            grammar: Some(Grammar::git(
                "cpon",
                "https://github.com/fvacek/tree-sitter-cpon",
                "0d01fcdae5a53191df5b1349f9bce053833270e7",
            )),
            file_types: extensions(&["cpon", "cp"]),
            injection_regex: Some("cpon".into()),
            queries: Queries {
                highlights: query!(highlights: "cpon"),
                indents: query!(indents: "cpon"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "cpp".into(),
            grammar: Some(Grammar::git(
                "cpp",
                "https://github.com/tree-sitter/tree-sitter-cpp",
                "8b5b49eb196bec7040441bee33b2c9a4838d6967",
            )),
            file_types: files(
                &[
                    "cc", "hh", "c++", "cpp", "hpp", "h", "ipp", "tpp", "cxx", "hxx", "ixx", "txx",
                    "ino", "C", "H", "cu", "cuh", "cppm", "h++", "ii", "inl",
                ],
                &[".hpp.in", ".h.in"],
            ),
            injection_regex: Some("cpp".into()),
            queries: Queries {
                highlights: query!(highlights: "c", "cpp"),
                injections: query!(injections: "c", "cpp"),
                locals: query!(locals: "c", "cpp"),
                indents: query!(indents: "c", "cpp"),
                textobjects: query!(textobjects: "c", "cpp"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["clangd"]),
            ..blank()
        },
        LanguageConfig {
            name: "cross-config".into(),
            grammar: Some(toml_grammar()),
            file_types: files(&[], &["Cross.toml"]),
            injection_regex: Some("cross(-config)".into()),
            queries: Queries {
                highlights: query!(highlights: "toml", "cross-config"),
                injections: query!(injections: "cross-config"),
                textobjects: query!(textobjects: "toml", "cross-config"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["taplo", "tombi"]),
            ..blank()
        },
        LanguageConfig {
            name: "crystal".into(),
            grammar: Some(Grammar::git(
                "crystal",
                "https://github.com/crystal-lang-tools/tree-sitter-crystal",
                "50ca9e6fcfb16a2cbcad59203cfd8ad650e25c49",
            )),
            file_types: extensions(&["cr"]),
            queries: Queries {
                highlights: query!(highlights: "crystal"),
                injections: query!(injections: "crystal"),
                locals: query!(locals: "crystal"),
                indents: query!(indents: "crystal"),
                textobjects: query!(textobjects: "crystal"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["crystalline", "ameba-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "css".into(),
            grammar: Some(Grammar::git(
                "css",
                "https://github.com/tree-sitter/tree-sitter-css",
                "dda5cfc5722c429eaba1c910ca32c2c0c5bb1a3f",
            )),
            file_types: extensions(&["css"]),
            injection_regex: Some("css".into()),
            queries: Queries {
                highlights: query!(highlights: "css"),
                injections: query!(injections: "css"),
                indents: query!(indents: "css"),
                textobjects: query!(textobjects: "css"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["vscode-css-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "csv".into(),
            grammar: Some(Grammar::git(
                "csv",
                "https://github.com/weartist/rainbow-csv-tree-sitter",
                "d3dbf916446131417e4c2ea9eb8591b23b466d27",
            )),
            file_types: extensions(&["csv"]),
            queries: Queries { highlights: query!(highlights: "csv"), ..Queries::default() },
            ..blank()
        },
        LanguageConfig {
            name: "cue".into(),
            grammar: Some(Grammar::git(
                "cue",
                "https://github.com/eonpatapon/tree-sitter-cue",
                "8a5f273bfa281c66354da562f2307c2d394b6c81",
            )),
            file_types: extensions(&["cue"]),
            injection_regex: Some("cue".into()),
            queries: Queries { highlights: query!(highlights: "cue"), ..Queries::default() },
            indent: tabs(4),
            comment_tokens: strings(&["//"]),
            language_servers: strings(&["cuelsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "cylc".into(),
            grammar: Some(Grammar::git(
                "cylc",
                "https://github.com/elliotfontaine/tree-sitter-cylc",
                "6d1d81137112299324b526477ce1db989ab58fb8",
            )),
            file_types: files(&["cylc"], &["suite.rc"]),
            injection_regex: Some("cylc".into()),
            queries: Queries {
                highlights: query!(highlights: "cylc"),
                injections: query!(injections: "cylc"),
                indents: query!(indents: "cylc"),
                textobjects: query!(textobjects: "cylc"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "cython".into(),
            grammar: Some(Grammar::git(
                "cython",
                "https://github.com/b0o/tree-sitter-cython",
                "62f44f5e7e41dde03c5f0a05f035e293bcf2bcf8",
            )),
            file_types: extensions(&["pxd", "pxi", "pyx"]),
            queries: Queries {
                highlights: query!(highlights: "cython"),
                injections: query!(injections: "cython"),
                locals: query!(locals: "cython"),
                indents: query!(indents: "cython"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
    ]
}
