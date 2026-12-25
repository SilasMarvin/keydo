# Configuring Your Multiplexer

Your editor relies on your multiplexer to create panes. When it opens something in a pane, such as a picker or a tool like Yazi, it asks the `Multiplexer` in your config to open a floating pane or a new pane running a script.

## Built-in multiplexers

Keydo has built-in support for:

- Rex
- Zellij
- tmux

You can also [add your own](#using-another-multiplexer).

## Detecting your multiplexer

`detect` picks the one each client runs in:

```rust
let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), keydo_multiplexer::detect());
```

Each time a pane opens, it takes the first of these set in that client's environment:

1. `ZELLIJ`
2. `TMUX`
3. `REX_BLOCK`

If none is set, opening the pane fails. Clients of one server can run in different multiplexers. To always use one, pass it directly, such as `Arc::new(keydo_multiplexer::Tmux)`.

## Focus

Keydo dims the status line, and looks for files changed on disk, when your terminal says that focus
moved. tmux passes that on only if you ask it to in `tmux.conf`:

```tmux
set -g focus-events on
```

## Using another multiplexer

Implement `Multiplexer`. `open_pane` gets the pane's mode and a bash script to run, and must return once the pane is requested without waiting for the script to exit:

```rust
use std::process::Stdio;

use keydo_core::multiplexer::Multiplexer;
use keydo_core::multiplexer::MultiplexerError;
use keydo_core::multiplexer::PaneRequest;

struct Wezterm;

impl Multiplexer for Wezterm {
    fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
        let output = pane
            .command("wezterm")
            .args(["cli", "split-pane", "--", "bash", "-c", pane.script])
            .stdin(Stdio::null())
            .output()
            .map_err(|source| MultiplexerError::spawn("wezterm", source))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(MultiplexerError::failed("wezterm", output.status, stderr.trim()))
    }
}
```

`pane.mode` says whether the pane floats. This example opens every pane as a split.

`pane.command` builds a `Command` with the environment of the client the pane opens for, which is how a multiplexer finds the pane to open from. `Command::new` would use the server's environment, which can name a pane that has closed.

Select the adapter when building your editor.

```rust
let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), Arc::new(Wezterm));
```
