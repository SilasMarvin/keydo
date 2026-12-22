# Bundled queries

These are Helix's `runtime/queries`, unchanged so that a newer version can be compared with
`diff -r`. `lean/` is Keydo's own. Only the kinds Keydo
reads are here. The languages named by the injections of `llvm-mir-yaml/` and `xwiki/` are corrected.

`; inherits:` lines do nothing in Keydo. Which files make up a language's query, and in what order,
is written in [the language's definition](../src/syntax/config/bundled.rs). Directories starting
with `_`, and `ecma`, are parts for other languages rather than languages themselves.

A language's indent query is the queries its `indents.scm` inherits, each assembled the same way,
then the file itself; a test checks every definition against that. Its `comment_tokens` are
`comment-token` or `comment-tokens` in Helix's `languages.toml`, in order.

`quarto/` and `rmarkdown/` indent queries only inherit Markdown's, which Helix does not have, so
those languages have no indent query.
