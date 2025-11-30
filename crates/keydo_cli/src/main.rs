use std::path::PathBuf;
use std::path::{self};

use clap::Parser;
use crossterm::terminal::disable_raw_mode;
use crossterm::terminal::enable_raw_mode;
use snafu::ResultExt;
use snafu::Snafu;
use url::Url;

mod install;
mod run;

#[derive(Debug, Snafu)]
enum Error {
    #[snafu(transparent)]
    Install { source: install::InstallError },

    #[snafu(transparent)]
    Run { source: run::RunError },

    #[snafu(whatever, display("{message}"))]
    Generic {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    files: Option<Vec<PathBuf>>,

    #[arg(short, long)]
    config: Option<PathBuf>,

    #[arg(short, long)]
    install: bool,

    #[arg(short, long)]
    server: Option<u32>,
}

#[tokio::main]
#[snafu::report]
async fn main() -> Result<(), Error> {
    let args = Args::parse();

    if args.install {
        let path = args.config.unwrap();
        Ok(install::install(&path)?)
    } else {
        let files = if let Some(files) = args.files {
            let absolute_files = files
                .into_iter()
                .map(|val| {
                    path::absolute(&val).with_whatever_context(|_| {
                        format!("Error creating absolute path for: {val:?}")
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?;

            let urls = absolute_files
                .into_iter()
                .map(|af| {
                    Url::from_file_path(&af).map_err(|_| Error::Generic {
                        message: format!("Error creating url from path: {af:?}"),
                        source: None,
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?;

            Some(urls)
        } else {
            None
        };

        enable_raw_mode().expect("Error enabling raw_mode");
        let res = run::run(args.server, files).await;
        disable_raw_mode().expect("Error disabling raw_mode");

        Ok(res?)
    }
}
