use keydo::{Keydo, init_logging};
use keydo_simple_movement::SimpleMovementPlugin;
use status_bar::StatusBarPlugin;

#[tokio::main]
async fn main() {
    init_logging();

    let mut builder = Keydo::builder();

    // Add plugins
    let p = SimpleMovementPlugin::new();
    builder.add_plugin(p);

    let sb = StatusBarPlugin::new();
    builder.add_plugin(sb);

    builder.build().run().await;
}
