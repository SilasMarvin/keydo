use std::sync::Arc;

use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::keymap::LayerId;
use keydo_core::settings::GlobalSettings;
use keydo_core_actions::CoreActionsPlugin;
use keydo_file_explorer::FileExplorerPlugin;
use keydo_finder::FinderPlugin;
use keydo_simple_movement::EditorNormal;
use keydo_simple_movement::SimpleMovementFactory;
use keydo_simple_movement::SimpleMovementPlugin;
use keydo_simple_movement::actions::MoveCharPayload;
use keydo_simple_movement::actions::MoveLineDownPayload;
use keydo_simple_movement::actions::MoveLineUpPayload;
use status_bar::StatusBarPlugin;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let mut builder = Keydo::builder(
        GlobalSettings { editor_movement: Arc::new(SimpleMovementFactory), ..Default::default() },
        LoggingConfig::from_env(),
    );

    builder.add_plugin(SimpleMovementPlugin)?;

    let sb = StatusBarPlugin::new();
    builder.add_plugin(sb)?;

    let finder = FinderPlugin::new();
    builder.add_plugin(finder)?;

    let command_palette = CommandPalettePlugin::new();
    builder.add_plugin(command_palette)?;

    builder.add_plugin(CoreActionsPlugin::new())?;
    builder.add_plugin(FileExplorerPlugin::new())?;

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);

    // Finder keys
    layer.bind::<EditorNormal>().action::<keydo_finder::OpenFinder>().keys("Ctrl+g");

    // Command Pallete
    layer.bind::<EditorNormal>().action::<keydo_command_palette::OpenCommandPalette>().keys(":");

    // Editor Movement
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_simple_movement::actions::MoveLineDown, MoveLineDownPayload>(
            MoveLineDownPayload { count: 10 },
        )
        .keys("Ctrl+l");

    // Arrow keys
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_simple_movement::actions::MoveCharLeft, MoveCharPayload>(
            MoveCharPayload { count: 1 },
        )
        .keys("Left");

    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_simple_movement::actions::MoveCharRight, MoveCharPayload>(
            MoveCharPayload { count: 1 },
        )
        .keys("Right");

    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_simple_movement::actions::MoveLineUp, MoveLineUpPayload>(
            MoveLineUpPayload { count: 1 },
        )
        .keys("Up");

    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_simple_movement::actions::MoveLineDown, MoveLineDownPayload>(
            MoveLineDownPayload { count: 1 },
        )
        .keys("Down");

    builder.build().run().await
}
