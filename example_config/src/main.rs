use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::LayerId;
use keydo_core::keymap::default_leader_sequence;
use keydo_core::mode::Mode;
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_core_actions::CloseWindowArgs;
use keydo_core_actions::CoreActionsPlugin;
use keydo_finder::FinderPlugin;
use keydo_line_numbers::LineNumberConfig;
use keydo_line_numbers::LineNumberPlugin;
use keydo_line_numbers::RelativeConfig;
use keydo_line_numbers::RelativeCurrentLine;
use keydo_live_grep::LiveGrepPlugin;
use keydo_notification_toast::NotificationToastPlugin;
use keydo_simple_movement::EditorNormal;
use keydo_simple_movement::SimpleMovementFactory;
use keydo_simple_movement::SimpleMovementPlugin;
use keydo_simple_movement::actions::MoveCharPayload;
use keydo_simple_movement::actions::MoveLineDownPayload;
use keydo_simple_movement::actions::MoveLineUpPayload;
use keydo_status_bar::StatusBarPlugin;

#[tokio::main]
async fn main() -> Result<(), Error> {
    //////////////////////////////////////////////////////////
    // Multiplexer Configuration
    //////////////////////////////////////////////////////////
    const ZELLIJ_FLOAT_ARGS: &[&str] = &[
        "run", "-f", "-c", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%", "--",
        "bash", "-c", "{script}",
    ];
    const ZELLIJ_NEW_WINDOW_ARGS: &[&str] = &["run", "-c", "--", "bash", "-c", "{script}"];
    let zellij_multiplexer = MultiplexerConfig::new(
        CommandTemplate { program: "zellij", args: ZELLIJ_FLOAT_ARGS },
        CommandTemplate { program: "zellij", args: ZELLIJ_NEW_WINDOW_ARGS },
    )?;

    //////////////////////////////////////////////////////////
    // Global Config
    //////////////////////////////////////////////////////////
    let config = GlobalConfig {
        editor_movement: Arc::new(SimpleMovementFactory),
        editor: EditorConfig::default(),
        leader: default_leader_sequence(),
        multiplexer: zellij_multiplexer,
        theme: ThemeConfig::default(),
    };

    //////////////////////////////////////////////////////////
    // Editor + Plugins
    //////////////////////////////////////////////////////////
    let mut builder = Keydo::builder(config, LoggingConfig::from_env());
    builder.add_plugin(CoreActionsPlugin::new())?;

    builder.add_plugin(SimpleMovementPlugin)?;

    let sb = StatusBarPlugin::new();
    builder.add_plugin(sb)?;

    let toast = NotificationToastPlugin::new(Duration::from_secs(3), 3);
    builder.add_plugin(toast)?;

    let finder = FinderPlugin::new();
    builder.add_plugin(finder)?;

    let live_grep = LiveGrepPlugin::new();
    builder.add_plugin(live_grep)?;

    let command_palette = CommandPalettePlugin::new();
    builder.add_plugin(command_palette)?;

    let line_numbers = LineNumberPlugin::new(LineNumberConfig::Hybrid {
        relative: RelativeConfig {
            // TODO: Should ModeId just be a TypeAlias so we don't have to call .into()
            // Is there an even better way to do this?
            //
            // TODO: We really only want to disable visual on insert but that doesn't exist yet
            enabled_modes: vec![EditorNormal::ID.into()],
            disabled_modes: Vec::new(),
            current_line: RelativeCurrentLine::Absolute,
        },
        show_on_virtual: false,
        show_on_wrapped: false,
    });
    builder.add_plugin(line_numbers)?;

    //////////////////////////////////////////////////////////
    // Keymaps
    //////////////////////////////////////////////////////////
    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);

    //////////////////////////////////////////////////////////
    // Close
    //////////////////////////////////////////////////////////
    //
    // TODO: Allow .action when the payload implements Default
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_core_actions::CloseWindow, CloseWindowArgs>(CloseWindowArgs {
            window_id: None,
        })
        .keys("Ctrl+q");

    //////////////////////////////////////////////////////////
    // Keymaps: Editor UI
    //////////////////////////////////////////////////////////
    layer
        .bind::<EditorNormal>()
        .func(|ctx| {
            let mut command = Command::new("yazi");
            command.env("KEYDO_YAZI_CONTEXT", "picker");
            command.run_in_pane(ctx, LaunchMode::Float)?;
            Ok(())
        })
        .keys("Leader e");

    layer.bind::<EditorNormal>().func(|_ctx| std::panic!()).keys("Ctrl+d");

    layer.bind::<EditorNormal>().action::<keydo_finder::OpenFinder>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<keydo_live_grep::OpenLiveGrep>().keys("Leader g");
    layer.bind::<EditorNormal>().action::<keydo_command_palette::OpenCommandPalette>().keys(":");

    //////////////////////////////////////////////////////////
    // Keymaps: Movement
    //////////////////////////////////////////////////////////
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_simple_movement::actions::MoveLineDown, MoveLineDownPayload>(
            MoveLineDownPayload { count: 10 },
        )
        .keys("Ctrl+l");

    //////////////////////////////////////////////////////////
    // Keymaps: Arrow Keys
    //////////////////////////////////////////////////////////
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
