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

## When something is wrong

- **The binary is not installed.** The editor says so once, per server, with the error the spawn
  failed with.
- **The server is still starting.** Asking for a definition before then says that, rather than
  claiming the feature is unavailable. rust-analyzer on a large project can take a minute.
- **The server never answers the handshake.** It is given 30 seconds, then dropped.
- **The log** is `keydo.log` in the editor's state directory (`~/Library/Application Support/com.keydo.keydo`
  on macOS, `~/.local/state/keydo` on Linux). Whatever a server writes to stderr goes there too.
