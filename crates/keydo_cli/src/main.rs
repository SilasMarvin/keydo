use std::path::PathBuf;
use std::path::{self};

use clap::Parser;
use crossterm::event::DisableBracketedPaste;
use crossterm::event::DisableFocusChange;
use crossterm::event::EnableBracketedPaste;
use crossterm::event::EnableFocusChange;
use crossterm::event::KeyboardEnhancementFlags;
use crossterm::event::PopKeyboardEnhancementFlags;
use crossterm::event::PushKeyboardEnhancementFlags;
use crossterm::execute;
use crossterm::style::Print;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::Directive;

use crate::setup::movement::Movement;

mod editor;
mod install;
mod run;
mod setup;
mod utils;

#[derive(Debug, Snafu)]
enum Error {
    #[snafu(transparent)]
    Setup { source: setup::SetupError },

    #[snafu(transparent)]
    Install { source: install::InstallError },

    #[snafu(transparent)]
    Editor { source: editor::EditorError },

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
Setup (create your editor, interactively):\n\
{tab}kdc --setup [--config <PATH>] [--movement <MOVEMENT>] [--yes]\n\n\
Install (build and install your editor):\n\
{tab}kdc --install --config <PATH>\n\n\
Grammar (fetch/build tree-sitter grammars):\n\
{tab}kdc --grammar --fetch [LANGUAGE]...\n\
{tab}kdc --grammar --build [LANGUAGE]...\n\n\
Runtime (print runtime directories):\n\
{tab}kdc --runtime\n\n\
Health (run diagnostics):\n\
{tab}kdc --health\n\n\
Dispatch action (existing window):\n\
{tab}kdc --action <ACTION> --server <SERVER> --window <WINDOW>\n\n\
{after-help}";

#[derive(Parser, Debug)]
#[command(
    version,
    about = "Keydo is a modern configurable text editor.",
    after_help = Args::examples(),
    help_template = HELP_TEMPLATE
)]
struct Args {
    #[arg(long)]
    setup: bool,

    #[arg(long)]
    yes: bool,

    #[arg(long, value_enum, value_name = "MOVEMENT")]
    movement: Option<Movement>,

    #[arg(long)]
    install: bool,

    #[arg(long)]
    grammar: bool,

    #[arg(long)]
    runtime: bool,

    #[arg(long)]
    health: bool,

    #[arg(value_parser = clap::value_parser!(keydo_core_actions::OpenFileArgs))]
    files: Vec<keydo_core_actions::OpenFileArgs>,

    #[arg(short, long)]
    server: Option<u64>,

    #[arg(long, value_name = "ACTION")]
    action: Option<String>,

    #[arg(long, value_name = "WINDOW_ID")]
    origin_window: Option<u64>,

    #[arg(long, value_name = "CONFIG")]
    config: Option<PathBuf>,

    #[arg(long, value_name = "LANGUAGE", num_args = 0..)]
    fetch: Option<Vec<String>>,

    #[arg(long, value_name = "LANGUAGE", num_args = 0..)]
    build: Option<Vec<String>>,

    #[arg(short, long)]
    window: Option<u64>,
}

impl Args {
    fn examples() -> &'static str {
        "Examples:\n  kdc file.txt\n  kdc --setup\n  kdc --install --config ~/.config/keydo/\n  kdc --grammar --fetch rust python\n  kdc --grammar --build rust python\n  kdc --runtime\n  kdc --health\n  kdc --action \"keydo_core_actions.open_file Cargo.toml\" --server 1 --window 2\n"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandMode {
    Run,
    Setup,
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
        CommandMode::Setup => Ok(setup::setup(args.config.as_deref(), args.movement, args.yes)?),
        CommandMode::Install => {
            let config = args.config.as_ref().expect("validated config when using --install");
            Ok(install::install(config)?)
        }
        CommandMode::Grammar => {
            if let Some(languages) = &args.fetch {
                Ok(editor::fetch_grammars(languages)?)
            } else {
                Ok(editor::build_grammars(args.build.as_deref().unwrap_or_default())?)
            }
        }
        CommandMode::Runtime => {
            let user_dir = keydo_loader::config::user_runtime_dir();
            println!("Directories searched for grammars/, in order:");
            for (index, dir) in keydo_loader::runtime_dirs().iter().enumerate() {
                let state = if dir.exists() { "exists" } else { "missing" };
                let label = if *dir == user_dir { " (user)" } else { "" };
                println!("{:>2}. {} ({state}){label}", index + 1, dir.display());
            }
            Ok(())
        }
        CommandMode::Health => Ok(editor::health()?),
        CommandMode::ActionDispatch => {
            let server = args.server.expect("validated server when using --action");
            let window = args.window.expect("validated window when using --action");
            let command = args.action.clone().expect("validated action when using --action");
            Ok(run::dispatch_action_command_line(server, window, command).await?)
        }
        CommandMode::Run => run_command(&args).await,
    }
}

async fn run_command(args: &Args) -> Result<(), Error> {
    let files = if args.files.is_empty() {
        None
    } else {
        let parsed: Result<Vec<_>, Error> = args
            .files
            .iter()
            .map(|file| {
                let absolute = path::absolute(&file.path)
                    .with_whatever_context::<_, String, Error>(|_| {
                        format!("Error creating absolute path for: {:?}", file.path)
                    })?;
                Ok(keydo_core_actions::OpenFileArgs { path: absolute, position: file.position })
            })
            .collect();
        Some(parsed?)
    };

    let _tui_guard = enable_tui()?;
    let terminal = ratatui::init();
    let res = run::run(args.server, files, args.action.clone(), args.origin_window, terminal).await;

    Ok(res?)
}

fn validate_args(args: &Args) -> Result<CommandMode, Error> {
    let mut mode_count = 0;
    if args.setup {
        mode_count += 1;
    }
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

    let mode = if args.setup {
        CommandMode::Setup
    } else if args.install {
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
    }

    ensure!(
        mode == CommandMode::Grammar || (args.fetch.is_none() && args.build.is_none()),
        ParseSnafu { message: "--fetch/--build require --grammar.".to_string() }
    );
    ensure!(
        !args.yes || mode == CommandMode::Setup,
        ParseSnafu { message: "--yes is only valid with --setup.".to_string() }
    );
    ensure!(
        args.movement.is_none() || mode == CommandMode::Setup,
        ParseSnafu { message: "--movement is only valid with --setup.".to_string() }
    );

    match mode {
        CommandMode::Setup => {
            ensure!(
                args.server.is_none()
                    && args.origin_window.is_none()
                    && args.action.is_none()
                    && args.window.is_none(),
                ParseSnafu {
                    message: "Only --config, --movement and --yes are valid with --setup."
                        .to_string(),
                }
            );
        }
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
                args.fetch.is_some() || args.build.is_some(),
                ParseSnafu { message: "--grammar requires --fetch or --build.".to_string() }
            );
            ensure!(
                args.fetch.is_none() || args.build.is_none(),
                ParseSnafu { message: "--fetch and --build are mutually exclusive.".to_string() }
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
                    message: "--action/--window/--config are not valid with --grammar.".to_string(),
                }
            );
        }
        CommandMode::Runtime => {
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
                args.action.is_none() && args.window.is_none() && args.config.is_none(),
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
                args.config.is_none(),
                ParseSnafu { message: "--config is not valid with --action.".to_string() }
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

struct TuiGuard;

impl Drop for TuiGuard {
    fn drop(&mut self) {
        let _ = execute!(
            std::io::stdout(),
            Print("\x1b[?2026l"),
            DisableBracketedPaste,
            DisableFocusChange,
            PopKeyboardEnhancementFlags
        );
        // NOTE: ratatui::restore() handles:
        // - Exiting alternate screen
        // - Disabling raw mode
        // - Restoring cursor visibility
        // - Restoring original terminal state
        ratatui::restore();
    }
}

fn enable_tui() -> Result<TuiGuard, Error> {
    // Push keyboard enhancement flags for kitty keyboard protocol support.
    // These will be popped and terminal state restored in TuiGuard::drop.
    execute!(
        std::io::stdout(),
        EnableBracketedPaste,
        EnableFocusChange,
        PushKeyboardEnhancementFlags(
            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
        )
    )
    .map_err(|source| Error::Generic {
        message: "Failed to enable terminal input modes".to_string(),
        source: Some(source.into()),
    })?;
    Ok(TuiGuard)
}
