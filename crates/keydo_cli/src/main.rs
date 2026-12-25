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
use keydo_stdx::error::with_causes;
use keydo_types::ServerId;
use keydo_types::WindowId;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::Directive;

use crate::file_arg::FileArg;
use crate::setup::movement::Movement;

mod editor;
mod file_arg;
mod install;
mod run;
mod setup;
mod utils;

/// Why `kdc` failed. Its `Debug` is its message and every cause on one line, then any advice on
/// the next, since `main` returns it and Rust prints a returned error's `Debug`.
#[derive(Snafu)]
enum Error {
    #[snafu(transparent)]
    Setup { source: setup::SetupError },

    #[snafu(transparent)]
    Install { source: install::InstallError },

    #[snafu(transparent)]
    Editor { source: editor::EditorError },

    #[snafu(transparent)]
    Run { source: run::RunError },

    #[snafu(display("Could not parse the command line: {message}"))]
    Parse { message: String },

    #[snafu(whatever, display("{message}"))]
    Generic {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

impl std::fmt::Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&with_causes(self))?;
        match self {
            Self::Run { source } => match source.advice() {
                Some(advice) => write!(f, "\n{advice}"),
                None => Ok(()),
            },
            _ => Ok(()),
        }
    }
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

    #[arg(value_parser = clap::value_parser!(FileArg))]
    files: Vec<FileArg>,

    #[arg(short, long)]
    server: Option<ServerId>,

    #[arg(long, value_name = "ACTION")]
    action: Option<String>,

    #[arg(long, value_name = "WINDOW_ID")]
    origin_window: Option<WindowId>,

    #[arg(long, value_name = "CONFIG")]
    config: Option<PathBuf>,

    #[arg(long, value_name = "LANGUAGE", num_args = 0..)]
    fetch: Option<Vec<String>>,

    #[arg(long, value_name = "LANGUAGE", num_args = 0..)]
    build: Option<Vec<String>>,

    #[arg(short, long)]
    window: Option<WindowId>,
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
                        format!("Could not make an absolute path for {:?}", file.path)
                    })?;
                Ok(FileArg { path: absolute, ..file.clone() })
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
        ParseSnafu { message: "Choose only one command mode flag".to_string() }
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
                message: "Command modes take no files; omit the files or the mode flag".to_string(),
            }
        );
    } else {
        ensure!(
            args.window.is_none() && args.config.is_none(),
            ParseSnafu {
                message: "The flags --window and --config need a command mode flag".to_string()
            }
        );
    }

    ensure!(
        mode == CommandMode::Grammar || (args.fetch.is_none() && args.build.is_none()),
        ParseSnafu { message: "The flags --fetch and --build need --grammar".to_string() }
    );
    ensure!(
        !args.yes || mode == CommandMode::Setup,
        ParseSnafu { message: "The flag --yes goes only with --setup".to_string() }
    );
    ensure!(
        args.movement.is_none() || mode == CommandMode::Setup,
        ParseSnafu { message: "The flag --movement goes only with --setup".to_string() }
    );

    match mode {
        CommandMode::Setup => {
            ensure!(
                args.server.is_none()
                    && args.origin_window.is_none()
                    && args.action.is_none()
                    && args.window.is_none(),
                ParseSnafu {
                    message: "Only --config, --movement and --yes go with --setup".to_string(),
                }
            );
        }
        CommandMode::Install => {
            ensure!(
                args.config.is_some(),
                ParseSnafu { message: "The flag --install needs --config <PATH>".to_string() }
            );
            ensure!(
                args.server.is_none() && args.origin_window.is_none() && args.action.is_none(),
                ParseSnafu {
                    message: "Only the default run takes --server, --origin-window and --action"
                        .to_string(),
                }
            );
            ensure!(
                args.window.is_none(),
                ParseSnafu { message: "The flag --window does not go with --install".to_string() }
            );
        }
        CommandMode::Grammar => {
            ensure!(
                args.fetch.is_some() || args.build.is_some(),
                ParseSnafu { message: "The flag --grammar needs --fetch or --build".to_string() }
            );
            ensure!(
                args.fetch.is_none() || args.build.is_none(),
                ParseSnafu { message: "Choose one of --fetch and --build".to_string() }
            );
            ensure!(
                args.server.is_none() && args.origin_window.is_none() && args.action.is_none(),
                ParseSnafu {
                    message: "Only the default run takes --server, --origin-window and --action"
                        .to_string(),
                }
            );
            ensure!(
                args.action.is_none() && args.window.is_none() && args.config.is_none(),
                ParseSnafu {
                    message: "The flags --action, --window and --config do not go with --grammar"
                        .to_string(),
                }
            );
        }
        CommandMode::Runtime => {
            ensure!(
                args.server.is_none() && args.origin_window.is_none() && args.action.is_none(),
                ParseSnafu {
                    message: "Only the default run takes --server, --origin-window and --action"
                        .to_string(),
                }
            );
            ensure!(
                args.action.is_none() && args.window.is_none() && args.config.is_none(),
                ParseSnafu {
                    message: "The flags --action, --window and --config do not go with --runtime"
                        .to_string(),
                }
            );
        }
        CommandMode::Health => {
            ensure!(
                args.server.is_none() && args.origin_window.is_none() && args.action.is_none(),
                ParseSnafu {
                    message: "Only the default run takes --server, --origin-window and --action"
                        .to_string(),
                }
            );
            ensure!(
                args.action.is_none() && args.window.is_none() && args.config.is_none(),
                ParseSnafu { message: "No other command flag goes with --health".to_string() }
            );
        }
        CommandMode::ActionDispatch => {
            ensure!(
                args.server.is_some(),
                ParseSnafu { message: "The flag --action needs --server <ID>".to_string() }
            );
            ensure!(
                args.window.is_some(),
                ParseSnafu { message: "The flag --action needs --window <ID>".to_string() }
            );
            ensure!(
                args.action.is_some(),
                ParseSnafu { message: "Sending an action needs --action <ACTION>".to_string() }
            );
            ensure!(
                args.origin_window.is_none(),
                ParseSnafu {
                    message: "The flag --origin-window goes only with the default run".to_string(),
                }
            );
            ensure!(
                args.config.is_none(),
                ParseSnafu { message: "The flag --config does not go with --action".to_string() }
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
            eprintln!(
                "Could not parse the KEYDO_LOG filter {filter:?}: {}. Logging at info.",
                with_causes(&err)
            );
            EnvFilter::new("info")
        }
    };
    let tarpc_directive: Directive = "tarpc=warn".parse().expect("valid tarpc directive");
    env_filter = env_filter.add_directive(tarpc_directive);
    match keydo_server_common::logging::open_log_file(&path) {
        Ok(file) => {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .with_ansi(false)
                .event_format(keydo_server_common::logging::ComponentFormatter::new("client"))
                .with_writer(file)
                .try_init();
        }
        Err(err) => {
            if mode != CommandMode::Run && explicit_log_path.is_some() {
                eprintln!("Could not open the log file {}: {}", path.display(), with_causes(&err));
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
        message: "Could not enable terminal input modes".to_string(),
        source: Some(source.into()),
    })?;
    Ok(TuiGuard)
}

#[cfg(test)]
mod tests {
    use super::Error;
    use crate::run::RunError;

    #[test]
    fn a_failed_window_open_prints_its_causes_then_the_advice() {
        let source = RunError::InitRpc {
            source: tarpc::client::RpcError::Shutdown,
            location: snafu::location!(),
        };
        let printed = format!("{:?}", Error::Run { source });

        let (causes, advice) = printed.split_once('\n').expect("advice on its own line");
        assert!(causes.starts_with("Could not open a window on the editor server: "), "{causes}");
        assert!(
            advice.starts_with("This usually means the running server is from an incompatible")
        );
    }
}
