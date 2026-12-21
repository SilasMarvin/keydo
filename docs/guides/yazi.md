# Using Yazi as a File Picker

[Yazi](https://github.com/sxyazi/yazi) is a terminal file manager. With one binding in your config and two in Yazi, it becomes a file picker for your editor.

This guide assumes you are running your editor inside zellij and a recent Yazi (tested with 26.5). tmux will be very similar, see [Using tmux](#using-tmux).

## 1. Configure your multiplexer

Your editor launches Yazi through your multiplexer, so your config needs a `Multiplexer`. See [Configuring your multiplexer](multiplexers.md).

## 2. Bind a key in your config

Create a keybinding that opens Yazi in a floating pane:

```rust
use std::process::Command;

use keydo_core::command::CommandExt;
use keydo_core::multiplexer::LaunchMode;
use keydo_splash::Splash;

let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);

// Pressing e on the Splash screen opens Yazi in a floating pane
layer
    .bind::<Splash>()
    .func(|ctx| {
        let mut command = Command::new("yazi");
        command.env("KEYDO_YAZI_CONTEXT", "picker");
        command.run_in_pane(ctx.read_only(), LaunchMode::Float)?;
        Ok(())
    })
    .keys("e");
```

`run_in_pane` launches the command through your multiplexer and tells it where it was launched from. Yazi starts with these environment variables:
1. `KEYDO_SERVER_ID` -- the server that launched Yazi (set by `run_in_pane`)
2. `KEYDO_WINDOW_ID` -- the window that launched Yazi (set by `run_in_pane`)
3. `KEYDO_YAZI_CONTEXT` -- set by the binding above so Yazi knows your editor launched it

On the splash screen, `e` opens Yazi in the directory where the Keydo server started. When you bind the same command in `EditorNormal` with `.keys("Leader e")`, Yazi opens in the active file’s directory. Set `command.current_dir(...)` before calling `run_in_pane` to override either default.

## 3. Configure Yazi

Override `<Enter>` and `<C-v>` in your Yazi keymap:

```toml
# ~/.config/yazi/keymap.toml

# Open in the window that launched Yazi (Enter)
[[mgr.prepend_keymap]]
on  = "<Enter>"
run = [
  # Only act as a picker when your editor launched Yazi.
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
desc = "Keydo picker: open in current window + exit; otherwise default Enter"

# Open in a new pane (Ctrl+v)
[[mgr.prepend_keymap]]
on   = "<C-v>"
run  = [
  # Only act as a picker when your editor launched Yazi.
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
```

`bash -lc` runs a login shell so `kdc` is on your `PATH`.

## How it works

Both bindings check `KEYDO_YAZI_CONTEXT` first. When you run Yazi on its own the variable is unset, and the keys keep their default behavior. When your editor launched Yazi (`%h` is Yazi's placeholder for the hovered file):
- `<Enter>` runs `kdc --action`, which starts no client. It sends a single `open_file` action to the window that launched Yazi, and exits.
- `<C-v>` opens a new zellij pane running `kdc --server "$KEYDO_SERVER_ID"`. That starts a second `kdc` client connected to the same server, sharing its LSP and other processes.

## Using tmux

The `<C-v>` binding calls zellij directly. On tmux, replace `zellij run --` with `tmux split-window`.
