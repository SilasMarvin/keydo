use std::path::PathBuf;
use std::path::{self};

use clap::Parser;
use crossterm::event::KeyboardEnhancementFlags;
use crossterm::event::PopKeyboardEnhancementFlags;
use crossterm::event::PushKeyboardEnhancementFlags;
use crossterm::execute;
use snafu::ResultExt;
use snafu::Snafu;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::Directive;

mod grammar;
mod health;
mod install;
mod run;
mod runtime;
mod utils;

#[derive(Debug, Snafu)]
enum Error {
    #[snafu(transparent)]
    Install { source: install::InstallError },

    #[snafu(transparent)]
    Grammar { source: grammar::GrammarError },

    #[snafu(transparent)]
    Health { source: health::HealthError },

    #[snafu(transparent)]
    Runtime { source: runtime::RuntimeError },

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

        #[arg(long, value_name = "COMMAND")]
        action: Option<String>,

        #[arg(long, value_name = "WINDOW_ID")]
        origin_window: Option<u64>,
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
    Grammar {
        #[command(subcommand)]
        command: GrammarCommand,
    },
    Runtime {
        #[command(subcommand)]
        command: RuntimeCommand,
    },
    Health {
        #[command(subcommand)]
        command: HealthCommand,
    },
}

#[derive(Parser, Debug)]
enum GrammarCommand {
    Fetch,
    Build {
        #[arg(long)]
        target: Option<String>,
    },
}

#[derive(Parser, Debug)]
enum HealthCommand {
    Check,
}

#[derive(Parser, Debug)]
enum RuntimeCommand {
    Dirs,
}

#[tokio::main]
#[snafu::report]
async fn main() -> Result<(), Error> {
    init_logging();
    let args = Args::parse();

    match args.command {
        Command::Install { config } => Ok(install::install(&config)?),
        Command::Grammar { command } => match command {
            GrammarCommand::Fetch => Ok(grammar::fetch()?),
            GrammarCommand::Build { target } => Ok(grammar::build(target)?),
        },
        Command::Runtime { command } => match command {
            RuntimeCommand::Dirs => Ok(runtime::dirs()?),
        },
        Command::Health { command } => match command {
            HealthCommand::Check => Ok(health::check()?),
        },
        Command::Run { files, server, action, origin_window } => {
            let files = if let Some(files) = files {
                let absolute_files = files
                    .into_iter()
                    .map(|val| {
                        path::absolute(&val).with_whatever_context(|_| {
                            format!("Error creating absolute path for: {val:?}")
                        })
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                Some(absolute_files)
            } else {
                None
            };

            // TODO: Maybe see if Terminal::new or Terminal::with_options that ratatui exposes will
            // allow setting the KeyboardEnhancementFlags
            let _keyboard_guard = enable_keyboard_enhancements().ok();
            let terminal = ratatui::init();
            let res = run::run(server, files, action, origin_window, terminal).await;

            Ok(res?)
        }
        Command::Action { server, window, command } => {
            // TODO: Add a dispatch override flag when we decide how to expose it.
            Ok(run::dispatch_action_command_line(server, window, command).await?)
        }
    }
}

fn init_logging() {
    let filter = std::env::var("KEYDO_LOG").unwrap_or_else(|_| "info".to_string());
    let path = std::env::var("KEYDO_LOG_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| keydo_loader::config::default_log_path());
    let mut env_filter = match EnvFilter::try_new(&filter) {
        Ok(filter) => filter,
        Err(err) => {
            eprintln!("Invalid KEYDO_LOG filter {:?}: {err:?}. Falling back to info.", filter);
            EnvFilter::new("info")
        }
    };
    let tarpc_directive: Directive = "tarpc=warn".parse().expect("valid tarpc directive");
    env_filter = env_filter.add_directive(tarpc_directive);
    match keydo_core::logging::open_log_file(&path) {
        Ok(file) => {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .with_ansi(false)
                .event_format(keydo_core::logging::ComponentFormatter::new("client"))
                .with_writer(file)
                .try_init();
        }
        Err(err) => {
            eprintln!("Failed to open log file {:?}: {err:?}", path);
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
