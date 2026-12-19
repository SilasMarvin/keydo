use std::sync::Arc;

use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::LayerId;
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_core::multiplexer::MultiplexerResult;
use keydo_core_actions::CloseWindow;
use keydo_core_actions::CloseWindowArgs;
use keydo_core_actions::CoreActionsPlugin;
use keydo_core_actions::SaveBuffer;
use keydo_file_search::FileSearchPlugin;
use keydo_file_search::OpenFileSearch;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_jump_list::JumpListPlugin;
use keydo_live_grep::LiveGrepPlugin;
use keydo_live_grep::OpenLiveGrep;
use keydo_lsp::LspPlugin;

#[tokio::main]
async fn main() -> Result<(), Error> {
    build_editor()?.run().await
}

fn build_editor() -> Result<Keydo, Error> {
    let config = GlobalConfig {
        editor_movement: Arc::new(HelixMovementFactory),
        editor: EditorConfig::default(),
        leader: KeySequence::char(' '),
        multiplexer: detect_multiplexer()?,
        theme: ThemeConfig::default(),
    };

    let mut builder = Keydo::builder(config, LoggingConfig::from_env());
    builder.add_plugin(CoreActionsPlugin::new())?;
    builder.add_plugin(HelixMovementPlugin)?;
    builder.add_plugin(JumpListPlugin)?;
    builder.add_plugin(LspPlugin::new())?;
    builder.add_plugin(FileSearchPlugin::new())?;
    builder.add_plugin(LiveGrepPlugin::new())?;

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);
    layer.bind::<EditorNormal>().action::<OpenFileSearch>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<OpenLiveGrep>().keys("Leader /");
    layer.bind::<EditorNormal>().action::<SaveBuffer>().keys("Ctrl+s");
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<CloseWindow, _>(CloseWindowArgs { window_id: None })
        .keys("Ctrl+q");

    builder.build()
}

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

/// Picks pane templates from the environment of the `kdc` that started the server, else zellij.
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

#[cfg(test)]
mod tests {
    /// Fails when a key binding names an action no registered plugin provides.
    #[test]
    fn editor_builds() {
        super::build_editor().unwrap();
    }
}
