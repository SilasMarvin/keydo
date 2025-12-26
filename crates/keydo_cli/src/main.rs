use std::path::PathBuf;
use std::path::{self};

use clap::Parser;
use crossterm::event::KeyboardEnhancementFlags;
use crossterm::event::PopKeyboardEnhancementFlags;
use crossterm::event::PushKeyboardEnhancementFlags;
use crossterm::execute;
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

        let _keyboard_guard = enable_keyboard_enhancements().ok();
        let terminal = ratatui::init();
        let res = run::run(args.server, files, terminal).await;

        Ok(res?)
    }
}

struct KeyboardEnhancementGuard;

impl Drop for KeyboardEnhancementGuard {
    fn drop(&mut self) {
        let _ = execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
}

fn enable_keyboard_enhancements() -> Result<KeyboardEnhancementGuard, Error> {
    // NOTE: I'm not going to pretend that I fully understand the kitty keyboard protocol entirely
    // and what flags we want set here. I don't believe we actually use the info from
    // `REPORT_ALTERNATE_KEYS`` but it may be useful for some during debugging so I'll leave it
    // for now.
    execute!(
        std::io::stdout(),
        PushKeyboardEnhancementFlags(
            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
        )
    )
    .map_err(|source| Error::Generic {
        message: "Failed to enable keyboard enhancement flags".to_string(),
        source: Some(source.into()),
    })?;
    Ok(KeyboardEnhancementGuard)
}
