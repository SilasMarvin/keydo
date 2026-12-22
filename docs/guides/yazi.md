# Using Yazi as a File Picker

[Yazi](https://github.com/sxyazi/yazi) is a terminal file manager. With one binding in your config and two in Yazi, it becomes a file picker for your editor.

This guide assumes you are running your editor inside Zellij with Yazi 26.5. For tmux, see [Using tmux](#using-tmux).

## 1. Configure your multiplexer

Your editor launches Yazi through your multiplexer, so your config needs a `Multiplexer`. See [Configuring your multiplexer](multiplexers.md).

## 2. Bind a key in your config

The [example editor](../../example_config/src/main.rs) already binds `e` on its splash screen.
For the starter, use its existing keymap layer, omit the `Splash` import and bind
`EditorNormal` with `.keys("Leader e")` instead. The starter has no splash screen.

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
on = "<Enter>"
run = '''shell --orphan -- bash -c '
if [[ $KEYDO_YAZI_CONTEXT != picker ]]; then
  exec ya emit open
fi
[[ -n $1 ]] || exit 0
path=${1//\\/\\\\}
path=${path//\"/\\\"}
kdc --server "$KEYDO_SERVER_ID" --window "$KEYDO_WINDOW_ID" \
  --action "keydo_core_actions.open_file \"$path\"" && ya emit quit
' _ %h'''
desc = "Open in the originating Keydo window"

# Open in a new pane (Ctrl+v)
[[mgr.prepend_keymap]]
on = "<C-v>"
run = '''shell --orphan -- bash -c '
if [[ $KEYDO_YAZI_CONTEXT != picker ]]; then
  exec ya emit open
fi
[[ -n $1 ]] || exit 0
zellij run -- kdc --server "$KEYDO_SERVER_ID" -- "$1" && ya emit quit
' _ %h'''
desc = "Open in a new Keydo pane"
```

Yazi expands [`%h`](https://yazi-rs.github.io/docs/configuration/keymap/#shell)
as a shell argument. The `_` fills Bash’s `$0`, leaving the hovered path in
`$1`. Keep the path outside the shell script. The first binding also escapes
backslashes and double quotes because Keydo parses the action’s arguments.

When Keydo launches Yazi, `Enter` sends the action to the original window.
`Ctrl+v` opens a second client on the same server. Each binding quits Yazi
once the command succeeds. Outside Keydo both keys call Yazi’s `open` command.

## Using tmux

In the `Ctrl+v` binding, replace `zellij run --` with `tmux split-window`.
