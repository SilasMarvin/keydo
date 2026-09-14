//! Headless check that the plugin registers cleanly: building the editor with
//! the buffer-search plugin (plus the movement plugin that owns the editor
//! modes it binds into) exercises action registration, the `SearchMode`
//! registration, and the keymap bindings — catching duplicate action IDs or
//! bindings to unregistered actions without needing a TTY.

use std::sync::Arc;

use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_buffer_search::BufferSearchPlugin;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::default_leader_sequence;
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_lsp::LspPlugin;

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

    let builder = Keydo::builder(config, LoggingConfig::from_env());
    // HelixMovementPlugin defines EditorNormal/EditorSelect, which the search
    // keymap binds into, so it must be registered first.
    let builder = builder.add_plugin(HelixMovementPlugin).expect("movement plugin registers");
    // And the helix keymap binds language-server actions, so its `Requires` names that plugin
    // and leaving it out here would not compile.
    let builder = builder.add_plugin(LspPlugin::new()).expect("language server registers");
    let builder = builder.add_plugin(BufferSearchPlugin).expect("buffer search registers");

    let _ = builder.build().expect("builder finalizes successfully");
}
