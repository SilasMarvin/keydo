use std::sync::Arc;

use keydo::Error;
use keydo::Keydo;
use keydo::init_logging;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::keymap::LayerId;
use keydo_core::settings::GlobalSettings;
use keydo_finder::FinderPlugin;
use keydo_simple_movement::EditorNormal;
use keydo_simple_movement::SimpleMovementFactory;
use keydo_simple_movement::SimpleMovementPlugin;
use keydo_simple_movement::actions::MoveLineDownPayload;
use status_bar::StatusBarPlugin;

#[tokio::main]
async fn main() -> Result<(), Error> {
    init_logging();

    let mut builder = Keydo::builder(GlobalSettings {
        editor_movement: Arc::new(SimpleMovementFactory),
        ..Default::default()
    });

    builder.add_plugin(SimpleMovementPlugin)?;

    let sb = StatusBarPlugin::new();
    builder.add_plugin(sb)?;

    let finder = FinderPlugin::new();
    builder.add_plugin(finder)?;

    let command_palette = CommandPalettePlugin::new();
    builder.add_plugin(command_palette)?;

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);

    // Finder keys
    layer.bind::<EditorNormal>().action::<keydo_finder::OpenFinder>().keys("Ctrl+g");

    // Command Pallete
    layer.bind::<EditorNormal>().action::<keydo_command_palette::OpenCommandPalette>().keys(":");

    // Editor movement
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_simple_movement::actions::MoveLineDown, MoveLineDownPayload>(
            MoveLineDownPayload { count: 10 },
        )
        .keys("Enter");

    builder.build().run().await
}
