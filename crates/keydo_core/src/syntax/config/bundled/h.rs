use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::gotmpl_grammar;
use crate::syntax::config::bundled::hcl_grammar;
use crate::syntax::config::bundled::html_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::scheme_grammar;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "hare".into(),
            grammar: Some(Grammar::git(
                "hare",
                "https://git.sr.ht/~ecs/tree-sitter-hare",
                "07035a248943575444aa0b893ffe306e1444c0ab",
            )),
            file_types: extensions(&["ha"]),
            injection_regex: Some("hare".into()),
            queries: Queries {
                highlights: query!(highlights: "hare"),
                injections: query!(injections: "hare"),
                locals: query!(locals: "hare"),
                textobjects: query!(textobjects: "hare"),
                ..Queries::default()
            },
            indent: tabs(8),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "haskell".into(),
            grammar: Some(Grammar::git(
                "haskell",
                "https://github.com/tree-sitter/tree-sitter-haskell",
                "97288e585b0bd44199720280d067fa35bacd81ff",
            )),
            file_types: extensions(&["hs", "hs-boot", "hsc"]),
            shebangs: strings(&["runhaskell", "stack"]),
            injection_regex: Some("hs|haskell".into()),
            queries: Queries {
                highlights: query!(highlights: "haskell"),
                injections: query!(injections: "haskell"),
                locals: query!(locals: "haskell"),
                textobjects: query!(textobjects: "haskell"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("{-", "-}")]),
            language_servers: strings(&["haskell-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "haskell-literate".into(),
            grammar: Some(Grammar::git(
                "haskell-literate",
                "https://github.com/LaurentRDC/tree-sitter-haskell-literate",
                "8ad7bd1b1595f4cc1a4ccc775d4a3c460f43a596",
            )),
            file_types: extensions(&["lhs"]),
            injection_regex: Some("lhs".into()),
            queries: Queries {
                highlights: query!(highlights: "haskell-literate"),
                injections: query!(injections: "haskell-literate"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            block_comment_tokens: blocks(&[("{-", "-}")]),
            language_servers: strings(&["haskell-language-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "haskell-persistent".into(),
            grammar: Some(Grammar::git(
                "haskell-persistent",
                "https://github.com/MercuryTechnologies/tree-sitter-haskell-persistent",
                "58a6ccfd56d9f1de8fb9f77e6c42151f8f0d0f3d",
            )),
            file_types: extensions(&["persistentmodels"]),
            queries: Queries {
                highlights: query!(highlights: "haskell-persistent"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["--"]),
            ..blank()
        },
        LanguageConfig {
            name: "haxe".into(),
            grammar: Some(Grammar::git(
                "haxe",
                "https://github.com/vantreeseba/tree-sitter-haxe",
                "f2a2394d9ca7a6099f78d8b0d178530e7c9a8e26",
            )),
            file_types: extensions(&["hx"]),
            injection_regex: Some("hx|haxe".into()),
            queries: Queries {
                highlights: query!(highlights: "haxe"),
                injections: query!(injections: "haxe"),
                locals: query!(locals: "haxe"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//", "///"]),
            block_comment_tokens: blocks(&[("/*", "*/"), ("/**", "*/")]),
            ..blank()
        },
        LanguageConfig {
            name: "hcl".into(),
            grammar: Some(hcl_grammar()),
            file_types: extensions(&["hcl", "tf", "nomad"]),
            injection_regex: Some("(hcl|tf|nomad)".into()),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_id: Some("terraform".into()),
            queries: Queries {
                highlights: query!(highlights: "hcl"),
                injections: query!(injections: "hcl"),
                indents: query!(indents: "hcl"),
                textobjects: query!(textobjects: "hcl"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["terraform-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "hdl".into(),
            grammar: Some(Grammar::git(
                "hdl",
                "https://github.com/quantonganh/tree-sitter-hdl",
                "2199fdf1d302100a53002ea2cf540999119836a0",
            )),
            file_types: extensions(&["hdl"]),
            injection_regex: Some("hdl".into()),
            queries: Queries {
                highlights: query!(highlights: "hdl"),
                locals: query!(locals: "hdl"),
                ..Queries::default()
            },
            indent: spaces(4),
            language_servers: strings(&["hdls"]),
            ..blank()
        },
        LanguageConfig {
            name: "heex".into(),
            grammar: Some(Grammar::git(
                "heex",
                "https://github.com/phoenixframework/tree-sitter-heex",
                "f6b83f305a755cd49cf5f6a66b2b789be93dc7b9",
            )),
            file_types: extensions(&["heex"]),
            injection_regex: Some("heex".into()),
            queries: Queries {
                highlights: query!(highlights: "heex"),
                injections: query!(injections: "heex"),
                textobjects: query!(textobjects: "heex"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_servers: strings(&["elixir-ls", "expert"]),
            ..blank()
        },
        LanguageConfig {
            name: "helm".into(),
            grammar: Some(gotmpl_grammar()),
            file_types: files(
                &[],
                &["templates/*.yaml", "templates/*.yml", "templates/_*.tpl", "templates/NOTES.txt"],
            ),
            queries: Queries {
                highlights: query!(highlights: "gotmpl", "helm"),
                injections: query!(injections: "gotmpl", "helm"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["helm_ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "hocon".into(),
            grammar: Some(Grammar::git(
                "hocon",
                "https://github.com/antosha417/tree-sitter-hocon",
                "c390f10519ae69fdb03b3e5764f5592fb6924bcc",
            )),
            file_types: files(
                &[],
                &["**/src/*/resources/**/*.conf", "*scalafmt*.conf", "*scalafix*.conf"],
            ),
            queries: Queries {
                highlights: query!(highlights: "hocon"),
                indents: query!(indents: "hocon"),
                textobjects: query!(textobjects: "hocon"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "hoon".into(),
            grammar: Some(Grammar::git(
                "hoon",
                "https://github.com/urbit-pilled/tree-sitter-hoon",
                "1545137aadcc63660c47db9ad98d02fa602655d0",
            )),
            file_types: extensions(&["hoon"]),
            injection_regex: Some("hoon".into()),
            queries: Queries { highlights: query!(highlights: "hoon"), ..Queries::default() },
            indent: spaces(2),
            comment_tokens: strings(&["::"]),
            ..blank()
        },
        LanguageConfig {
            name: "hosts".into(),
            grammar: Some(Grammar::git(
                "hosts",
                "https://github.com/ath3/tree-sitter-hosts",
                "301b9379ce7dfc8bdbe2c2699a6887dcb73953f9",
            )),
            file_types: files(&[], &["hosts"]),
            queries: Queries { highlights: query!(highlights: "hosts"), ..Queries::default() },
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "html".into(),
            grammar: Some(html_grammar()),
            file_types: extensions(&[
                "html", "htm", "shtml", "xhtml", "xht", "jsp", "asp", "aspx", "jshtm", "volt",
                "rhtml", "cshtml",
            ]),
            injection_regex: Some("html".into()),
            queries: Queries {
                highlights: query!(highlights: "html"),
                injections: query!(injections: "html"),
                indents: query!(indents: "html"),
                textobjects: query!(textobjects: "html"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_servers: strings(&["vscode-html-language-server", "superhtml"]),
            ..blank()
        },
        LanguageConfig {
            name: "htmldjango".into(),
            grammar: Some(Grammar::git(
                "htmldjango",
                "https://github.com/interdependence/tree-sitter-htmldjango",
                "a10318892603d9a0b925df7cc7771a840304b997",
            )),
            injection_regex: Some("htmldjango".into()),
            queries: Queries {
                highlights: query!(highlights: "htmldjango"),
                injections: query!(injections: "htmldjango"),
                ..Queries::default()
            },
            language_servers: strings(&["djlsp", "vscode-html-language-server", "superhtml"]),
            ..blank()
        },
        LanguageConfig {
            name: "hurl".into(),
            grammar: Some(Grammar::git(
                "hurl",
                "https://github.com/pfeiferj/tree-sitter-hurl",
                "597efbd7ce9a814bb058f48eabd055b1d1e12145",
            )),
            file_types: extensions(&["hurl"]),
            injection_regex: Some("hurl".into()),
            queries: Queries {
                highlights: query!(highlights: "hurl"),
                injections: query!(injections: "hurl"),
                indents: query!(indents: "hurl"),
                textobjects: query!(textobjects: "hurl"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "hy".into(),
            grammar: Some(scheme_grammar()),
            file_types: extensions(&["hy"]),
            queries: Queries {
                highlights: query!(highlights: "scheme", "hy"),
                ..Queries::default()
            },
            indent: spaces(1),
            comment_tokens: strings(&[";"]),
            language_servers: strings(&["hyuga"]),
            ..blank()
        },
        LanguageConfig {
            name: "hyprlang".into(),
            grammar: Some(Grammar::git(
                "hyprlang",
                "https://github.com/tree-sitter-grammars/tree-sitter-hyprlang",
                "27af9b74acf89fa6bed4fb8cb8631994fcb2e6f3",
            )),
            file_types: files(&[], &["hypr/*.conf"]),
            queries: Queries {
                highlights: query!(highlights: "hyprlang"),
                injections: query!(injections: "hyprlang"),
                indents: query!(indents: "hyprlang"),
                ..Queries::default()
            },
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["hyprls"]),
            ..blank()
        },
    ]
}
