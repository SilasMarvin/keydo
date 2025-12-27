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
    #[command(subcommand)]
    command: Command,
}

// TODO: Make run the default command?
#[derive(Parser, Debug)]
enum Command {
    Run {
        files: Option<Vec<PathBuf>>,

        #[arg(short, long)]
        server: Option<u32>,
    },
    Install {
        #[arg(short, long)]
        config: PathBuf,
    },
    Action {
        #[arg(short, long)]
        server: u32,

        #[arg(short, long)]
        window: u64,

        #[arg(short, long, value_name = "COMMAND")]
        command: String,
    },
}

#[tokio::main]
#[snafu::report]
async fn main() -> Result<(), Error> {
    let args = Args::parse();

    match args.command {
        Command::Install { config } => Ok(install::install(&config)?),
        Command::Run { files, server } => {
            let files = if let Some(files) = files {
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

            // TODO: Maybe see if Terminal::new or Terminal::with_options that ratatui exposes will
            // allow setting the KeyboardEnhancementFlags
            let _keyboard_guard = enable_keyboard_enhancements().ok();
            let terminal = ratatui::init();
            let res = run::run(server, files, terminal).await;

            Ok(res?)
        }
        Command::Action { server, window, command } => {
            // TODO: Add a dispatch override flag when we decide how to expose it.
            Ok(run::dispatch_action_command_line(server, window, command).await?)
        }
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
