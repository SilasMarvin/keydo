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
    builder.add_plugin(LspPlugin::new()).expect("language server plugin registers");

    let _ = builder.build().expect("builder finalizes successfully");
}

/// The keymap binds `g d`, `Leader k` and `Leader c f` to actions this plugin does not own, so
/// a config that takes the helix keys has to take the language server plugin with them. That
/// is a real constraint on what a config may leave out, and the point of pinning it here is
/// that it is caught while the editor is being assembled — not on the user's next startup.
#[test]
fn the_keys_this_plugin_does_not_own_are_refused_without_their_plugin() {
    let mut builder = Keydo::builder(config(), LoggingConfig::from_env());
    builder.add_plugin(HelixMovementPlugin).expect("movement plugin registers");

    let err = builder.build().err().expect("a keymap naming unregistered actions is refused");

    let message = err.to_string();
    assert!(message.contains("keydo_lsp"), "and says which action: {message}");
}
