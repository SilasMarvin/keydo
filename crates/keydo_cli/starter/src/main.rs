use std::sync::Arc;
use std::time::Duration;

use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_buffer_list::BufferListPlugin;
use keydo_buffer_list::OpenBufferList;
use keydo_buffer_search::BufferSearchPlugin;
use keydo_command_palette::CommandPalettePlugin;
use keydo_command_palette::OpenCommandPalette;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::LayerId;
use keydo_core_actions::CloseWindow;
use keydo_core_actions::CoreActionsPlugin;
use keydo_core_actions::NewScratchBuffer;
use keydo_core_actions::SaveAs;
use keydo_core_actions::SaveBuffer;
use keydo_file_search::FileSearchPlugin;
use keydo_file_search::OpenFileSearch;
use keydo_flash::FlashPlugin;
use keydo_git::GitPlugin;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_jump_list::JumpListPlugin;
use keydo_line_numbers::LineNumberConfig;
use keydo_line_numbers::LineNumberPlugin;
use keydo_live_grep::LiveGrepPlugin;
use keydo_live_grep::OpenLiveGrep;
use keydo_lsp::LspPlugin;
use keydo_notification_toast::NotificationToastPlugin;
use keydo_splash::Splash;
use keydo_splash::build_splash_factory;
use keydo_theme_picker::OpenThemePicker;
use keydo_theme_picker::ThemePickerPlugin;
use keydo_which_key::WhichKeyPlugin;

mod status_line;

#[tokio::main]
async fn main() -> Result<(), Error> {
    build_editor()?.run().await
}

fn build_editor() -> Result<Keydo, Error> {
    let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), keydo_multiplexer::detect());
    config.leader = KeySequence::char(' ');
    config.theme = ThemeConfig::from_env();

    let mut builder = Keydo::builder(config, LoggingConfig::from_env())
        .add_plugin(CoreActionsPlugin::new())?
        .add_plugin(HelixMovementPlugin)?
        .add_plugin(JumpListPlugin)?
        .add_plugin(FlashPlugin)?
        .add_plugin(BufferSearchPlugin)?
        .add_plugin(GitPlugin::new())?
        .add_plugin(LspPlugin::new())?
        .add_plugin(FileSearchPlugin::new())?
        .add_plugin(LiveGrepPlugin::new())?
        .add_plugin(BufferListPlugin::new())?
        .add_plugin(ThemePickerPlugin::new())?
        .add_plugin(CommandPalettePlugin::new())?
        .add_plugin(NotificationToastPlugin::new(Duration::from_secs(3), 3))?
        .add_plugin(LineNumberPlugin::new(LineNumberConfig::Absolute {
            show_on_virtual: false,
            show_on_wrapped: false,
        }))?
        .add_plugin(status_line::status_line())?
        // Lists the keys that can follow an unfinished sequence.
        .add_plugin(WhichKeyPlugin::default())?
        .set_splash_factory(build_splash_factory);

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);
    layer.bind::<Splash>().action::<NewScratchBuffer>().keys("n");
    layer.bind::<Splash>().action::<OpenCommandPalette>().keys(":");
    layer.bind::<Splash>().action::<OpenFileSearch>().keys("f");
    layer.bind::<Splash>().action::<OpenLiveGrep>().keys("/");
    layer.bind::<Splash>().action::<OpenBufferList>().keys("b");
    layer.bind::<Splash>().action::<CloseWindow>().keys("q");

    layer.bind::<EditorNormal>().action::<OpenCommandPalette>().keys(":");
    layer.bind::<EditorNormal>().action::<OpenFileSearch>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<OpenLiveGrep>().keys("Leader /");
    layer.bind::<EditorNormal>().action::<OpenBufferList>().keys("Leader b");
    layer.bind::<EditorNormal>().action::<OpenThemePicker>().keys("Leader t");
    layer.bind::<EditorNormal>().action::<SaveBuffer>().keys("Ctrl+s");
    layer.bind::<EditorNormal>().action::<SaveAs>().keys("Leader w");
    layer.bind::<EditorNormal>().action::<CloseWindow>().keys("Ctrl+q");

    builder.build()
}

#[cfg(test)]
mod tests {
    /// Fails when a key binding names an action no registered plugin provides.
    #[test]
    fn editor_builds() {
        super::build_editor().unwrap();
    }
}
