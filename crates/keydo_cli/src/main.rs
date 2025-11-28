use clap::Parser;
use snafu::Snafu;
use std::path::PathBuf;

#[derive(Debug, Snafu)]
enum Error {
    #[snafu(transparent)]
    Keydo { source: keydo::Error },

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    #[arg(short, long)]
    wasm: Option<PathBuf>,
}

#[tokio::main]
#[snafu::report]
async fn main() -> Result<(), Error> {
    let args = Args::parse();

    let Some(wasm_path) = args.wasm else {
        panic!("wasm argument is required");
    };

    let key = keydo::Keydo::new(wasm_path).await?;

    Ok(())
}
