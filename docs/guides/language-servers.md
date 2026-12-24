# Configuring a Language Server

A language server gives you diagnostics, goto definition, declaration, type definition and
implementation, references, hover, rename and symbol search. Servers and the languages that use them
are defined in your editor's `src/main.rs`.

## Choosing a language's servers

Keydo bundles [definitions](../../plugins/keydo_lsp/src/config/bundled.rs) for about 200 servers,
ported from Helix, and most bundled languages already name the ones that serve them. Install one
and it runs. Several can run at once, so Python uses whichever of `ty`, `ruff`, `jedi`, `pylsp` and
`zuban` you have.

To choose for yourself, name them on the language after adding your plugins:

```rust
use keydo_core::syntax::config::LanguageConfig;

let python = builder.catalog_mut::<LanguageConfig>().get_mut("python")?;
python.language_servers = vec!["pyright".into(), "ruff".into()];
```

## Adding a server

A server Keydo does not bundle needs a definition for a language to name.

```rust
use keydo_lsp::config::ServerConfig;

let mut roc_ls = ServerConfig::new("roc-ls", "roc_language_server");
roc_ls.roots = vec!["main.roc".into(), ".git".into()];
builder.catalog_mut().add(roc_ls)?;
```

- **`command`**, the second argument of `new`, is the binary, found on your `PATH`. It has to be
  installed separately; the editor never downloads one. A language can name several servers and
  only the installed ones run.
- **`args`** are passed as given. Most servers need a flag to speak over stdin and stdout.
- **`roots`** lists project markers in priority order. For each marker Keydo searches
  upward from the file’s directory. For Rust, an ancestor’s `Cargo.lock` takes priority
  over a nearer `Cargo.toml`. A marker with any of `*?[{` in it is a glob over the names in each
  directory, such as `*.sln`; one without can be a path, such as `workflow/`. If
  no marker matches, Keydo uses the fallback root.
- **`settings`** is JSON handed to the server at startup as its `initializationOptions`, and again
  in `workspace/didChangeConfiguration` once it has initialized. A server that asks for a section
  of its configuration, such as `yaml.format`, gets what `settings` holds under those keys, or
  `null`. What belongs in it, and under which section, is the server's own business; see its
  documentation.
- **`startup_timeout`** is how long the server gets to initialize, 30 seconds unless set.

Servers are told the language's name in `didOpen`. Set `language_id` on the language when the
protocol calls it something else, such as `typescriptreact` for `tsx`.

A language naming a server that is not defined is an error when the editor is built.

## Changing a bundled server

Edit a bundled server in place. Everything you leave alone stays as it was.

```rust
use keydo_lsp::config::RUST_ANALYZER;

let rust_analyzer = builder.catalog_mut::<ServerConfig>().get_mut(RUST_ANALYZER)?;
rust_analyzer.settings["check"]["command"] = "clippy".into();
```

[Changing languages and themes](languages-and-themes.md) covers the rest of a language's
definition. Reinstall the editor and restart the workspace server to pick up changes.

## When more than one server is listed

Each configured server receives the document. Keydo combines diagnostics, definitions,
references, symbols, code actions, completion candidates and inlay hints from servers
that support each feature. For hover it asks every capable server and shows the first
nonempty answer in configuration order.

Order also matters for rename, formatting, signature help and semantic highlighting.
Keydo chooses one capable server for each of those features. Put the preferred server first.

## Formatting

A language with a server is not formatted until it sets `formatter` to `lsp`, even with
format-on-save on. Turn on format-on-save for it there too, or for every language in
`EditorConfig::format`:

```rust
let rust = builder.catalog_mut::<LanguageConfig>().get_mut("rust")?;
rust.editor.format.formatter = Some("lsp".into());
rust.editor.format.on_save = Some(true);
```

A save waits `FormatConfig::timeout`, 2 s by default, for the server, then saves unformatted.
`keydo_core_actions.format_buffer` formats without saving.

## Semantic highlighting

A server that offers semantic tokens colours what it knows each name to be: a parameter, a field,
a tactic, a type. Its colours are merged into the grammar's rather than painted over them. A
definite answer (a struct, a parameter, an enum variant) replaces the grammar's guess. A broad one
(a keyword, a variable, a function) gives way where the grammar already says as much or more, so
rust-analyzer's plain `keyword` over the grammar's `keyword.control.import` keeps the import
colour. Comments, strings, numbers, operators and punctuation are left to the grammar unless a
server's definition says otherwise, and so is a `readonly` variable, which servers use for different
things: a constant, a `const` binding, a builtin literal.

The colours come from your theme, under the same names the grammar uses: `variable.parameter`,
`variable.other.member`, `type.enum.variant` and so on. A theme without a name falls
back to the broader one, as it does for the grammar.

One server colours a file: the first in the language's list that offers semantic tokens. The
tokens are asked for when typing pauses and move with the text in between; a word typed onto the
end of a name keeps its colour until the server answers again.

Standard token types use shared rules. A server's `semantic_tokens` adds rules for its own types
and modifiers. The server is told the client reads every type and modifier a rule names, and only
those. Each rule is for a token type, optionally followed by modifiers (`*` for any type).
`draw` replaces the grammar's highlight with a scope, `refine` gives way where the grammar's
highlight is the scope or one beneath it, and `leave` keeps the grammar's.

```rust
let tokens = &mut rust_analyzer.semantic_tokens;
tokens.draw("builtinType", "type.builtin");
tokens.refine("keyword.controlFlow", "keyword.control");
tokens.leave("*.injected");
tokens.leave("keyword.controlFlow.injected");
```

Of the rules a token matches, the server's own win over the standard ones; among those, the one
naming the most of its modifiers wins, then one naming its type over `*`, then the last added.
So `leave("variable")` turns off every variable for that server, readonly or not, and leaving
`*.injected` needs `keyword.controlFlow.injected` beside it to beat the typed
`keyword.controlFlow`. A rule replaces an earlier one for the same selector, bundled ones
included.

A server that answers only for ranges of a document is asked for the whole document as one range.

## Troubleshooting

A server whose command is not installed is noted in the log. If none of a file's servers is
installed, asking for something they would answer names them. Install one, then close the file and
open it again.

The LSP plugin sends notifications when an installed server fails to start or a request arrives
before initialization finishes. The starter and the example display them through
`NotificationToastPlugin`.
Keydo gives a server 30 seconds to answer `initialize`, or its `startup_timeout` if you set one.
Indexing may continue after initialization.

The default log is `~/Library/Application Support/com.keydo.keydo/keydo.log`
on macOS and `$XDG_STATE_HOME/keydo/keydo.log` on Linux (normally
`~/.local/state/keydo/keydo.log`). Set `KEYDO_LOG_PATH` before starting the
workspace server to use a different file.
