# Configuring a Language Server

A language server gives you diagnostics, goto definition, references, hover, rename and symbol
search. Which server runs for which language is read from `languages.toml`.

## Where the configuration lives

The LSP plugin reads the [bundled languages](../../crates/keydo_loader/runtime/languages.toml)
and merges overrides from your platform’s configuration directory.

- On macOS, use `~/Library/Application Support/com.keydo.keydo/languages.toml`.
- On Linux, use `$XDG_CONFIG_HOME/keydo/languages.toml`, normally `~/.config/keydo/languages.toml`.

`--config` selects the Rust project to create or install. It does not move this file.
Restart the workspace server to pick up changes.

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
- **`roots`** lists project markers in priority order. For each marker Keydo searches
  upward from the file’s directory. For Rust, an ancestor’s `Cargo.lock` takes priority
  over a nearer `Cargo.toml`. If no marker matches, Keydo uses the fallback root.
- **`config`** is a table handed to the server at startup as its `initializationOptions`. What
  belongs in it is the server's own business; see its documentation.

```toml
[language-server.rust-analyzer.config]
check = { command = "clippy" }
```

## When more than one server is listed

Each configured server receives the document. Keydo combines diagnostics, definitions,
references, symbols, code actions, completion candidates and inlay hints from servers
that support each feature. For hover it asks every capable server and shows the first
nonempty answer in configuration order.

Order also matters for rename, formatting, signature help and semantic highlighting.
Keydo chooses one capable server for each of those features. Put the preferred server first.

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

Standard token types use shared rules. A server's own types, and its modifiers, are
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

## Troubleshooting

The LSP plugin sends notifications when a server fails to start or a request arrives
before initialization finishes. The starter and the example display them through
`NotificationToastPlugin`.
Keydo gives the server 30 seconds to answer `initialize`. Indexing may continue
after initialization.

The default log is `~/Library/Application Support/com.keydo.keydo/keydo.log`
on macOS and `$XDG_STATE_HOME/keydo/keydo.log` on Linux (normally
`~/.local/state/keydo/keydo.log`). Set `KEYDO_LOG_PATH` before starting the
workspace server to use a different file.
