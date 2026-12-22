use std::sync::Arc;
use std::time::Duration;

use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::LayerId;
use keydo_core_actions::CloseWindow;
use keydo_core_actions::CoreActionsPlugin;
use keydo_core_actions::SaveBuffer;
use keydo_file_search::FileSearchPlugin;
use keydo_file_search::OpenFileSearch;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_jump_list::JumpListPlugin;
use keydo_live_grep::LiveGrepPlugin;
use keydo_live_grep::OpenLiveGrep;
use keydo_lsp::LspPlugin;
use keydo_notification_toast::NotificationToastPlugin;

#[tokio::main]
async fn main() -> Result<(), Error> {
    build_editor()?.run().await
}

fn build_editor() -> Result<Keydo, Error> {
    let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), keydo_multiplexer::detect());
    config.leader = KeySequence::char(' ');

    let mut builder = Keydo::builder(config, LoggingConfig::from_env())
        .add_plugin(CoreActionsPlugin::new())?
        .add_plugin(HelixMovementPlugin)?
        .add_plugin(JumpListPlugin)?
        .add_plugin(NotificationToastPlugin::new(Duration::from_secs(3), 3))?
        .add_plugin(LspPlugin::new())?
        .add_plugin(FileSearchPlugin::new())?
        .add_plugin(LiveGrepPlugin::new())?;

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);
    layer.bind::<EditorNormal>().action::<OpenFileSearch>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<OpenLiveGrep>().keys("Leader /");
    layer.bind::<EditorNormal>().action::<SaveBuffer>().keys("Ctrl+s");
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
