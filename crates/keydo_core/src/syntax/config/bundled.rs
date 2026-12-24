//! The languages every editor starts with, by first letter.
//!
//! Most are ported from Helix's `languages.toml` and `runtime/queries`, as of
//! `ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4`.

use crate::indent::IndentSettings;
use crate::indent::IndentStyle;
use crate::indent::IndentWidth;
use crate::indent::TabWidth;
use crate::syntax::EditorConfigOverride;
use crate::syntax::config::BlockComment;
use crate::syntax::config::FileType;
use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;

mod a;
mod b;
mod c;
mod d;
mod e;
mod f;
mod g;
mod h;
mod i;
mod j;
mod k;
mod l;
mod m;
mod n;
mod o;
mod p;
mod q;
mod r;
mod s;
mod t;
mod u;
mod v;
mod w;
mod x;
mod y;
mod z;

/// One kind of query from each of these directories, in order: what a language builds on comes
/// before its own.
macro_rules! query {
    ($kind:ident: $($language:literal),+) => {
        concat!($(
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"), "/queries/", $language, "/", stringify!($kind), ".scm"
            )),
            "\n",
        )+)
        .into()
    };
}
use query;

pub(super) fn languages() -> Vec<LanguageConfig> {
    [
        a::languages(),
        b::languages(),
        c::languages(),
        d::languages(),
        e::languages(),
        f::languages(),
        g::languages(),
        h::languages(),
        i::languages(),
        j::languages(),
        k::languages(),
        l::languages(),
        m::languages(),
        n::languages(),
        o::languages(),
        p::languages(),
        q::languages(),
        r::languages(),
        s::languages(),
        t::languages(),
        u::languages(),
        v::languages(),
        w::languages(),
        x::languages(),
        y::languages(),
        z::languages(),
    ]
    .concat()
}

/// A language to fill in.
fn blank() -> LanguageConfig {
    LanguageConfig::new("")
}

fn strings(all: &[&str]) -> Vec<String> {
    all.iter().map(ToString::to_string).collect()
}

fn blocks(all: &[(&str, &str)]) -> Vec<BlockComment> {
    all.iter().map(|(open, close)| BlockComment::new(*open, *close)).collect()
}

fn extensions(extensions: &[&str]) -> Vec<FileType> {
    files(extensions, &[])
}

fn files(extensions: &[&str], globs: &[&str]) -> Vec<FileType> {
    let extensions = extensions.iter().map(|extension| FileType::from(*extension));
    let globs = globs.iter().map(|glob| FileType::Glob(glob.to_string()));
    extensions.chain(globs).collect()
}

/// Levels of `width` spaces, leaving the tab width to the editor.
fn spaces(width: u8) -> IndentSettings {
    IndentStyle::Spaces(IndentWidth::new(width).expect("1 to 16")).into()
}

/// Levels of tabs drawn `width` columns wide.
fn tabs(width: u8) -> IndentSettings {
    let mut tabs = IndentSettings::from(IndentStyle::Tabs);
    tabs.tab_width = TabWidth::new(width);
    tabs
}

fn bash_grammar() -> Grammar {
    Grammar::git(
        "bash",
        "https://github.com/tree-sitter/tree-sitter-bash",
        "a06c2e4415e9bc0346c6b86d401879ffb44058f7",
    )
}

fn embedded_template_grammar() -> Grammar {
    Grammar::git(
        "embedded-template",
        "https://github.com/tree-sitter/tree-sitter-embedded-template",
        "c70c1de07dedd532089c0c90835c8ed9fa694f5c",
    )
}

fn gitcommit_grammar() -> Grammar {
    Grammar::git(
        "gitcommit",
        "https://github.com/gbprod/tree-sitter-gitcommit",
        "49715a9e6f19ce3d33b875aacdd6ad8ddaee0ffe",
    )
}

fn gotmpl_grammar() -> Grammar {
    Grammar::git(
        "gotmpl",
        "https://github.com/ngalaiko/tree-sitter-go-template",
        "aa71f63de226c5592dfbfc1f29949522d7c95fac",
    )
}

fn hcl_grammar() -> Grammar {
    Grammar::git(
        "hcl",
        "https://github.com/tree-sitter-grammars/tree-sitter-hcl",
        "64ad62785d442eb4d45df3a1764962dafd5bc98b",
    )
}

fn html_grammar() -> Grammar {
    Grammar::git(
        "html",
        "https://github.com/tree-sitter/tree-sitter-html",
        "73a3947324f6efddf9e17c0ea58d454843590cc0",
    )
}

fn ini_grammar() -> Grammar {
    Grammar::git(
        "ini",
        "https://github.com/justinmk/tree-sitter-ini",
        "e4018b5176132b4f3c5d6e61cea383f42288d0f5",
    )
}

fn javascript_grammar() -> Grammar {
    Grammar::git(
        "javascript",
        "https://github.com/tree-sitter/tree-sitter-javascript",
        "58404d8cf191d69f2674a8fd507bd5776f46cb11",
    )
}

fn jinja2_grammar() -> Grammar {
    Grammar::git(
        "jinja2",
        "https://github.com/varpeti/tree-sitter-jinja2",
        "a533cd3c33aea6acb0f9bf9a56f35dcfe6a8eb53",
    )
}

fn json_grammar() -> Grammar {
    Grammar::git(
        "json",
        "https://github.com/tree-sitter/tree-sitter-json",
        "001c28d7a29832b06b0e831ec77845553c89b56d",
    )
}

fn markdown_grammar() -> Grammar {
    Grammar::git(
        "markdown",
        "https://github.com/tree-sitter-grammars/tree-sitter-markdown",
        "f969cd3ae3f9fbd4e43205431d0ae286014c05b5",
    )
    .subpath("tree-sitter-markdown")
}

fn python_grammar() -> Grammar {
    Grammar::git(
        "python",
        "https://github.com/tree-sitter/tree-sitter-python",
        "293fdc02038ee2bf0e2e206711b69c90ac0d413f",
    )
}

fn rust_grammar() -> Grammar {
    Grammar::git(
        "rust",
        "https://github.com/tree-sitter/tree-sitter-rust",
        "77a3747266f4d621d0757825e6b11edcbf991ca5",
    )
}

fn scheme_grammar() -> Grammar {
    Grammar::git(
        "scheme",
        "https://github.com/6cdh/tree-sitter-scheme",
        "c6cb7c7d7a04b3f5d999c28e2e9c0c31b2d50ece",
    )
}

fn toml_grammar() -> Grammar {
    Grammar::git(
        "toml",
        "https://github.com/tree-sitter-grammars/tree-sitter-toml",
        "64b56832c2cffe41758f28e05c756a3a98d16f41",
    )
}

fn xml_grammar() -> Grammar {
    Grammar::git(
        "xml",
        "https://github.com/RenjiSann/tree-sitter-xml",
        "48a7c2b6fb9d515577e115e6788937e837815651",
    )
}

fn yaml_grammar() -> Grammar {
    Grammar::git(
        "yaml",
        "https://github.com/ikatyang/tree-sitter-yaml",
        "0e36bed171768908f331ff7dff9d956bae016efb",
    )
}

/// Keydo's own, for the queries and grammar `keydo_lean` is written against.
fn lean() -> LanguageConfig {
    LanguageConfig {
        name: "lean".into(),
        grammar: Some(Grammar::git(
            "lean",
            "https://github.com/Julian/tree-sitter-lean",
            "0d28e5d6e8c4755f5df7ef9bde3b6ec6f59fae94",
        )),
        file_types: extensions(&["lean"]),
        queries: Queries {
            highlights: query!(highlights: "lean"),
            injections: query!(injections: "lean"),
            locals: query!(locals: "lean"),
            indents: query!(indents: "lean"),
            ..Queries::default()
        },
        editor: EditorConfigOverride { text_width: Some(100), ..EditorConfigOverride::default() },
        indent: spaces(2),
        comment_tokens: strings(&["--"]),
        block_comment_tokens: blocks(&[("/-", "-/")]),
        language_servers: strings(&["lean"]),
        ..blank()
    }
}
