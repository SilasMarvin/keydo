use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![LanguageConfig {
        name: "zig".into(),
        grammar: Some(Grammar::git(
            "zig",
            "https://github.com/tree-sitter-grammars/tree-sitter-zig",
            "6479aa13f32f701c383083d8b28360ebd682fb7d",
        )),
        file_types: extensions(&["zig", "zon"]),
        injection_regex: Some("zig".into()),
        queries: Queries {
            highlights: query!(highlights: "zig"),
            injections: query!(injections: "zig"),
            locals: query!(locals: "zig"),
            indents: query!(indents: "zig"),
            textobjects: query!(textobjects: "zig"),
        },
        indent: spaces(4),
        comment_tokens: strings(&["//", "///", "//!"]),
        language_servers: strings(&["zls"]),
        ..blank()
    }]
}
