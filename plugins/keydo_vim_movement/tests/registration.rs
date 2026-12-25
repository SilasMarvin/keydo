//! Builds an editor with the plugin, which checks that every key it binds names an action the
//! plugins it requires register.

use std::sync::Arc;

use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_buffer_search::BufferSearchPlugin;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::config::GlobalConfig;
use keydo_core::test::runtime::RecordingMultiplexer;
use keydo_core_actions::CoreActionsPlugin;
use keydo_jump_list::JumpListPlugin;
use keydo_lsp::LspPlugin;
use keydo_vim_movement::VimMovementFactory;
use keydo_vim_movement::VimMovementPlugin;

#[test]
fn an_editor_builds_with_the_default_keys() {
    let multiplexer = Arc::new(RecordingMultiplexer::default());
    let config = GlobalConfig::new(Arc::new(VimMovementFactory), multiplexer);
    let builder = Keydo::builder(config, LoggingConfig::from_env());
    let builder = builder.add_plugin(VimMovementPlugin).expect("movement registers");
    let builder = builder.add_plugin(BufferSearchPlugin).expect("search registers");
    let builder = builder.add_plugin(CommandPalettePlugin::new()).expect("the palette registers");
    let builder = builder.add_plugin(JumpListPlugin).expect("the jump list registers");
    let builder = builder.add_plugin(LspPlugin::new()).expect("language servers register");
    let builder = builder.add_plugin(CoreActionsPlugin::new()).expect("core actions register");

    let _ = builder.build().expect("the editor builds");
}
