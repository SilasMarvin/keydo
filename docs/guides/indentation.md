# Indentation

Keydo indents new lines as you type them. It reads each language's tree-sitter indent query, a
port of Helix's, and it follows the style a file already uses.

## How a buffer is indented

A buffer's indentation has three parts: the style (tabs or spaces), the width of a level of spaces,
and the width a tab is drawn at. Keydo takes each part from the first of these sources that sets
it:

1. The style you set for the buffer with `set_indent_style`.
2. The `.editorconfig` files that apply to the file.
3. The style the file's text already uses.
4. The language's `indent`.
5. The editor's default, `editor.indentation` in your config.

Each part is decided on its own. A `.editorconfig` with `indent_style = space` and no
`indent_size` takes the width from the next source that gives one: the file's own, else the
language's.

### `.editorconfig`

Keydo follows the [EditorConfig spec](https://spec.editorconfig.org/), matching section globs as
Helix does, and reads these properties:

- `indent_style`
- `indent_size`
- `tab_width`
- `end_of_line`
- `charset`

It searches from the file's directory upward and stops at a file with `root = true`. When a file
moves, for example through a rename, it takes its indentation from the `.editorconfig` at the new
location.

### Languages

The bundled languages set a style and a width, and leave the tab width to the editor. Change a
language's in your editor's `src/main.rs`, as [Changing languages and
themes](languages-and-themes.md) describes:

```rust
use keydo_core::indent::IndentKind;
use keydo_core::indent::TabWidth;
use keydo_core::syntax::config::LanguageConfig;

let python = builder.catalog_mut::<LanguageConfig>().get_mut("python")?;
python.indent.kind = Some(IndentKind::Tabs);
python.indent.tab_width = TabWidth::new(8);
python.comment_tokens = vec!["#".into()];
```

`indent` has three parts, each `None` to leave it to the editor:

- `kind` is tabs or spaces.
- `indent_width` is the columns in a level of spaces, from 1 to 16.
- `tab_width` is the columns a tab is drawn at, from 1 to 16.

The language's indent query is `queries.indents`. `comment_tokens` are the tokens that start a
line comment, which Enter continues, joining lines removes and `toggle_comments` toggles.
`block_comment_tokens` are the pairs of tokens around a block comment, for toggling. The first of
each is the one put in. `quote_tokens` are the markers
that open a line of a block quote, like Markdown's `>`, which Enter continues inside a quote.

### The editor's default

Set the default in your config's `main.rs`:

```rust
use keydo_core::indent::Indentation;
use keydo_core::indent::TabWidth;

config.editor.indentation = Indentation::tabs(TabWidth::new(8).expect("1 to 16"));
```

## New lines

Enter, and opening a line below or above, give the new line the indentation the language's indent
query computes. Three `editor.indent_heuristic` values choose how:

- `Hybrid`, the default, shifts the indentation of a nearby line by what the query computes, so
  code indented its own way keeps its indentation.
- `TreeSitter` uses what the query computes.
- `Simple` copies the indentation of the line the cursor is on.

The bundled languages that Helix gives an indent query use it unchanged, and Lean uses Keydo's
own. A language without
one, such as Markdown, falls back to `Simple`. A line inside an embedded language,
such as a Rust block in Markdown, uses the embedded language's query.

### Indent queries

An indent query follows [Helix's format](https://docs.helix-editor.com/guides/indent.html), with
these captures:

- `@indent` adds a level to the lines inside the captured node; scopes that open on one line
  count once. `@outdent` takes a level off the line the captured token begins. `@indent.always`
  and `@outdent.always` count every time.
- `@align` lines continuation lines up with the `@anchor` in the same match.
- `@extend` extends a node over the lines that follow it while they are indented further;
  `@extend.prevent-once` stops that for one node.
- `@opaque` marks a node, such as a multi-line string, whose inner lines keep the indentation they
  have.

Other captures, like `@first`, do nothing but feed predicates. Besides tree-sitter's `#eq?`,
`#match?` and their negations, the predicates are `#not-kind-eq?`, `#same-line?`,
`#not-same-line?`, `#one-line?` and `#not-one-line?`; every predicate of a pattern must hold. The
one property is `(#set! "scope" "header")`: the scope of an `@indent` then opens on its parent's
first line, so the first line of a body without braces, such as Python's after `if x:`, is inside
it. Any other scope, like the `"tail"` and `"all"` of older Helix queries, does not compile;
`kdc --health` reports it.

With `editor.continue_comments` on, a new line opened from a line comment starts with the
comment's token. The `set_continue_comments` action switches it while the editor runs.

## Actions

These live in `keydo_core_actions`:

- `insert_tab` inserts one level of indentation. With spaces, the first level reaches the next
  multiple of the width.
- `smart_tab` moves past the end of the syntax node the cursor is in when the cursor is after text
  on its line and the buffer has a syntax tree, and inserts a level otherwise.
- `reindent_selection` gives every line the selection touches the indentation its language's
  indent query computes.
- `set_indent_style` takes `tabs`, a number of spaces, or `auto` to go back to what the buffer was
  detected or configured to use. Without an argument it shows the current style.
- `set_continue_comments` turns comment continuation on or off.

`keydo_helix_movement` binds them as Helix does:

| Mode           | Key         | Action                                   |
| -------------- | ----------- | ---------------------------------------- |
| Insert         | `Tab`       | `smart_tab`                              |
| Insert         | `Shift+Tab` | `insert_tab`                             |
| Normal, Select | `=`         | `reindent_selection`                     |
| Normal, Select | `J`         | Join lines                               |
| Normal, Select | `Alt+J`     | Join lines, selecting the spaces between |
| Normal, Select | `Alt+e`     | Move to the end of the parent node       |
| Normal, Select | `Alt+b`     | Move to the start of the parent node     |

A line that holds only the indentation Enter, `o`, `O`, `A`, `I` or `c` put in, which you have
only deleted from since, is emptied when you leave the mode you were typing in, joining your last
undo step, or when you type somewhere else, in that edit's undo step. Moving off the line and
back keeps it. Leaving the mode right after a save keeps it, so the buffer stays saved; after
another window's edit it always stays.
