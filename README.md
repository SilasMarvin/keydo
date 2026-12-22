# Keydo

Keydo is a modal terminal editor configured in Rust. Your editor is a small program
that combines a movement system, plugins and keybindings. Cargo builds it into a
server. The `kdc` client connects your terminal to that server.

Open the same project in two panes and each gets its own cursor and view. Both see
the same buffers, including unsaved edits, and share language servers.

## Try it from a checkout

Use macOS or Linux with Rust 1.95 or newer, Cargo and a C/C++ toolchain. Put Cargo’s
binary directory (usually `~/.cargo/bin`) on your `PATH`. Keydo uses Unix sockets.

From the repository root, install the client and the [full example editor](/example_config/src/main.rs).
This works before the first crates.io release.

```sh
cargo install --locked --path crates/keydo_cli
kdc --install --config example_config
kdc README.md
```

The example uses Helix-style movement. Press `i` to insert text, then `Esc` for
normal mode. In insert mode, `j k` leaves insert mode and saves. In normal mode,
`Ctrl+q` closes the window. Run `kdc` without a file for the example’s splash screen
and press `q` to close it.

With Zellij’s default bindings, press `Ctrl+g` to lock Zellij so `Ctrl+s` and
`Ctrl+q` reach Keydo. Press `Ctrl+g` again to unlock.

## Build your own editor

Once the Keydo crates are published, install the `keydo_cli` package and run its
`kdc` binary.

```sh
cargo install --locked keydo_cli
kdc --setup
```

Setup offers to create a [starter project](/crates/keydo_cli/starter/src/main.rs)
under `$XDG_CONFIG_HOME/keydo` (default `~/.config/keydo`). Use
`kdc --setup --config PATH` to choose another directory. Setup keeps existing files
and asks before building the project or fetching grammars. Use `--yes` to accept
all steps.

Both installation paths install a binary named `keydo_user_instance` in Cargo’s
binary directory. Installing another editor replaces it. Save your work and close
all clients in a workspace to use the new binary there.

Open an existing file with `kdc path/to/file`. With no path, the starter opens a
scratch buffer. Its keybindings include the following.

| Mode | Keys | Action |
| --- | --- | --- |
| Normal | `h` `j` `k` `l` | Move left, down, up or right |
| Normal | `i` | Enter insert mode |
| Insert | `Esc` | Return to normal mode |
| Normal | `Ctrl+s` | Save the current file |
| Normal | `Ctrl+q` | Close this window |
| Normal | `Space f` | Find a file |
| Normal | `Space /` | Search project contents |

Editing works in a single terminal. The two search pickers open a floating pane
and require Bash and [tmux, Zellij or Rex](/docs/guides/multiplexers.md).

## Change a binding

Open your project’s `src/main.rs`. In the starter, Space is the leader key. To
move file search from `Space f` to `Space o`, change the binding to

```rust
layer.bind::<EditorNormal>().action::<OpenFileSearch>().keys("Leader o");
```

Plugins supply default layers. Your higher-priority layer overrides a binding
only in the specified mode. The compiler checks plugin requirements and typed
widget bindings. The starter’s test builds the editor to catch registration
errors and invalid key sequences.

Run these commands in your editor project after editing the configuration.

```sh
cargo test
kdc --install --config .
```

## Syntax highlighting and language servers

For Tree-sitter highlighting, install Git and a C/C++ compiler. If you skipped
grammar setup or installed the example, run

```sh
kdc --grammar --fetch
kdc --grammar --build
kdc --health
```

The [bundled configuration](/crates/keydo_loader/runtime/languages.toml) includes
Rust, Python, Markdown and Lean. Language servers are separate programs. Install
`rust-analyzer` for Rust or make `lake serve` available for Lean. See
[Configuring a language server](/docs/guides/language-servers.md).

To fetch and build only the grammars you use, set a top-level filter in your
[languages.toml](/docs/guides/language-servers.md#where-the-configuration-lives)
before running the grammar commands. This example selects Rust and Python.

```toml
use-grammars = { only = ["rust", "python"] }
```

## Override a theme or query

The editor embeds the [themes](/crates/keydo_loader/runtime/themes) and
[Tree-sitter queries](/crates/keydo_loader/runtime/queries). It loads them on
demand. `kdc --install` leaves your runtime directories alone.

Run `kdc --runtime` to find the directory marked `user overrides`. Keydo
checks the listed directories in order and falls back to the embedded version.
If an earlier install copied themes or queries there, move aside any unmodified
copies to pick up bundled updates.

To change one color in the default theme, create `themes/noctis_bordo.toml`
in your overrides directory.

```toml
inherits = "noctis_bordo"
"keyword" = "#f7ab72"
```

Query overrides replace one file at a time. A custom
`queries/rust/highlights.scm` keeps the bundled Rust injections and
locals. An empty file disables that query. Run `kdc --health` to see which
languages use highlights from disk. Restart the workspace server to pick up
query changes.

## Integrations and development

By default, `kdc` chooses the workspace from the first file’s directory or the
current directory. It searches upward for `.git`, `.jj`, `.svn` or `.keydo` and
falls back to the starting directory. Use `kdc --server ID` to choose a numeric
server ID explicitly.

A tool can send an action to an existing window without opening a client.
[Using Yazi as a file picker](/docs/guides/yazi.md) shows how a tool launched
by Keydo gets the server and window IDs.

See [Contributing](/CONTRIBUTING.md) for the workspace layout and checks,
[Architecture](/docs/architecture.md) for plugin registration and dispatch, and
[Rendering](/docs/rendering.md) for widget layout and drawing.

## Credits and license

Keydo adapts code from [Helix](https://github.com/helix-editor/helix) and uses
[nucleo](https://github.com/helix-editor/nucleo) for fuzzy matching.
[Kakoune](https://github.com/mawww/kakoune) inspired the client/server model,
and [Neovim](https://github.com/neovim/neovim) influenced the editing workflow.

Keydo is licensed under the [Mozilla Public License 2.0](/LICENSE).
[Third-party notices](/THIRD-PARTY.md) list the source and license of bundled
code, queries, themes and data.
