# Using Yazi as a File Picker

[Yazi](https://github.com/sxyazi/yazi) is a terminal file manager. With one binding in your config and two in Yazi, it becomes a file picker for your editor.

This guide assumes you are running your editor inside Zellij with Yazi 26.5. For other multiplexers, see [Using tmux](#using-tmux) or [Using Rex](#using-rex).

## 1. Configure your multiplexer

Your editor launches Yazi through your multiplexer, so your config needs a `Multiplexer`. See [Configuring your multiplexer](multiplexers.md).

## 2. Bind a key in your config

The [example editor](../../example_config/src/main.rs) already binds `e` on its splash screen.
In the starter, add the binding to its existing keymap layer.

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
    .title("Open Yazi")
    .keys("e");
```

`run_in_pane` launches the command through your multiplexer and tells it where it was launched from. Yazi starts with these environment variables:
1. `KEYDO_SERVER_ID` -- the server that launched Yazi (set by `run_in_pane`)
2. `KEYDO_WINDOW_ID` -- the window that launched Yazi (set by `run_in_pane`)
3. `KEYDO_YAZI_CONTEXT` -- set by the binding above so Yazi knows your editor launched it

Yazi opens in:

- The Keydo server’s starting directory, when bound on the splash screen
- The active file’s directory, when bound in `EditorNormal`, such as with `.keys("Leader e")`

To override either, set `command.current_dir(...)` before `run_in_pane`.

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
zellij run --close-on-exit -- kdc --server "$KEYDO_SERVER_ID" -- "$1" && ya emit quit
' _ %h'''
desc = "Open in a new Keydo pane"
```

Yazi expands [`%h`](https://yazi-rs.github.io/docs/configuration/keymap/#shell)
as a shell argument. The `_` fills Bash’s `$0`, leaving the hovered path in
`$1`. Keep the path outside the shell script. The first binding also escapes
backslashes and double quotes because Keydo parses the action’s arguments.

When Keydo launches Yazi:

- `Enter` opens the file in the original window.
- `Ctrl+v` opens it in a new pane on the same server.

Both quit Yazi on success. Outside Keydo they call Yazi’s `open` command.

## Using tmux

In the `Ctrl+v` binding, replace `zellij run --close-on-exit --` with `tmux split-window`.

## Using Rex

Yazi runs in a floating layer, where `rex split` would split Yazi’s own pane. Save this script,
which prints the first tiled pane in Yazi’s tab:

```lua
-- ~/.config/yazi/tiled-pane.lua

for _, window in ipairs(assert(rex.session.view {}).windows) do
    local has_yazi, tiled = false, nil
    for _, layer in ipairs(window.layers) do
        for _, block in ipairs(layer.blocks) do
            has_yazi = has_yazi or block.block_id == rex.block_id
            if layer.kind == "tiled" then tiled = tiled or block.block_id end
        end
    end
    if has_yazi then
        assert(tiled, "Yazi’s tab has no tiled pane")
        print(tiled)
        return
    end
end
error("Yazi’s pane is not in a tab")
```

Then replace the `Ctrl+v` binding with this one, which splits that pane:

```toml
# Open in a new pane (Ctrl+v)
[[mgr.prepend_keymap]]
on = "<C-v>"
run = '''shell --orphan -- bash -c '
if [[ $KEYDO_YAZI_CONTEXT != picker ]]; then
  exec ya emit open
fi
[[ -n $1 ]] || exit 0
pane=$(rex do ~/.config/yazi/tiled-pane.lua) || exit
rex split --block "$pane" --env PATH -- \
  kdc --server "$KEYDO_SERVER_ID" -- "$1" && ya emit quit
' _ %h'''
desc = "Open in a new Keydo pane"
```

`--env PATH` lets the new pane find `kdc`. If the tab has several tiled panes, the split opens beside
the first one, which may not be the one Keydo runs in. The `Enter` binding needs no changes.
