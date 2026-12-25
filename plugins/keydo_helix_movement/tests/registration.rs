//! Headless check that the default keymap compiles against the actions it binds: building the
//! editor exercises action registration and keymap resolution, catching a binding that names an
//! unregistered action or two bindings claiming the same keys, without needing a TTY.

use std::sync::Arc;

use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_buffer_search::BufferSearchPlugin;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::config::GlobalConfig;
use keydo_core::test::runtime::RecordingMultiplexer;
use keydo_core_actions::CoreActionsPlugin;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_jump_list::JumpListPlugin;
use keydo_lsp::LspPlugin;

fn config() -> GlobalConfig {
    let multiplexer = Arc::new(RecordingMultiplexer::default());

    GlobalConfig::new(Arc::new(HelixMovementFactory), multiplexer)
}

#[test]
fn plugin_registers_and_builds() {
    let builder = Keydo::builder(config(), LoggingConfig::from_env());
    let builder = builder.add_plugin(HelixMovementPlugin).expect("movement plugin registers");
    let builder = builder.add_plugin(LspPlugin::new()).expect("language server registers");
    let builder = builder.add_plugin(JumpListPlugin).expect("jump list registers");
    let builder = builder.add_plugin(CoreActionsPlugin::new()).expect("core actions register");
    let builder = builder.add_plugin(BufferSearchPlugin).expect("buffer search registers");
    let builder = builder.add_plugin(CommandPalettePlugin::new()).expect("palette registers");

    let _ = builder.build().expect("builder finalizes successfully");
}
