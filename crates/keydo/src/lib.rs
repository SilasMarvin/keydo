use std::any::TypeId;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;

use clap::Parser;
use futures::StreamExt;
use keydo_core::action::registry::ActionRegistry;
use keydo_core::action::registry::ActionRegistryError;
use keydo_core::action::registry::KeymapValidationError;
use keydo_core::buffer::store::BufferStore;
use keydo_core::catalog::CatalogError;
use keydo_core::config::GlobalConfig;
use keydo_core::extensions::GlobalExtensions;
use keydo_core::keymap::KeymapEditError;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::logging::ComponentFormatter;
use keydo_core::logging::open_log_file;
use keydo_core::plugin::dispatcher::MissingPluginOwner;
use keydo_core::plugin::dispatcher::PluginRegistry;
use keydo_core::plugin::requires::PluginRequirement;
use keydo_core::provider::RenderTables;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::runtime::GlobalRuntimeError;
use keydo_core::watch::FileWatcher;
use keydo_loader::config;
use keydo_server_common::KeydoServer;
use keydo_server_common::get_socket_path;
use keydo_server_common::remove_socket;
use tarpc::serde_transport;
use tarpc::server::Channel;
use tokio::net::UnixListener;
use tokio::task::JoinSet;
use tokio_serde::formats::MessagePack;

pub mod builder;
mod grammars;
mod health;
mod server;

use keydo_core::context::RuntimeEnv;
use keydo_core::context::RuntimeParts;
use keydo_core::live_config::LiveConfig;
use keydo_core::server::LoggingInfo;
use keydo_core::server::ServerSnapshot;
use snafu::prelude::*;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::FmtSubscriber;
use tracing_subscriber::filter::Directive;

use crate::builder::KeydoBuilder;
use crate::server::KeydoServerHandle;
use crate::server::runner::ServerMsg;
use crate::server::runner::ServerRunner;

/// Each requirement as a sentence, for the error that lists them.
fn unmet(missing: &[PluginRequirement]) -> String {
    let lines: Vec<_> = missing
        .iter()
        .map(|it| format!("{} requires {}, which was not added", it.plugin, it.required_name))
        .collect();
    lines.join("; ")
}

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum Error {
    #[snafu(display("File not found: {path:?}"))]
    ReadingFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(display("Error setting up plugin: {plugin_name}"))]
    PluginSetup {
        #[snafu(implicit)]
        location: snafu::Location,
        #[snafu(source(from(anyhow::Error, anyhow::Error::into_boxed_dyn_error)))]
        source: Box<dyn std::error::Error + Send + Sync>,
        plugin_name: String,
    },

    #[snafu(display("Could not start the server's runner"))]
    StartingRunner {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
    },

    #[snafu(display("Server socket error at {}", path.display()))]
    ServerSocket { path: PathBuf, source: std::io::Error },

    #[snafu(display("The server runner stopped unexpectedly"))]
    RunnerTask { source: tokio::task::JoinError },

    #[snafu(display("Could not start watching files"))]
    StartingWatcher {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
    },

    #[snafu(display("Plugin type already added (TypeId {type_id:?})"))]
    DuplicatePluginType {
        #[snafu(implicit)]
        location: snafu::Location,
        type_id: TypeId,
    },

    /// Surfaced by an [`Unchecked`](keydo_core::plugin::requires::Unchecked) builder's `build`.
    #[snafu(display("{}", unmet(missing)))]
    MissingRequiredPlugins {
        #[snafu(implicit)]
        location: snafu::Location,
        missing: Vec<PluginRequirement>,
    },

    /// Surfaced by [`crate::builder::KeydoBuilder::build`] when an
    /// `ActionKind::Plugin` entry's owner `TypeId` is not present in the
    /// loaded plugins list.
    #[snafu(display("Registered plugin action(s) have no loaded owner plugin: {missing:?}"))]
    MissingPluginForAction {
        #[snafu(implicit)]
        location: snafu::Location,
        missing: Vec<MissingPluginOwner>,
    },

    #[snafu(display("Could not register the widget and attachment actions: {source:#}"))]
    LinkedActions {
        #[snafu(implicit)]
        location: snafu::Location,
        #[snafu(source(false))]
        source: anyhow::Error,
    },

    /// A language names a formatter no plugin serves.
    #[snafu(display("{language} names the formatter '{formatter}', which no plugin serves"))]
    UnknownFormatter {
        #[snafu(implicit)]
        location: snafu::Location,
        language: String,
        formatter: String,
    },

    #[snafu(display("Mode ids registered more than once: {modes:?}"))]
    DuplicateModes {
        #[snafu(implicit)]
        location: snafu::Location,
        modes: Vec<keydo_core::mode::ModeId>,
    },

    #[snafu(transparent)]
    KeymapValidation { source: KeymapValidationError },

    /// An edit to a keymap layer named a binding that is not there.
    #[snafu(transparent)]
    KeymapEdit { source: KeymapEditError },

    #[snafu(transparent)]
    ActionRegistry { source: ActionRegistryError },

    /// An edit to a catalog named an entry that is missing, or already there.
    #[snafu(transparent)]
    Catalog { source: CatalogError },

    /// Surfaced by [`crate::builder::KeydoBuilder::build`] when the languages, themes or another
    /// catalog are invalid, or the configured theme is not among the themes.
    #[snafu(transparent)]
    Runtime {
        #[snafu(source(from(GlobalRuntimeError, Box::new)))]
        source: Box<GlobalRuntimeError>,
    },

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error + Send + Sync>, Some)))]
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    },
}

pub type KeydoResult<T> = Result<T, Error>;

pub type SplashFactory =
    Arc<dyn Fn() -> keydo_core::tui::widget::FocusEntry + Send + Sync + 'static>;

#[derive(Debug, Clone)]
pub struct LoggingConfig {
    pub path: PathBuf,
    pub filter: String,
}

impl LoggingConfig {
    pub fn from_env() -> Self {
        let filter = std::env::var("KEYDO_LOG").unwrap_or_else(|_| "info".to_string());
        let path = std::env::var("KEYDO_LOG_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| config::default_log_path());
        Self { path, filter }
    }

    pub fn install(&self) -> LoggingInfo {
        let (mut filter, used_filter) = match EnvFilter::try_new(&self.filter) {
            Ok(filter) => (filter, self.filter.clone()),
            Err(err) => {
                eprintln!(
                    "Invalid KEYDO_LOG filter {:?}: {err:?}. Falling back to info.",
                    self.filter
                );
                (EnvFilter::new("info"), "info".to_string())
            }
        };
        let tarpc_directive: Directive = "tarpc=warn".parse().expect("valid tarpc directive");
        let tantivy_directive: Directive = "tantivy=warn".parse().expect("valid tantivy directive");
        let regex_cursor_directive: Directive =
            "regex_cursor=warn".parse().expect("valid regex_cursor directive");
        let ignore_directive: Directive = "ignore=warn".parse().expect("valid ignore directive");
        filter = filter
            .add_directive(tarpc_directive)
            .add_directive(tantivy_directive)
            .add_directive(regex_cursor_directive)
            .add_directive(ignore_directive);
        let builder = FmtSubscriber::builder()
            .with_env_filter(filter)
            .with_ansi(false)
            .event_format(ComponentFormatter::new("server"));

        match open_log_file(&self.path) {
            Ok(file) => {
                let builder = builder.with_writer(file);
                if let Err(err) = builder.try_init() {
                    eprintln!("Failed to install global tracing subscriber: {err:?}");
                }
            }
            Err(err) => {
                eprintln!("Failed to open log file {:?}: {err:?}", self.path);
            }
        }

        LoggingInfo::new(self.path.clone(), used_filter)
    }
}

#[derive(Parser, Debug)]
#[command(version, about)]
#[command(group = clap::ArgGroup::new("mode").required(true))]
struct Args {
    /// Serve a workspace under this id
    #[arg(short, long, group = "mode")]
    server: Option<u64>,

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

pub struct Keydo {
    plugins: PluginRegistry,
    config: Arc<GlobalConfig>,
    runtime: Arc<GlobalRuntime>,
    actions: Arc<ActionRegistry>,
    keymaps: Arc<KeymapRegistry>,
    logging: LoggingInfo,
    splash_factory: Option<SplashFactory>,
    render: Arc<RenderTables>,
}

impl Keydo {
    pub fn builder(config: GlobalConfig, logging: LoggingConfig) -> KeydoBuilder {
        KeydoBuilder::new(config, logging)
    }

    /// Every action the editor was built with.
    pub fn actions(&self) -> &ActionRegistry {
        &self.actions
    }

    /// Runs what the command line asks for: a workspace server, or one of the jobs `kdc` hands to
    /// the installed editor because only it knows its languages.
    ///
    /// A failed job prints why and exits the process.
    pub async fn run(self) -> Result<(), Error> {
        let args = Args::parse();
        if let Some(server) = args.server {
            return self.serve(server).await;
        }

        let done = if let Some(languages) = args.fetch_grammars {
            grammars::of(&self.runtime, &languages).and_then(grammars::fetch)
        } else if let Some(languages) = args.build_grammars {
            grammars::of(&self.runtime, &languages).and_then(grammars::build)
        } else {
            let languages = args.health.unwrap_or_default();
            let report = health::report(&self.runtime, &languages).map_err(Into::into);
            report.map(|report| print!("{report}"))
        };
        if let Err(err) = done {
            eprintln!("Error: {}", snafu::Report::from_error(err));
            std::process::exit(1);
        }
        Ok(())
    }

    async fn serve(self, server: u64) -> Result<(), Error> {
        let (runner_tx, runner_rx) = tokio::sync::mpsc::unbounded_channel();
        let (live_config, live_config_writer) = LiveConfig::new(self.config, self.runtime);
        let env = RuntimeEnv::new(RuntimeParts {
            buffers: Arc::new(BufferStore::default()),
            live_config,
            actions: self.actions,
            keymaps: self.keymaps,
            render: self.render,
            globals: GlobalExtensions::new(),
            server_snapshot: ServerSnapshot::new(server, self.logging),
            watcher: FileWatcher::new().context(StartingWatcherSnafu)?,
            cwd: std::env::current_dir()
                .unwrap_or_else(|_| keydo_loader::config::fallback_base_dir()),
        });
        let runner = ServerRunner::new(
            env,
            live_config_writer,
            self.plugins,
            runner_tx.clone(),
            self.splash_factory,
        )
        .context(StartingRunnerSnafu)?;
        let socket_path = get_socket_path(server);
        let listener =
            UnixListener::bind(&socket_path).context(ServerSocketSnafu { path: &socket_path })?;
        let bound = std::fs::symlink_metadata(&socket_path)
            .context(ServerSocketSnafu { path: &socket_path })?;
        let runner = tokio::spawn(runner.run(runner_rx));
        let mut connections = JoinSet::new();
        let result = loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, _) = match accepted {
                        Ok(connection) => connection,
                        Err(err) => break Err(err),
                    };
                    let tx = runner_tx.clone();
                    connections.spawn(async move {
                        let window_id = Arc::new(OnceLock::new());
                        let handle = KeydoServerHandle::new(tx.clone(), Arc::clone(&window_id));
                        let codec = tokio_util::codec::LengthDelimitedCodec::builder();
                        let transport = serde_transport::new(
                            codec.new_framed(stream),
                            MessagePack::default(),
                        );
                        tarpc::server::BaseChannel::with_defaults(transport)
                            .execute(handle.serve())
                            .for_each_concurrent(None, std::convert::identity)
                            .await;
                        if let Some(&window_id) = window_id.get() {
                            let _ = tx.send(ServerMsg::CloseWindow { window_id });
                        }
                    });
                }
                finished = connections.join_next(), if !connections.is_empty() => {
                    if let Some(Err(err)) = finished {
                        tracing::error!("Client task failed: {err}");
                    }
                    if connections.is_empty() {
                        break Ok(());
                    }
                }
            }
        };
        if let Err(err) = remove_socket(&socket_path, &bound) {
            tracing::warn!("Could not clean up {}: {err}", socket_path.display());
        }
        drop(listener);
        let _ = runner_tx.send(ServerMsg::Shutdown);
        runner.await.context(RunnerTaskSnafu)?;
        result.context(ServerSocketSnafu { path: socket_path })
    }
}
