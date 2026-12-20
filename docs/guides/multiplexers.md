# Configuring Your Multiplexer

Your editor relies on your multiplexer to create panes. When it opens something in a pane, such as a picker or a tool like Yazi, it fills in a command template from your `MultiplexerConfig` and runs it. There are two templates, one for a floating pane and one for a new pane. Each is a program plus arguments, where `{script}` (raw) or `{script_sh}` (shell-escaped) is replaced with the command to run. Other braces are left as written.

## Detecting your multiplexer

The example config picks templates based on the multiplexer it is running in:

```rust
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_core::multiplexer::MultiplexerResult;

const ZELLIJ_FLOAT: CommandTemplate = CommandTemplate {
    program: "zellij",
    args: &[
        "run", "-f", "-c", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%", "--name",
        "keydo", "--", "bash", "-c", "{script}",
    ],
};
const ZELLIJ_NEW_PANE: CommandTemplate = CommandTemplate {
    program: "zellij",
    args: &["run", "-c", "--name", "keydo", "--", "bash", "-c", "{script}"],
};
const TMUX_FLOAT: CommandTemplate = CommandTemplate {
    program: "tmux",
    args: &["display-popup", "-E", "-w", "90%", "-h", "90%", "bash -c {script_sh}"],
};
const TMUX_NEW_PANE: CommandTemplate =
    CommandTemplate { program: "tmux", args: &["split-window", "bash -c {script_sh}"] };
// `rex do` reads a first argument containing `/` as a script path, so pass the script in env.
const REX_FLOAT: CommandTemplate = CommandTemplate {
    program: "env",
    args: &["KEYDO_SCRIPT={script}", "rex", "--autostart=false", "do", "-e", REX_FLOAT_LUA],
};
const REX_FLOAT_LUA: &str = r#"
local block = assert(rex.session.describe_block { block_id = rex.block_id }).block
assert(rex.session.new_layer {
    window_id = block.window_id,
    bounds = { 0.05, 0.05, 0.90, 0.90 },
    focus = true,
    layout = rex.layout.block {
        flavor = "com.superlogical.terminal.shell",
        options = {
            command = { "bash", "-c", os.getenv("KEYDO_SCRIPT") },
            -- The login shell Rex starts can have a narrower PATH than keydo.
            env = { PATH = os.getenv("PATH") },
        },
    },
})
"#;
const REX_NEW_PANE: CommandTemplate = CommandTemplate {
    program: "rex",
    args: &["--autostart=false", "split", "--env", "PATH", "--", "bash", "-c", "{script}"],
};

fn detect_multiplexer() -> MultiplexerResult<MultiplexerConfig> {
    if std::env::var_os("ZELLIJ").is_some() {
        MultiplexerConfig::new(ZELLIJ_FLOAT, ZELLIJ_NEW_PANE)
    } else if std::env::var_os("TMUX").is_some() {
        MultiplexerConfig::new(TMUX_FLOAT, TMUX_NEW_PANE)
    } else if std::env::var_os("REX_BLOCK").is_some() {
        MultiplexerConfig::new(REX_FLOAT, REX_NEW_PANE)
    } else {
        MultiplexerConfig::new(ZELLIJ_FLOAT, ZELLIJ_NEW_PANE)
    }
}
```

Then pass the result to `GlobalConfig`:

```rust
let config = GlobalConfig::new(Arc::new(HelixMovementFactory), detect_multiplexer()?);
```

Detection runs when your editor's server starts, so every client of that server uses the multiplexer of the `kdc` that started it.
