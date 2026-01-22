use std::path::PathBuf;
use std::path::{self};

use clap::Parser;
use crossterm::event::KeyboardEnhancementFlags;
use crossterm::event::PopKeyboardEnhancementFlags;
use crossterm::event::PushKeyboardEnhancementFlags;
use crossterm::execute;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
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

    #[snafu(display("Error parsing command line arguments: {message}"))]
    Parse { message: String },

    #[snafu(whatever, display("{message}"))]
    Generic {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

const HELP_TEMPLATE: &str = "{bin} {version}\n\
{about}\n\n\
{usage-heading} {usage}\n\n\
Open files (default):\n\
{tab}kdc [FILES]...\n\
{tab}-s, --server <SERVER>\n\
{tab}    --action <ACTION>\n\
{tab}    --origin-window <WINDOW_ID>\n\n\
Install (setup config for first run):\n\
{tab}kdc --install --config <PATH>\n\
\n\
Grammar (fetch/build tree-sitter grammars):\n\
{tab}kdc --grammar --fetch\n\
{tab}kdc --grammar --build --grammar-target <TARGET>\n\
\n\
Runtime (print runtime directories):\n\
{tab}kdc --runtime\n\
\n\
Health (run diagnostics):\n\
{tab}kdc --health\n\
\n\
Dispatch action (existing window):\n\
{tab}kdc --action <ACTION> --server <SERVER> --window <WINDOW>\n\
\n\
{after-help}";

#[derive(Parser, Debug)]
#[command(
    version,
    about = "Keydo is a non-opinionated modern text editor.",
    after_help = Args::examples(),
    help_template = HELP_TEMPLATE
)]
struct Args {
    #[arg(long)]
    install: bool,

    #[arg(long)]
    grammar: bool,

    #[arg(long)]
    runtime: bool,

    #[arg(long)]
    health: bool,

    files: Vec<PathBuf>,

    #[arg(short, long)]
    server: Option<u64>,

    #[arg(long, value_name = "ACTION")]
    action: Option<String>,

    #[arg(long, value_name = "WINDOW_ID")]
    origin_window: Option<u64>,

    #[arg(long, value_name = "CONFIG")]
    config: Option<PathBuf>,

    #[arg(long)]
    fetch: bool,

    #[arg(long)]
    build: bool,

    #[arg(long, value_name = "TARGET")]
    grammar_target: Option<String>,

    #[arg(short, long)]
    window: Option<u64>,
}

impl Args {
    fn examples() -> &'static str {
        "Examples:\n  kdc file.txt\n  kdc --install --config ~/.config/keydo/\n  kdc --grammar --fetch\n  kdc --grammar --build --grammar-target rust\n  kdc --runtime\n  kdc --health\n  kdc --action \"open_file\" --server 1 --window 2\n"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandMode {
    Run,
    Install,
    Grammar,
    Runtime,
    Health,
    ActionDispatch,
}

#[tokio::main]
#[snafu::report]
async fn main() -> Result<(), Error> {
    let args = Args::parse();
    let mode = validate_args(&args)?;
    init_logging(mode);

    match mode {
        CommandMode::Install => {
            let config = args.config.as_ref().expect("validated config when using --install");
            Ok(install::install(config)?)
        }
        CommandMode::Grammar => {
            if args.fetch {
                Ok(grammar::fetch()?)
            } else {
                Ok(grammar::build(args.grammar_target.clone())?)
            }
        }
        CommandMode::Runtime => Ok(runtime::dirs()?),
        CommandMode::Health => Ok(health::check()?),
        CommandMode::ActionDispatch => {
            let server = args.server.expect("validated server when using --action");
            let window = args.window.expect("validated window when using --action");
            let command = args.action.clone().expect("validated action when using --action");
            // TODO: Add a dispatch override flag when we decide how to expose it.
            Ok(run::dispatch_action_command_line(server, window, command).await?)
        }
        CommandMode::Run => run_command(&args).await,
    }
}

async fn run_command(args: &Args) -> Result<(), Error> {
    let files = if args.files.is_empty() {
        None
    } else {
        let absolute_files = args
            .files
            .iter()
            .cloned()
            .map(|val| {
                path::absolute(&val)
                    .with_whatever_context(|_| format!("Error creating absolute path for: {val:?}"))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Some(absolute_files)
    };

    // TODO: Maybe see if Terminal::new or Terminal::with_options that ratatui exposes will
    // allow setting the KeyboardEnhancementFlags
    let _keyboard_guard = enable_keyboard_enhancements().ok();
    let terminal = ratatui::init();
    let res = run::run(args.server, files, args.action.clone(), args.origin_window, terminal).await;

    Ok(res?)
}

fn validate_args(args: &Args) -> Result<CommandMode, Error> {
    let mut mode_count = 0;
    if args.install {
        mode_count += 1;
    }
    if args.grammar {
        mode_count += 1;
    }
    if args.runtime {
        mode_count += 1;
    }
    if args.health {
        mode_count += 1;
    }
    if args.window.is_some() {
        mode_count += 1;
    }

    ensure!(
        mode_count <= 1,
        ParseSnafu { message: "Choose only one command mode flag.".to_string() }
    );

    let mode = if args.install {
        CommandMode::Install
    } else if args.grammar {
        CommandMode::Grammar
    } else if args.runtime {
        CommandMode::Runtime
    } else if args.health {
        CommandMode::Health
    } else if args.window.is_some() {
        CommandMode::ActionDispatch
    } else {
        CommandMode::Run
    };

    if mode != CommandMode::Run {
        ensure!(
            args.files.is_empty(),
            ParseSnafu {
                message:
                    "Command modes do not accept file arguments. Omit files or drop the mode flag."
                        .to_string(),
            }
        );
    } else {
        ensure!(
            args.window.is_none() && args.config.is_none(),
            ParseSnafu { message: "--window/--config require a command mode flag.".to_string() }
        );
        ensure!(
            !args.fetch && !args.build && args.grammar_target.is_none(),
            ParseSnafu {
                message: "--fetch/--build/--grammar-target require --grammar.".to_string(),
            }
        );
    }

    match mode {
        CommandMode::Install => {
            ensure!(
                args.config.is_some(),
                ParseSnafu { message: "--install requires --config <PATH>.".to_string() }
            );
            ensure!(
                args.server.is_none() && args.origin_window.is_none() && args.action.is_none(),
                ParseSnafu {
                    message:
                        "--server/--origin-window/--action are only valid for the default run."
                            .to_string(),
                }
            );
            ensure!(
                args.window.is_none(),
                ParseSnafu { message: "--window is not valid with --install.".to_string() }
            );
        }
        CommandMode::Grammar => {
            ensure!(
                args.fetch || args.build,
                ParseSnafu { message: "--grammar requires --fetch or --build.".to_string() }
            );
            ensure!(
                !(args.fetch && args.build),
                ParseSnafu { message: "--fetch and --build are mutually exclusive.".to_string() }
            );
            if args.build {
                ensure!(
                    args.grammar_target.is_some(),
                    ParseSnafu {
                        message: "--build requires --grammar-target <TARGET>.".to_string(),
                    }
                );
            }
            if args.fetch {
                ensure!(
                    args.grammar_target.is_none(),
                    ParseSnafu {
                        message: "--grammar-target is only valid with --build.".to_string(),
                    }
                );
            }
            ensure!(
                args.server.is_none() && args.origin_window.is_none() && args.action.is_none(),
                ParseSnafu {
                    message:
                        "--server/--origin-window/--action are only valid for the default run."
                            .to_string(),
                }
            );
            ensure!(
                args.action.is_none() && args.window.is_none() && args.config.is_none(),
                ParseSnafu {
                    message: "--action/--window/--config are not valid with --grammar.".to_string(),
                }
            );
        }
        CommandMode::Runtime => {
            ensure!(
                !args.fetch && !args.build && args.grammar_target.is_none(),
                ParseSnafu {
                    message: "--runtime does not accept --fetch/--build/--grammar-target."
                        .to_string(),
                }
            );
            ensure!(
                args.server.is_none() && args.origin_window.is_none() && args.action.is_none(),
                ParseSnafu {
                    message:
                        "--server/--origin-window/--action are only valid for the default run."
                            .to_string(),
                }
            );
            ensure!(
                args.action.is_none() && args.window.is_none() && args.config.is_none(),
                ParseSnafu {
                    message: "--action/--window/--config are not valid with --runtime.".to_string(),
                }
            );
        }
        CommandMode::Health => {
            ensure!(
                args.server.is_none() && args.origin_window.is_none() && args.action.is_none(),
                ParseSnafu {
                    message:
                        "--server/--origin-window/--action are only valid for the default run."
                            .to_string(),
                }
            );
            ensure!(
                args.action.is_none()
                    && args.window.is_none()
                    && args.config.is_none()
                    && !args.fetch
                    && !args.build
                    && args.grammar_target.is_none(),
                ParseSnafu {
                    message: "No other command flags are valid with --health.".to_string(),
                }
            );
        }
        CommandMode::ActionDispatch => {
            ensure!(
                args.server.is_some(),
                ParseSnafu { message: "--action requires --server <ID>.".to_string() }
            );
            ensure!(
                args.window.is_some(),
                ParseSnafu { message: "--action requires --window <ID>.".to_string() }
            );
            ensure!(
                args.action.is_some(),
                ParseSnafu {
                    message: "Dispatching actions requires --action <ACTION>.".to_string()
                }
            );
            ensure!(
                args.origin_window.is_none(),
                ParseSnafu {
                    message: "--origin-window is only valid for the default run.".to_string(),
                }
            );
            ensure!(
                args.config.is_none()
                    && !args.fetch
                    && !args.build
                    && args.grammar_target.is_none(),
                ParseSnafu {
                    message:
                        "--config/--fetch/--build/--grammar-target are not valid with --action."
                            .to_string(),
                }
            );
        }
        CommandMode::Run => {}
    }

    Ok(mode)
}

fn init_logging(mode: CommandMode) {
    let filter = std::env::var("KEYDO_LOG").unwrap_or_else(|_| "info".to_string());
    let explicit_log_path = std::env::var_os("KEYDO_LOG_PATH");
    let path = match explicit_log_path.as_ref() {
        Some(path) => PathBuf::from(path),
        None => keydo_loader::config::default_log_path(),
    };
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
            if mode != CommandMode::Run && explicit_log_path.is_some() {
                eprintln!("Failed to open log file {:?}: {err:?}", path);
            }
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
