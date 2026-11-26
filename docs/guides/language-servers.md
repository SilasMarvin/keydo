# Configuring a Language Server

A language server gives you diagnostics, goto definition, references, hover, rename and symbol
search. Which server runs for which language is read from `languages.toml`.

## Where the configuration lives

The editor ships a built-in `languages.toml` and merges your own over it. Yours goes in the
editor's config directory, next to your other configuration:

- macOS: `~/Library/Application Support/com.keydo.keydo/languages.toml`
- Linux: `~/.config/keydo/languages.toml`

That is `keydo_loader::config::config_dir()`, the same directory `kdc --install --config` writes
to.

## Attaching a server to a language

Two pieces: the language says which servers it wants, and each server says how to start.

```toml
[[language]]
name = "python"
language-servers = ["pyright"]

[language-server.pyright]
command = "pyright-langserver"
args = ["--stdio"]
roots = ["pyproject.toml", "setup.py", ".git"]
```

- **`command`** is the binary, found on your `PATH`. It has to be installed separately; the editor
  never downloads one.
- **`args`** are passed as given. Most servers need a flag to speak over stdin and stdout.
- **`roots`** are the files that mark a project. The editor searches upward from the file being
  opened and starts the server in the first directory holding one of them, falling back to the
  workspace root.
- **`config`** is a table handed to the server at startup as its `initializationOptions`. What
  belongs in it is the server's own business; see its documentation.

```toml
[language-server.rust-analyzer.config]
check = { command = "clippy" }
```

## When more than one server is listed

A language may list several, and each gets the file: two servers both publish diagnostics, and you
see both sets. For everything else — goto definition, hover, references, rename, symbols, code
actions — only one server answers: the first in the list that offers the feature. List the one you
want answering first.

Rename and formatting are one-server operations by nature. The rest are not, and answering from one
server is a current limitation rather than a design: a linter listed after a type checker still
publishes its diagnostics, but its code actions — the quickfixes it was installed for — are never
offered, and nothing reports it. Until that changes, a server whose code actions you want has to
come first in the list.

## Merging with the built-in configuration

The merge is by name for `[[language]]` and `[language-server.*]` tables, so adding a server for a
language the editor already knows leaves the rest of that language alone. Plain arrays are
replaced whole, not appended: writing `file_types` for a language you did not define from scratch
replaces the built-in list rather than adding to it.

## Semantic highlighting

A server that offers semantic tokens colours what it knows each name to be: a parameter, a field,
a tactic, a type. Its colours are merged into the grammar's rather than painted over them. A
definite answer (a struct, a parameter, an enum variant) replaces the grammar's guess. A broad one
(a keyword, a variable, a function) gives way where the grammar already says as much or more, so
rust-analyzer's plain `keyword` over the grammar's `keyword.control.import` keeps the import
colour. Comments, strings, numbers, operators and punctuation are left to the grammar unless a
server's table says otherwise, and so is a `readonly` variable, which servers use for different
things: a constant, a `const` binding, a builtin literal.

The colours come from your theme, under the same names the grammar uses: `variable.parameter`,
`variable.other.member`, `type.enum.variant` and so on. A theme without a name falls
back to the broader one, as it does for the grammar.

One server colours a file: the first in the language's list that offers semantic tokens. The
tokens are asked for when typing pauses and move with the text in between; a word typed onto the
end of a name keeps its colour until the server answers again.

The standard token types are drawn for every server. A server's own types, and its modifiers, are
drawn as its `semantic-tokens` table says. The server is told the client reads every type and
modifier a key names, even one set to `false`, and only those. Each key is a token type,
optionally followed by modifiers (`*` for any type); each value is a scope, a `{ scope, merge }`
table, or `false` to leave those tokens to the grammar. `merge` is `"replace"` unless set to `"refine"`, which gives way
where the grammar's highlight is the scope or one beneath it.

```toml
[language-server.rust-analyzer.semantic-tokens]
builtinType = "type.builtin"
"keyword.controlFlow" = { scope = "keyword.control", merge = "refine" }
"*.injected" = false
"keyword.controlFlow.injected" = false
```

Of the keys a token matches, the server's own win over the standard ones; among those, the one
naming the most of its modifiers wins, then one naming its type over `*`, then the key that sorts
last. So a plain `variable = false` turns off every variable for that server, readonly or not, and
`*.injected = false` needs `keyword.controlFlow.injected` beside it to beat the typed
`keyword.controlFlow`. A key in your own `languages.toml` replaces the same key shipped with the
editor.

A server that answers only for ranges of a document is asked for the whole document as one range.

## When something is wrong

- **The binary is not installed.** The editor says so once, per server, with the error the spawn
  failed with.
- **The server is still starting.** Asking for a definition before then says that, rather than
  claiming the feature is unavailable. rust-analyzer on a large project can take a minute.
- **The server never answers the handshake.** It is given 30 seconds, then dropped.
- **The log** is `keydo.log` in the editor's state directory (`~/Library/Application Support/com.keydo.keydo`
  on macOS, `~/.local/state/keydo` on Linux). Whatever a server writes to stderr goes there too.
