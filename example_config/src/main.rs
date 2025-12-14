use std::sync::Arc;

use crossterm::event::KeyCode;
use crossterm::event::KeyModifiers;
use keydo::{Error, Keydo, init_logging};
use keydo_core::action::ActionId;
use keydo_core::action::ActionMetadata;
use keydo_core::keymap::Binding;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::LayerId;
use keydo_core::mode::ModeId;
use keydo_core::settings::GlobalSettings;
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

    builder
        .actions_mut()
        .register(
            ActionId::new("core.log_test"),
            ActionMetadata { title: Some("Log Test".into()), ..Default::default() },
            |_ctx| {
                tracing::error!("action fired: core.log_test");
            },
        )
        .unwrap();

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);
    layer.bindings.push(Binding {
        mode: ModeId::new("core.normal"),
        sequence: KeySequence::new(vec![KeyChord { code: KeyCode::Char('g'), modifiers: KeyModifiers::CONTROL }]),
        action: ActionId::new("core.log_test"),
    });

    builder.build().run().await
}
