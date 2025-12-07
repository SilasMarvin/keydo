use keydo::{Keydo, init_logging};
use keydo_simple_movement::SimpleMovementPlugin;

#[tokio::main]
async fn main() {
    init_logging();

    let mut builder = Keydo::builder();

    // Add plugins
    let p = SimpleMovementPlugin::new();
    builder.add_plugin(p);

    builder.build().run().await;
}
