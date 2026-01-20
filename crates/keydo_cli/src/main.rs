use std::path::PathBuf;
use std::path::{self};

use clap::Parser;
use clap::ValueEnum;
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
Arguments:\n\
{tab}[FILES]...\n\n\
Options:\n\
{tab}--cmd <CMD>              [possible values: install, action, grammar, runtime, health]\n\
{tab}-h, --help               Print help\n\
{tab}-V, --version            Print version\n\n\
Run (default):\n\
{tab}-s, --server <SERVER>\n\
{tab}    --action <ACTION>\n\
{tab}    --origin-window <WINDOW_ID>\n\n\
Install:\n\
{tab}--config <CONFIG>\n\n\
Grammar:\n\
{tab}--fetch\n\
{tab}--build\n\
{tab}--grammar-target <TARGET>\n\n\
Runtime:\n\
{tab}--cmd runtime\n\n\
Action:\n\
{tab}-s, --server <SERVER>\n\
{tab}-w, --window <WINDOW>\n\
{tab}    --action <ACTION>\n\
{tab}    --origin-window <WINDOW_ID>\n\n\
{after-help}";

#[derive(Parser, Debug)]
#[command(
    version,
    about = "Keydo is a non-opinionated modern text editor.",
    after_help = Args::examples(),
    help_template = HELP_TEMPLATE
)]
struct Args {
    #[arg(long, value_enum, value_name = "CMD")]
    cmd: Option<CommandMode>,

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
        "Examples:\n  kdc file.txt\n  kdc --cmd install --config ~/.config/keydo/\n  kdc --cmd grammar --fetch\n  kdc --cmd grammar --build --grammar-target rust\n  kdc --cmd runtime\n  kdc --cmd action --server 1 --window 2 --action \"open_file\"\n"
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CommandMode {
    Install,
    Action,
    Grammar,
    Runtime,
    Health,
}

#[tokio::main]
#[snafu::report]
async fn main() -> Result<(), Error> {
    init_logging();
    let args = Args::parse();
    validate_args(&args)?;

    match args.cmd {
        Some(CommandMode::Install) => {
            let config = args.config.as_ref().expect("validated config when using --cmd install");
            Ok(install::install(config)?)
        }
        Some(CommandMode::Grammar) => {
            if args.fetch {
                Ok(grammar::fetch()?)
            } else {
                Ok(grammar::build(args.grammar_target.clone())?)
            }
        }
        Some(CommandMode::Runtime) => Ok(runtime::dirs()?),
        Some(CommandMode::Health) => Ok(health::check()?),
        Some(CommandMode::Action) => {
            let server = args.server.expect("validated server when using --cmd action");
            let window = args.window.expect("validated window when using --cmd action");
            let command = args.action.clone().expect("validated action when using --cmd action");
            // TODO: Add a dispatch override flag when we decide how to expose it.
            Ok(run::dispatch_action_command_line(server, window, command).await?)
        }
        None => run_command(&args).await,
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

fn validate_args(args: &Args) -> Result<(), Error> {
    if args.cmd.is_some() {
        ensure!(
            args.files.is_empty(),
            ParseSnafu {
                message: "Command modes do not accept file arguments. Omit files or drop --cmd."
                    .to_string(),
            }
        );
    } else {
        ensure!(
            args.window.is_none() && args.config.is_none(),
            ParseSnafu { message: "--window/--config require --cmd.".to_string() }
        );
        ensure!(
            !args.fetch && !args.build && args.grammar_target.is_none(),
            ParseSnafu { message: "--fetch/--build/--grammar-target require --cmd.".to_string() }
        );
    }

    match args.cmd {
        Some(CommandMode::Install) => {
            ensure!(
                args.config.is_some(),
                ParseSnafu { message: "--cmd install requires --config <PATH>.".to_string() }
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
                args.action.is_none() && args.window.is_none(),
                ParseSnafu {
                    message: "--action/--window are only valid with --cmd action.".to_string(),
                }
            );
        }
        Some(CommandMode::Grammar) => {
            ensure!(
                args.fetch || args.build,
                ParseSnafu { message: "--cmd grammar requires --fetch or --build.".to_string() }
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
                    message: "--action/--window/--config are not valid with --cmd grammar."
                        .to_string(),
                }
            );
        }
        Some(CommandMode::Runtime) => {
            ensure!(
                !args.fetch && !args.build && args.grammar_target.is_none(),
                ParseSnafu {
                    message: "--cmd runtime does not accept --fetch/--build/--grammar-target."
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
                    message: "--action/--window/--config are not valid with --cmd runtime."
                        .to_string(),
                }
            );
        }
        Some(CommandMode::Health) => {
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
                    message: "No other command flags are valid with --cmd health.".to_string(),
                }
            );
        }
        Some(CommandMode::Action) => {
            ensure!(
                args.server.is_some(),
                ParseSnafu { message: "--cmd action requires --server <ID>.".to_string() }
            );
            ensure!(
                args.window.is_some(),
                ParseSnafu { message: "--cmd action requires --window <ID>.".to_string() }
            );
            ensure!(
                args.action.is_some(),
                ParseSnafu { message: "--cmd action requires --action <ACTION>.".to_string() }
            );
            ensure!(
                args.config.is_none()
                    && !args.fetch
                    && !args.build
                    && args.grammar_target.is_none(),
                ParseSnafu {
                    message:
                        "--config/--fetch/--build/--grammar-target are not valid with --cmd action."
                            .to_string(),
                }
            );
        }
        None => {}
    }

    Ok(())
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
