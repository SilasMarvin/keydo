use keydo::Keydo;

#[tokio::main]
async fn main() {
    let builder = Keydo::builder();

    builder.build().run().await;
}
