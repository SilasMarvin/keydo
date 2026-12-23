# Configuring Your Multiplexer

Your editor relies on your multiplexer to create panes. When it opens something in a pane, such as a picker or a tool like Yazi, it asks the `Multiplexer` in your config to open a floating pane or a new pane running a script.

## Detecting your multiplexer

`keydo_multiplexer` supports zellij, tmux and Rex. `detect` picks the one your editor runs in:

```rust
let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), keydo_multiplexer::detect());
```

Detection checks `ZELLIJ`, `TMUX` and `REX_BLOCK` in that order. Detection runs when your editor's server starts, so every client of that server uses the multiplexer of the `kdc` that started it. Panes open from the pane of the client that asked for them. Outside all three, opening a pane fails with an error. To always use one, pass it directly, such as `Arc::new(keydo_multiplexer::Tmux)`.

## Using another multiplexer

Implement `Multiplexer`. `open_pane` gets the pane's mode and a bash script to run, and must return once the pane is requested without waiting for the script to exit:

```rust
use std::process::Command;
use std::process::Stdio;

use keydo_core::multiplexer::Multiplexer;
use keydo_core::multiplexer::MultiplexerError;
use keydo_core::multiplexer::PaneRequest;

struct Wezterm;

impl Multiplexer for Wezterm {
    fn open_pane(&self, pane: PaneRequest<'_>) -> Result<(), MultiplexerError> {
        let output = Command::new("wezterm")
            .args(["cli", "split-pane", "--", "bash", "-c", pane.script])
            .envs(pane.client_env.iter().filter(|(name, _)| *name == "WEZTERM_PANE"))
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

`pane.client_env` is the environment of the client that asked for the pane. The server can outlive the pane it was started from, so pass on the variables your multiplexer finds the current pane with, as this example does with `WEZTERM_PANE`.

Select the adapter when building your editor.

```rust
let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), Arc::new(Wezterm));
```
