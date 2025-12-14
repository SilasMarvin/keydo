use std::sync::Arc;

use keydo::{Error, Keydo, init_logging};
use keydo_core::keymap::LayerId;
use keydo_core::mode::CoreNormal;
use keydo_core::settings::GlobalSettings;
use keydo_command_palette::CommandPalettePlugin;
use keydo_finder::FinderPlugin;
use keydo_simple_movement::SimpleMovementFactory;
use status_bar::StatusBarPlugin;

#[tokio::main]
async fn main() -> Result<(), Error> {
    init_logging();

    let mut builder = Keydo::builder(GlobalSettings {
        editor_movement: Arc::new(SimpleMovementFactory),
        ..Default::default()
    });

    let sb = StatusBarPlugin::new();
    builder.add_plugin(sb)?;

    let finder = FinderPlugin::new();
    builder.add_plugin(finder)?;

    let command_palette = CommandPalettePlugin::new();
    builder.add_plugin(command_palette)?;

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);
    layer.mode::<CoreNormal>().bind::<keydo_finder::OpenFinder>("Ctrl+g");
    layer.mode::<CoreNormal>().bind::<keydo_command_palette::OpenCommandPalette>(":");

    builder.build().run().await
}
