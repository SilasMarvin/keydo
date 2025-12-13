use std::sync::Arc;

use keydo::{Error, Keydo, init_logging};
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

    builder.build().run().await
}
