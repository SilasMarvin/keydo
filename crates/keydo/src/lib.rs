//! What an editor binary needs around [`keydo_core`]'s engine: the server process, its tarpc
//! socket and the render diff sent to each client, logging, and the grammar and health jobs `kdc`
//! hands to the editor.
//!
//! An editor's `main` awaits [`run`] on a function that builds an [`Editor`] with
//! [`EditorBuilder`](keydo_core::editor::EditorBuilder):
//!
//! ```no_run
//! # use keydo_core::config::GlobalConfig;
//! # use keydo_core::editor::{Editor, EditorBuilder};
//! # use keydo_core::theme::{NOCTIS_BORDO, Theme};
//! # fn config() -> GlobalConfig { unimplemented!() }
//! #[tokio::main]
//! async fn main() -> Result<(), keydo::Error> {
//!     keydo::run(build_editor).await
//! }
//!
//! fn build_editor() -> Result<Editor, keydo::Error> {
//!     let mut builder = EditorBuilder::new(config());
//!     builder.catalog_mut::<Theme>().get_mut(NOCTIS_BORDO)?;
//!     Ok(builder.build()?)
//! }
//! ```
//!
//! [`Error`] converts from the builder's, a catalog's and a keymap edit's errors, so
//! `build_editor` can use `?` on each. The leader is `GlobalConfig::leader`; a bad one is logged as
//! a warning, and the default leader stays.
use std::path::PathBuf;

use clap::Parser;
use keydo_core::catalog::CatalogError;
use keydo_core::editor::Editor;
use keydo_core::editor::EditorBuilderError;
use keydo_core::engine::Engine;
use keydo_core::engine::EngineStartError;
use keydo_core::keymap::KeymapEditError;
use keydo_core::logging::LoggingConfig;
use keydo_server_common::logging::ComponentFormatter;
use keydo_server_common::logging::open_log_file;
use keydo_server_common::remove_socket;
use keydo_server_common::socket_path;
use keydo_stdx::error::with_causes;
use keydo_types::ServerId;
use snafu::prelude::*;
use tokio::net::UnixListener;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::FmtSubscriber;
use tracing_subscriber::filter::Directive;

mod grammars;
mod health;
mod server;

/// Why an editor did not build or run.
///
/// Its `Debug` is its message and every cause on one line, as `main` returning it prints `Debug`.
#[derive(Snafu)]
#[non_exhaustive]
pub enum Error {
    /// A plugin did not set up, or the editor's plugins, keymaps or catalogs did not build.
    #[snafu(transparent)]
    Build { source: EditorBuilderError },

    /// The engine did not start.
    #[snafu(transparent)]
    Start { source: EngineStartError },

    #[snafu(display("Could not use the server socket at {}", path.display()))]
    ServerSocket { path: PathBuf, source: std::io::Error },

    #[snafu(display("Could not join the engine's task"))]
    EngineTask { source: tokio::task::JoinError },

    /// An edit to a keymap layer named a binding that is not there.
    #[snafu(transparent)]
    KeymapEdit { source: KeymapEditError },

    /// An edit to a catalog named an entry that is missing, or already there.
    #[snafu(transparent)]
    Catalog { source: CatalogError },

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error + Send + Sync>, Some)))]
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    },
}

impl std::fmt::Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&with_causes(self))
    }
}

/// Installs `logging` as the process's global tracing subscriber, returning it with the filter it
/// took: `info` in place of one that does not parse.
fn install_logging(logging: &LoggingConfig) -> LoggingConfig {
    let (mut filter, used_filter) = match EnvFilter::try_new(&logging.filter) {
        Ok(filter) => (filter, logging.filter.clone()),
        Err(err) => {
            eprintln!(
                "Could not parse the KEYDO_LOG filter {:?}: {}. Logging at info.",
                logging.filter,
                with_causes(&err)
            );
            (EnvFilter::new("info"), "info".to_string())
        }
    };
    let tarpc_directive: Directive = "tarpc=warn".parse().expect("valid tarpc directive");
    let regex_cursor_directive: Directive =
        "regex_cursor=warn".parse().expect("valid regex_cursor directive");
    let ignore_directive: Directive = "ignore=warn".parse().expect("valid ignore directive");
    filter = filter
        .add_directive(tarpc_directive)
        .add_directive(regex_cursor_directive)
        .add_directive(ignore_directive);
    let builder = FmtSubscriber::builder()
        .with_env_filter(filter)
        .with_ansi(false)
        .event_format(ComponentFormatter::new("server"));

    match open_log_file(&logging.path) {
        Ok(file) => {
            let builder = builder.with_writer(file);
            if let Err(err) = builder.try_init() {
                eprintln!(
                    "Could not install the global tracing subscriber: {}",
                    with_causes(&*err)
                );
            }
        }
        Err(err) => {
            eprintln!(
                "Could not open the log file {}: {}",
                logging.path.display(),
                with_causes(&err)
            );
        }
    }

    LoggingConfig::new(logging.path.clone(), used_filter)
}

#[derive(Parser, Debug)]
#[command(version, about)]
#[command(group = clap::ArgGroup::new("mode").required(true))]
struct Args {
    /// Serve a workspace under this id
    #[arg(short, long, group = "mode")]
    server: Option<ServerId>,

    /// Fetch the grammars of these languages and the ones embedded in them, or every grammar
    #[arg(long, group = "mode", value_name = "LANGUAGE", num_args = 0..)]
    fetch_grammars: Option<Vec<String>>,

    /// Build the grammars `--fetch-grammars` fetches for the same languages
    #[arg(long, group = "mode", value_name = "LANGUAGE", num_args = 0..)]
    build_grammars: Option<Vec<String>>,

    /// Report on the grammars and queries of these languages, or of every language
    #[arg(long, group = "mode", value_name = "LANGUAGE", num_args = 0..)]
    health: Option<Vec<String>>,
}

/// Builds the editor with `build` and runs what the command line asks of it: a workspace server,
/// or one of the jobs `kdc` hands to the installed editor because only it knows its languages.
///
/// Parses the command line first, so `--help` needs no editor. Then installs the logging
/// `KEYDO_LOG` and `KEYDO_LOG_PATH` ask for as this process's global tracing subscriber, so what
/// `build` logs reaches the log. A failed job prints why and exits the process.
pub async fn run(build: impl FnOnce() -> Result<Editor, Error>) -> Result<(), Error> {
    let args = Args::parse();
    let logging = install_logging(&LoggingConfig::from_env());
    let editor = build()?;
    if let Some(server) = args.server {
        return serve(editor, server, logging).await;
    }

    let runtime = editor.runtime();
    let done = if let Some(languages) = args.fetch_grammars {
        grammars::of(runtime, &languages).and_then(grammars::fetch)
    } else if let Some(languages) = args.build_grammars {
        grammars::of(runtime, &languages).and_then(grammars::build)
    } else {
        let languages = args.health.unwrap_or_default();
        let report = health::report(runtime, &languages).map_err(Into::into);
        report.map(|report| print!("{report}"))
    };
    if let Err(err) = done {
        eprintln!("{}", with_causes(&err));
        if let Some(advice) = err.advice() {
            eprintln!("{advice}");
        }
        std::process::exit(1);
    }
    Ok(())
}

async fn serve(editor: Editor, server: ServerId, logging: LoggingConfig) -> Result<(), Error> {
    let (engine, engine_handle) = Engine::new(editor, server, logging)?;
    let socket_path = socket_path(server);
    let listener =
        UnixListener::bind(&socket_path).context(ServerSocketSnafu { path: &socket_path })?;
    let bound = std::fs::symlink_metadata(&socket_path)
        .context(ServerSocketSnafu { path: &socket_path })?;
    let runner = tokio::spawn(engine.run());
    let result = server::accept(&listener, &engine_handle).await;
    if let Err(err) = remove_socket(&socket_path, &bound) {
        tracing::warn!("Could not clean up {}: {}", socket_path.display(), with_causes(&err));
    }
    drop(listener);
    let _ = engine_handle.shutdown();
    runner.await.context(EngineTaskSnafu)?;
    result.context(ServerSocketSnafu { path: socket_path })
}
