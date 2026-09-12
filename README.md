# Keydo -- Your Highly Configurable Modern Text Editor

Keydo is a barebones fully customizable text editor. Almost everything in Keydo is a plugin. It has ZERO builtin keybindings.

A few highlights:
- You pick your keybindings (helix, vim, build your own, etc...)
- Almost every feature is a plugin (git, live grep, jumplists, etc...)
- Plugins are compiled in! No runtime loading errors for plugins

## Quickstart

Keydo is a rust library and your editor is a compiled binary built on the Keydo library.

There are two pieces to Keydo:
1. the `kdc` cli tool that manages your Keydo install (pre-compiled and downloadable)
2. Your text editor (a rust binary compiled on your machine)

To get started install `kdc`:

```bash
cargo install --locked kdc
```

`kdc` handles:
1. compiling and installing your text editor
2. launching your text editor

Then initialize a new editor:
```bash
kdc --setup
```

This will create a new rust binary. **This is your text editor**.

Install it:

```bash
kdc --install .
```

This will compile and install your text editor as: `keydo_user_instance` in `CARGO_BIN_DIR/`. 

Make sure it is in your path [DO THEY NEED TO??? Maybe we should put it somewhere we know is in the correct path so we don't have to worry about this]

And then launch it:
```bash
kdc
```

Under the hood, kdc locates your installed text editor and launches it.

You can open a specific file with:

```bash
kdc Cargo.toml
```

## Features

Keydo has a number of uniqueish features:
1. It's a library -- you build your own editor
2. It has a client + server architecture and is designed to be used in a multiplexer
3. It has not default movement system, you pick one (helix, vim, etc...)

### Keydo the Library

### Client + Server (integrating with multiplexers)

Keydo is designed to be used inside of a terminal multiplexer such as [tmux](https://github.com/tmux/tmux) or [zellij](https://github.com/zellij-org/zellij).

The text editor you see is a client connecting to a server runnning in a different process. This has a number of advantages:
1. You can have many clients in different tmux or zellij windows all connected to the same process
2. The windows can all share the same LSP and other expensive processes the server runs
3. You can issue commands to the server from any process

A practical look: Keydo + Yazi 

Integrating Keydo with Yazi is beautifully simple. First, create a keybinding in Keydo that opens Yazi in a floating window:

```rust
  // Pressing e in the Splash screen will launch Yazi in a new floating pane
  layer
    .bind::<Splash>()
    .func(|ctx| {
       let mut command = Command::new("yazi");
         command.env("KEYDO_YAZI_CONTEXT", "picker");
         command.run_in_pane(ctx, LaunchMode::Float)?;
         Ok(())
       })
       .keys("e");
```

This will launch Yazi in a floating window and set the following env variables:
1. `KEYDO_YAZI_CONTEXT` -- a marker env variable to know we launched it from Keydo
2. `KEYDO_SERVER_ID` -- the unique id of the Keydo server Yazi was launched from
3. `KEYDO_WINDO_ID` -- the client window Yazi was launched from 

Now in our Yazi config add:
```toml
# ~/.config/yaz/keymap.toml

# Keydo "open in new pane" (Ctrl+v)
[[mgr.prepend_keymap]]
on   = "<C-v>"
run  = [
  # Only quit Yazi when it's the Keydo picker.
  '''shell --orphan -- bash -lc '
if [ "$KEYDO_YAZI_CONTEXT" = "picker" ]; then
  ya emit quit
  zellij run -- kdc --server "$KEYDO_SERVER_ID" %h
else
  ya emit open
fi
' '''
]
desc = "Keydo picker: open in new pane + exit; otherwise default open"

# Keydo "open in current pane"
[[mgr.prepend_keymap]]
on  = "<Enter>"
run = [
  '''shell --orphan -- bash -lc '
if [ "$KEYDO_YAZI_CONTEXT" = "picker" ]; then
  kdc --action "keydo_core_actions.open_file %h" \
    --server "$KEYDO_SERVER_ID" \
    --window "$KEYDO_WINDOW_ID"
  ya emit quit
else
  ya emit open
fi
' '''
]
desc = "Keydo picker: open in Keydo + exit; otherwise default Enter"
```

Its a bit dense, surprisingly simple. If `KEYDO_YAZI_CONTEXT` is set...

### Picking Your Own Movement

## Owning Your Editor

Editors are the primary tool of a Software Engineer. We use them to view code, review documents, write plans, etc... 

A few tips for making Keydo your own:
1. Do NOT copy someone else's config verbatim
2. Add bindings in small groups and only if you will use them today
3. If something is annoying, change it! You don't need to know Rust, agents are phenomenal at working with Keydo

## Thanks to Predecessors

This project would not be possible without those who came before. Special thanks to:
1. [Helix](https://github.com/helix-editor/helix) -- I have used a ton of their core code and many of their librarys such as [nucleo](https://github.com/helix-editor/nucleo)
2. [Kakoune](https://github.com/mawww/kakoune) -- the original inspiration for my client + server system
3. [Neovim](https://github.com/neovim/neovim) -- the editor I've used most of my life