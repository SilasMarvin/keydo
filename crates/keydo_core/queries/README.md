# Bundled queries

These started as Helix's `runtime/queries` at `ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4`, except
`lean/`, which is Keydo's own. They are ours to edit. Only the kinds Keydo reads are here.

A query is written against its grammar's node names, so change it together with the commit
[the language's definition](../src/syntax/config/bundled/mod.rs) pins. `mise run grammars check NAME`
compiles it against that commit.

`; inherits:` lines do nothing in Keydo. Which files make up a language's query, and in what order,
is written in the definition. Directories starting with `_`, and `ecma`, are parts for other
languages rather than languages themselves.

A language's indent and text object queries are the queries its `indents.scm` or `textobjects.scm`
inherits, each assembled the same way, then the file itself; a test checks every definition against
that. Its `comment_tokens` are `comment-token` or `comment-tokens` in Helix's `languages.toml`, and
its `block_comment_tokens` are `block-comment-tokens`, in order, except that PHP puts `/*` first, and
Lua and Teal also close a block with `]]`.

Text object queries capture `function`, `class`, `parameter`, `comment`, `test`, `entry` and
`xml-element`, each with `.inside`, `.around` or `.movement`. Nodes captured together in one match are
one object. Predicates that only Neovim reads, such as `#offset!`, are errors.

`quarto/` and `rmarkdown/` indent queries only inherit Markdown's, which Helix does not have, so
those languages have no indent query.
