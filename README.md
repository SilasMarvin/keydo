# Keydo

Keydo is a Rust library for building your own bespoke terminal text editor.

It handles text, rendering and sessions. Movement, modes and everything else are
plugins.

> ### AI DISCLAIMER
>
> **AI was used to assist with developing Keydo. All code was written or reviewed by a human.**

![Finding a file, opening another in a split, editing eight lines at once and saving](/docs/assets/demo.gif)

<p align="center"><em>Keydo running in <a href="https://zellij.dev">Zellij</a></em></p>

## Quickstart

Keydo is designed to run inside a [terminal multiplexer](/docs/guides/multiplexers.md). Your
multiplexer manages the panes, and Keydo runs in each one.

You need macOS or Linux, Rust 1.95 or newer, Git, a C/C++ compiler and a
[Nerd Font](https://www.nerdfonts.com/).

```sh
cargo install --locked keydo_cli
kdc --setup
```

Setup:

- Asks how you want to edit: Helix, Vim, Simple, or None to build your own
- Creates your editor in `~/.config/keydo`
- Offers to build it and fetch syntax highlighting

When it finishes, run `kdc`

## Make it yours

Your editor is `~/.config/keydo/src/main.rs`. Edit it yourself, or point a coding agent at
this repo and describe the editor you want.

Some example prompts to give you ideas:

> I type with one hand. Build me an editor where every command is on the left side of the keyboard.

> Build an editor for my seven-year-old. No modes, bright colors, saves by itself, and throws
> confetti when they finish a line.

> When I save, run the tests for this file and show each failure next to the line that caused it.

> Add a key that lists every TODO in the project and jumps to the one I pick.

These guides cover the details.

- [Configuration](/docs/guides/configuration.md) covers movement plugins, modes and keybindings.
- [Writing a plugin](/docs/guides/plugins.md) covers adding features of your own.
- [Languages and themes](/docs/guides/languages-and-themes.md) covers the bundled themes and
  about 340 languages, and adding your own.
- [Language servers](/docs/guides/language-servers.md) covers choosing and adding servers.
- [Indentation](/docs/guides/indentation.md) covers tabs, spaces and `.editorconfig`.
- [Multiplexers](/docs/guides/multiplexers.md) covers how your editor opens panes.
- [File managers](/docs/guides/yazi.md) covers opening files from another program.

## How it works

Keydo runs as two binaries.

- **The server** is your editor. You build it from your `main.rs`, and it runs once per project.
- **The client** is `kdc`. It runs in a terminal pane, sends your key presses to the server and
  draws what the server sends back.

![Your multiplexer holds several panes, each running kdc. Each pane sends key presses to one server, your editor, which sends back what to draw. The server holds the open files, undo history and your plugins.](/docs/assets/architecture.svg)

Panes share everything in the server, including unsaved edits. Each has its own cursor and
view.

Keydo has no splits of its own. When your editor needs another pane, tiled or floating, it asks your
[multiplexer](/docs/guides/multiplexers.md) to open one. Any program can run there, including another
`kdc` on the same server.

`kdc` starts the server if the project has none. The server stops when its last pane closes.

[Architecture](/docs/architecture.md) covers the server, plugins and dispatch, and
[Rendering](/docs/rendering.md) covers widgets. To work on Keydo itself, see
[Contributing](/CONTRIBUTING.md).

## Credits and license

Keydo adapts code from [Helix](https://github.com/helix-editor/helix) and uses
[nucleo](https://github.com/helix-editor/nucleo) for fuzzy matching.
[Kakoune](https://github.com/mawww/kakoune) inspired the client/server model,
and [Neovim](https://github.com/neovim/neovim) influenced the editing workflow.

Keydo is licensed under the [Mozilla Public License 2.0](/LICENSE).
[Third-party notices](/THIRD-PARTY.md) list the source and license of bundled
code, queries, themes and data.
