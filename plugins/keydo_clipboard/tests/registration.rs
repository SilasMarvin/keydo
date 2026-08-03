//! Headless check that the plugin registers cleanly: building the editor with the clipboard
//! plugin exercises action registration and the `ClipboardRead` listener, catching duplicate
//! action IDs or a listener bound to an unregistered event without needing a TTY.

use std::sync::Arc;

use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_clipboard::ClipboardPlugin;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::default_leader_sequence;
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;

#[test]
fn plugin_registers_and_builds() {
    let multiplexer = MultiplexerConfig::new(
        CommandTemplate { program: "bash", args: &["-c", "{script}"] },
        CommandTemplate { program: "bash", args: &["-c", "{script}"] },
    )
    .expect("multiplexer config");

    let config = GlobalConfig {
        editor_movement: Arc::new(HelixMovementFactory),
        editor: EditorConfig::default(),
        leader: default_leader_sequence(),
        multiplexer,
        theme: ThemeConfig::default(),
    };

    let mut builder = Keydo::builder(config, LoggingConfig::from_env());
    // HelixMovementPlugin owns the editor modes the clipboard actions are dispatched into.
    builder.add_plugin(HelixMovementPlugin).expect("movement plugin registers");
    builder.add_plugin(ClipboardPlugin::new()).expect("clipboard plugin registers");

    let _ = builder.build().expect("builder finalizes successfully");
}
