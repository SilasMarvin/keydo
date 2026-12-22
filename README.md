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

Run `kdc path/to/file` to open a file or create it on first save. With no path,
the starter shows its shortcuts. Press `n` for a scratch buffer or `q` to quit.
The status line shows the mode, file name and current Git branch when available.
A `[+]` marks unsaved changes. Use a Nerd Font for the status line icons.

| Mode | Keys | Action |
| --- | --- | --- |
| Normal | `h` `j` `k` `l` | Move left, down, up or right |
| Normal | `i` | Enter insert mode |
| Insert | `Esc` | Return to normal mode |
| Normal | `Ctrl+s` | Save the current buffer or name a scratch buffer |
| Normal | `Space w` | Save As |
| Normal | `Ctrl+q` | Close this window |
| Normal | `/` | Search the buffer and press `Enter` to select a match |
| Normal | `n` `N` | Jump to the next or previous match |
| Normal | `g w` | Jump to a word by its label |
| Normal | `Space t` | Preview and choose a theme |
| Normal | `:` | Browse commands and their keybindings |
| Normal | `Space b` | Switch buffers |
| Normal | `Space f` | Find a file |
| Normal | `Space /` | Search project contents |

Save As changes the path in every pane showing the buffer and leaves the original
file on disk. Press `Enter` to save or `Esc` to cancel. Press `Enter` again to
confirm an overwrite.

The command palette, buffer list, file finder and project search open in floating
panes and require Bash and [tmux, Zellij or Rex](/docs/guides/multiplexers.md).
In-buffer search and the theme picker work in a single terminal.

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
kdc --grammar --fetch rust python markdown
kdc --grammar --build rust python markdown
kdc --health
```

Name the languages you use. Naming none takes every grammar, which needs about 2 GB.

Keydo bundles [definitions](/crates/keydo_core/src/syntax/config/bundled.rs) for about 340 languages
and 200 language servers, most of them ported from Helix. These commands ask your installed editor
for its languages, so run `kdc --install` first, and again after changing them. Language servers are
separate programs. Install one a language names, such as `rust-analyzer`, and it runs. See
[Configuring a language server](/docs/guides/language-servers.md).

## Change a theme or language

Themes, languages and servers are Rust values. Edit them in `src/main.rs` after adding your
plugins. This changes the default theme’s keywords and drops a language.

```rust
let theme = builder.catalog_mut::<Theme>().get_mut(NOCTIS_BORDO)?;
theme.set_syntax("keyword", Color::from_u32(0xf7ab72));

builder.catalog_mut::<LanguageConfig>().remove("lean")?;
```

[Changing languages and themes](/docs/guides/languages-and-themes.md) covers new themes and
languages, palettes, queries, and shipping any of them in a plugin.

New lines are indented from each language's tree-sitter indent query, in the style the file, its
`.editorconfig` or its language definition uses. See [Indentation](docs/guides/indentation.md).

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
