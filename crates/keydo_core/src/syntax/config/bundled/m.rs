use crate::syntax::EditorConfigOverride;
use crate::syntax::FormatConfigOverride;
use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::markdown_grammar;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::tabs;
use crate::syntax::config::bundled::toml_grammar;
use crate::syntax::config::bundled::xml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "mail".into(),
            grammar: Some(Grammar::git(
                "mail",
                "https://codeberg.org/ficd/tree-sitter-mail",
                "5eddbfdbec4c893182c79047499901c196332e78",
            )),
            file_types: extensions(&["eml"]),
            injection_regex: Some("mail|eml|email".into()),
            queries: Queries {
                highlights: query!(highlights: "mail"),
                textobjects: query!(textobjects: "mail"),
                ..Queries::default()
            },
            ..blank()
        },
        LanguageConfig {
            name: "make".into(),
            grammar: Some(Grammar::git(
                "make",
                "https://github.com/alemuller/tree-sitter-make",
                "a4b9187417d6be349ee5fd4b6e77b4172c6827dd",
            )),
            file_types: files(
                &["make", "mk", "mak"],
                &["Makefile", "makefile", "GNUmakefile", "OCamlMakefile"],
            ),
            shebangs: strings(&["make", "gmake"]),
            injection_regex: Some("(make|makefile|Makefile|mk)".into()),
            queries: Queries {
                highlights: query!(highlights: "make"),
                injections: query!(injections: "make"),
                indents: query!(indents: "make"),
                ..Queries::default()
            },
            indent: tabs(4),
            comment_tokens: strings(&["#"]),
            ..blank()
        },
        LanguageConfig {
            name: "markdoc".into(),
            grammar: Some(Grammar::git(
                "markdoc",
                "https://github.com/markdoc-extra/tree-sitter-markdoc",
                "e4211fe541a13350275e4684de79adfebe9a91f8",
            )),
            file_types: extensions(&["mdoc"]),
            queries: Queries {
                highlights: query!(highlights: "markdoc"),
                injections: query!(injections: "markdoc"),
                ..Queries::default()
            },
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            language_servers: strings(&["markdoc-ls"]),
            ..blank()
        },
        LanguageConfig {
            name: "markdown".into(),
            grammar: Some(markdown_grammar()),
            file_types: files(
                &[
                    "md", "livemd", "markdown", "mdx", "mkd", "mkdn", "mdwn", "mdown", "markdn",
                    "mdtxt", "mdtext", "workbook",
                ],
                &["PULLREQ_EDITMSG"],
            ),
            injection_regex: Some("md|markdown".into()),
            queries: Queries {
                highlights: query!(highlights: "markdown"),
                injections: query!(injections: "markdown"),
                ..Queries::default()
            },
            // Trailing spaces are hard line breaks.
            editor: EditorConfigOverride {
                format: FormatConfigOverride {
                    trim_trailing_whitespace: Some(false),
                    ..FormatConfigOverride::default()
                },
                ..EditorConfigOverride::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            quote_tokens: strings(&[">"]),
            language_servers: strings(&["marksman", "markdown-oxide", "rumdl"]),
            ..blank()
        },
        LanguageConfig {
            name: "markdown-rustdoc".into(),
            grammar: Some(markdown_grammar()),
            injection_regex: Some("markdown-rustdoc".into()),
            queries: Queries {
                highlights: query!(highlights: "markdown", "markdown-rustdoc"),
                injections: query!(injections: "markdown", "markdown-rustdoc"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            ..blank()
        },
        LanguageConfig {
            name: "markdown.inline".into(),
            grammar: Some(
                Grammar::git(
                    "markdown_inline",
                    "https://github.com/tree-sitter-grammars/tree-sitter-markdown",
                    "f969cd3ae3f9fbd4e43205431d0ae286014c05b5",
                )
                .subpath("tree-sitter-markdown-inline"),
            ),
            injection_regex: Some(r"markdown\.inline".into()),
            queries: Queries {
                highlights: query!(highlights: "markdown.inline"),
                injections: query!(injections: "markdown.inline"),
                ..Queries::default()
            },
            ..blank()
        },
        LanguageConfig {
            name: "matlab".into(),
            grammar: Some(Grammar::git(
                "matlab",
                "https://github.com/acristoffers/tree-sitter-matlab",
                "c2390a59016f74e7d5f75ef09510768b4f30217e",
            )),
            file_types: extensions(&["m"]),
            shebangs: strings(&["octave-cli", "matlab"]),
            queries: Queries {
                highlights: query!(highlights: "matlab"),
                injections: query!(injections: "matlab"),
                locals: query!(locals: "matlab"),
                indents: query!(indents: "matlab"),
                textobjects: query!(textobjects: "matlab"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["%"]),
            ..blank()
        },
        LanguageConfig {
            name: "mermaid".into(),
            grammar: Some(Grammar::git(
                "mermaid",
                "https://github.com/monaqa/tree-sitter-mermaid",
                "d787c66276e7e95899230539f556e8b83ee16f6d",
            )),
            file_types: extensions(&["mermaid", "mmd"]),
            injection_regex: Some("mermaid".into()),
            queries: Queries { highlights: query!(highlights: "mermaid"), ..Queries::default() },
            indent: spaces(4),
            comment_tokens: strings(&["%%"]),
            ..blank()
        },
        LanguageConfig {
            name: "meson".into(),
            grammar: Some(Grammar::git(
                "meson",
                "https://github.com/tree-sitter-grammars/tree-sitter-meson",
                "c84f3540624b81fc44067030afce2ff78d6ede05",
            )),
            file_types: files(&[], &["meson.build", "meson.options", "meson_options.txt"]),
            injection_regex: Some("meson".into()),
            queries: Queries {
                highlights: query!(highlights: "meson"),
                injections: query!(injections: "meson"),
                indents: query!(indents: "meson"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["mesonlsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "metamath".into(),
            grammar: Some(Grammar::git(
                "metamath",
                "https://git.sr.ht/~m4dh0rs3/tree-sitter-metamath",
                "d6a57b0ddb4feba4a88f8cbb2f497b718e0c5c1d",
            )),
            file_types: extensions(&["mm"]),
            injection_regex: Some("mm|metamath".into()),
            queries: Queries {
                highlights: query!(highlights: "metamath"),
                locals: query!(locals: "metamath"),
                ..Queries::default()
            },
            editor: EditorConfigOverride {
                text_width: Some(80),
                ..EditorConfigOverride::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("$(", "$)")]),
            language_servers: strings(&["mm-lsp-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "mint".into(),
            file_types: extensions(&["mint"]),
            injection_regex: Some("mint".into()),
            indent: spaces(2),
            comment_tokens: strings(&["//"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["mint"]),
            ..blank()
        },
        LanguageConfig {
            name: "miseconfig".into(),
            grammar: Some(toml_grammar()),
            file_types: files(
                &[],
                &[
                    "mise.toml",
                    ".mise.toml",
                    "mise.*.toml",
                    ".mise.*.toml",
                    "mise/config.toml",
                    ".mise/config.toml",
                    ".config/mise.toml",
                    ".config/mise/conf.d/*.toml",
                ],
            ),
            injection_regex: Some("miseconfig".into()),
            queries: Queries {
                highlights: query!(highlights: "toml", "miseconfig"),
                injections: query!(injections: "toml", "miseconfig"),
                indents: query!(indents: "toml", "miseconfig"),
                textobjects: query!(textobjects: "toml", "miseconfig"),
                ..Queries::default()
            },
            indent: spaces(2),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["taplo", "tombi"]),
            ..blank()
        },
        LanguageConfig {
            name: "mojo".into(),
            grammar: Some(Grammar::git(
                "mojo",
                "https://github.com/lsh/tree-sitter-mojo",
                "3d7c53b8038f9ebbb57cd2e61296180aa5c1cf64",
            )),
            file_types: extensions(&["mojo", "🔥"]),
            injection_regex: Some("mojo".into()),
            queries: Queries {
                highlights: query!(highlights: "mojo"),
                injections: query!(injections: "python", "mojo"),
                locals: query!(locals: "python", "mojo"),
                indents: query!(indents: "python", "mojo"),
                textobjects: query!(textobjects: "python", "mojo"),
            },
            indent: spaces(4),
            comment_tokens: strings(&["#"]),
            language_servers: strings(&["mojo-lsp-server"]),
            ..blank()
        },
        LanguageConfig {
            name: "moonbit".into(),
            grammar: Some(Grammar::git(
                "moonbit",
                "https://github.com/moonbitlang/tree-sitter-moonbit",
                "36191d7fe4ec4298c8c1f251af6a82939f8e9a67",
            )),
            file_types: extensions(&["mbt", "mbti"]),
            injection_regex: Some("moonbit|mbt".into()),
            queries: Queries {
                highlights: query!(highlights: "moonbit"),
                injections: query!(injections: "moonbit"),
                locals: query!(locals: "moonbit"),
                indents: query!(indents: "moonbit"),
                textobjects: query!(textobjects: "moonbit"),
            },
            indent: spaces(2),
            comment_tokens: strings(&["//", "///"]),
            block_comment_tokens: blocks(&[("/*", "*/")]),
            language_servers: strings(&["moonbit-lsp"]),
            ..blank()
        },
        LanguageConfig {
            name: "move".into(),
            grammar: Some(Grammar::git(
                "move",
                "https://github.com/tzakian/tree-sitter-move",
                "8bc0d1692caa8763fef54d48068238d9bf3c0264",
            )),
            file_types: extensions(&["move"]),
            injection_regex: Some("move".into()),
            queries: Queries {
                highlights: query!(highlights: "move"),
                indents: query!(indents: "move"),
                ..Queries::default()
            },
            indent: spaces(4),
            comment_tokens: strings(&["//"]),
            ..blank()
        },
        LanguageConfig {
            name: "msbuild".into(),
            grammar: Some(xml_grammar()),
            file_types: extensions(&["proj", "vbproj", "csproj", "fsproj", "targets", "props"]),
            injection_regex: Some("msbuild".into()),
            queries: Queries {
                highlights: query!(highlights: "xml", "msbuild"),
                injections: query!(injections: "xml", "msbuild"),
                indents: query!(indents: "xml", "msbuild"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            ..blank()
        },
    ]
}
