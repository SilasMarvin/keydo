//! Headless check that the default keymap compiles against the actions it binds: building the
//! editor exercises action registration and keymap resolution, catching a binding that names an
//! unregistered action or two bindings claiming the same keys, without needing a TTY.

use std::sync::Arc;

use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::default_leader_sequence;
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_jump_list::JumpListPlugin;
use keydo_lsp::LspPlugin;

fn config() -> GlobalConfig {
    let multiplexer = MultiplexerConfig::new(
        CommandTemplate { program: "bash", args: &["-c", "{script}"] },
        CommandTemplate { program: "bash", args: &["-c", "{script}"] },
    )
    .expect("multiplexer config");

    GlobalConfig {
        editor_movement: Arc::new(HelixMovementFactory),
        editor: EditorConfig::default(),
        leader: default_leader_sequence(),
        multiplexer,
        theme: ThemeConfig::default(),
    }
}

#[test]
fn plugin_registers_and_builds() {
    let mut builder = Keydo::builder(config(), LoggingConfig::from_env());
    builder.add_plugin(HelixMovementPlugin).expect("movement plugin registers");
    builder.add_plugin(LspPlugin::new()).expect("language server registers");
    builder.add_plugin(JumpListPlugin).expect("jump list registers");

    let _ = builder.build().expect("builder finalizes successfully");
}
