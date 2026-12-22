# Keydo -- Your Highly Configurable Modern Text Editor

Keydo is a modal terminal editor you build yourself. Your editor is a small Rust program: you choose the plugins, the movement style, and every keybinding, and the compiler checks all of it. Your editor runs as a server designed to live inside tmux, zellij or Rex, so any pane or tool can open files in it and drive it.

## Quickstart

There are two pieces to Keydo:
1. `kdc`, the command-line tool that builds, installs, and opens your editor
2. Your editor, a Rust program built on the Keydo library and compiled on your machine

To get started, install `kdc`:

```bash
cargo install --locked kdc
```

Then create your editor:
```bash
kdc --setup
```

This creates a new Rust project in `~/.config/keydo` (or `$XDG_CONFIG_HOME/keydo`). **This is your editor**. Setup then offers to build and install it and to fetch tree-sitter grammars.

Its `src/main.rs` is your config: it picks a movement system, adds plugins, and binds keys. A small config looks like this:

```rust
#[tokio::main]
async fn main() -> Result<(), Error> {
    let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), keydo_multiplexer::detect());
    config.leader = KeySequence::char(' ');

    let mut builder = Keydo::builder(config, LoggingConfig::from_env())
        .add_plugin(CoreActionsPlugin::new())?
        .add_plugin(HelixMovementPlugin)?
        .add_plugin(JumpListPlugin)?
        .add_plugin(LspPlugin::new())?
        .add_plugin(FileSearchPlugin::new())?
        .add_plugin(LiveGrepPlugin::new())?;

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);
    layer.bind::<EditorNormal>().action::<OpenFileSearch>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<OpenLiveGrep>().keys("Leader /");

    builder.build()?.run().await
}
```

See [`example_config/src/main.rs`](example_config/src/main.rs) for a complete config with imports.

After changing it, install your editor again:

```bash
kdc --install --config ~/.config/keydo
```

This compiles your editor and installs it as `keydo_user_instance` in `CARGO_BIN_DIR/`.

Make sure it is in your path [DO THEY NEED TO??? Maybe we should put it somewhere we know is in the correct path so we don't have to worry about this]

Then open it:
```bash
kdc
```

`kdc` opens your editor in the current pane.

You can open a specific file with:

```bash
kdc Cargo.toml
```

## Features

Keydo has a number of uniqueish features:
1. You build your editor on the Keydo library
2. Your editor runs as a server and is designed to be used in a multiplexer
3. Keydo ships with no default keybindings; you pick a movement plugin (helix, vim, etc.)

### Keydo the Library

Your editor is an ordinary Rust binary built on the Keydo library. Plugins are crates in your `Cargo.toml`, compiled into your editor, so there is no plugin runtime and nothing to fail at load time. The compiler also checks your bindings: binding an action to a mode where it can't run is a compile error. Writing your own plugin means implementing the `Plugin` trait.

### Client + Server (integrating with multiplexers)

Keydo is designed to be used inside a terminal multiplexer such as [tmux](https://github.com/tmux/tmux), [zellij](https://github.com/zellij-org/zellij) or [Rex](https://www.superlogical.com/rex).

Your editor runs as a server in its own process, one per workspace. Each `kdc` you open in a pane is a client connected to it. This has a number of advantages:
1. You can have many clients in different multiplexer panes all connected to the same server
2. Those clients share the LSP and other expensive processes the server runs
3. Any process can send commands to the server

For example, [Yazi as a file picker](docs/guides/yazi.md) uses one binding in your config and two in Yazi to open files from Yazi where you launched it or in a new pane.

Your editor relies on your multiplexer to create panes. Plugins that open a picker, such as a file search plugin, open it as a new `kdc` client in a floating pane, connected to the same server and to the window that opened it. See [Configuring your multiplexer](docs/guides/multiplexers.md) to set up zellij, tmux or Rex.

### Modes and Keybindings

Keydo ships with no default keybindings. Every binding comes from a plugin or from your config, including basic cursor movement. The movement plugin you pick decides how your editor behaves, and you can rebind any of it.

Keydo is modal, but modes aren't limited to normal, insert, and visual. Your movement plugin decides the modes for editing text, and any plugin can add modes of its own.

Keybindings apply to the mode you're in, so the same key can do different things in different places. For example, with the splash screen and file search plugins installed:

```rust
let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);

// On the splash screen, f opens file search
layer.bind::<Splash>().action::<OpenFileSearch>().keys("f");

// While editing text, f belongs to the movement plugin, so file search goes on Leader f
layer.bind::<EditorNormal>().action::<OpenFileSearch>().keys("Leader f");
```

Key sequences are written as strings like `"Ctrl+q"` or `"Leader g m s"`, where `Leader` is the key set by `leader` in `GlobalConfig`.

New lines are indented from each language's tree-sitter indent query, in the style the file, its `.editorconfig` or its language uses. See [Indentation](docs/guides/indentation.md).

## Owning Your Editor

Editors are the primary tool of a Software Engineer. We use them to view code, review documents, write plans, etc.

A few tips for owning your editor:
1. Do NOT copy someone else's config verbatim
2. Add bindings in small groups and only if you will use them today
3. If something is annoying, change it! You don't need to know Rust; agents are phenomenal at editing your config

## Thanks to Predecessors

This project would not be possible without those who came before. Special thanks to:
1. [Helix](https://github.com/helix-editor/helix) -- parts of Keydo are adapted from Helix, and Keydo's pickers are built on their [nucleo](https://github.com/helix-editor/nucleo) library
2. [Kakoune](https://github.com/mawww/kakoune) -- the original inspiration for my client + server system
3. [Neovim](https://github.com/neovim/neovim) -- the editor I've used most of my life

## License

Keydo is licensed under the [Mozilla Public License 2.0](LICENSE).
