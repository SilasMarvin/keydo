use std::any::TypeId;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use clap::Parser;
use futures::StreamExt;
use keydo_core::action::registry::ActionRegistry;
use keydo_core::action::registry::ActionRegistryError;
use keydo_core::action::registry::KeymapValidationError;
use keydo_core::buffer::store::BufferStore;
use keydo_core::config::GlobalConfig;
use keydo_core::extensions::GlobalExtensions;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::logging::ComponentFormatter;
use keydo_core::logging::open_log_file;
use keydo_core::multiplexer::MultiplexerError;
use keydo_core::plugin::dispatcher::MissingPluginOwner;
use keydo_core::plugin::dispatcher::PluginRegistry;
use keydo_core::plugin::requires::PluginRequirement;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::runtime::GlobalRuntimeError;
use keydo_core::watch::FileWatcher;
use keydo_loader::config;
use keydo_server_common::KeydoServer;
use keydo_server_common::get_socket_path;
use tarpc::serde_transport;
use tarpc::server::Channel;
use tarpc::tokio_util;
use tokio::net::UnixListener;
use tokio::sync::Notify;
use tokio_serde::formats::MessagePack;

pub mod builder;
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

    #[snafu(display("Mode ids registered more than once: {modes:?}"))]
    DuplicateModes {
        #[snafu(implicit)]
        location: snafu::Location,
        modes: Vec<keydo_core::mode::ModeId>,
    },

    #[snafu(transparent)]
    KeymapValidation { source: KeymapValidationError },

    #[snafu(transparent)]
    ActionRegistry { source: ActionRegistryError },

    #[snafu(transparent)]
    Multiplexer { source: MultiplexerError },

    #[snafu(display("Failed to load theme '{name}'"))]
    ThemeLoad {
        name: String,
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
struct Args {
    #[arg(short, long)]
    server: u64,
}

struct ConnectionGuardState {
    count: AtomicUsize,
    shutdown_notify: Notify,
}

struct ConnectionGuard {
    state: Arc<ConnectionGuardState>,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        // Decrement the counter
        let previous_count = self.state.count.fetch_sub(1, Ordering::SeqCst);

        // If the count was 1, it is now 0. It's time to shut down.
        if previous_count == 1 {
            tracing::debug!("Last client disconnected. Shutting down.");
            self.state.shutdown_notify.notify_waiters();
        }
    }
}

pub struct Keydo {
    plugins: PluginRegistry,
    config: Arc<GlobalConfig>,
    actions: Arc<ActionRegistry>,
    keymaps: Arc<KeymapRegistry>,
    logging: LoggingInfo,
    splash_factory: Option<SplashFactory>,
    gutters: Arc<keydo_core::tui::widget::document::gutter::GlobalGutterRegistry>,
    decorations: Arc<keydo_core::tui::widget::document::decoration::GlobalDecorationRegistry>,
    layouts: Arc<keydo_core::tui::widget::document::layout::GlobalLayoutRegistry>,
}

impl Keydo {
    pub fn builder(config: GlobalConfig, logging: LoggingConfig) -> KeydoBuilder {
        KeydoBuilder::new(config, logging)
    }

    pub async fn run(self) -> Result<(), Error> {
        let args = Args::parse();

        let (runner_tx, runner_rx) = tokio::sync::mpsc::unbounded_channel();
        let runtime = Arc::new(
            GlobalRuntime::new(self.config.as_ref())
                .context(ThemeLoadSnafu { name: self.config.theme.name.clone() })?,
        );
        let (live_config, live_config_writer) = LiveConfig::new(self.config, runtime);
        let env = RuntimeEnv::new(RuntimeParts {
            buffers: Arc::new(BufferStore::default()),
            live_config,
            actions: self.actions,
            keymaps: self.keymaps,
            gutters: self.gutters,
            decorations: self.decorations,
            layouts: self.layouts,
            globals: GlobalExtensions::new(),
            server_snapshot: ServerSnapshot::new(args.server, self.logging),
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
        tokio::spawn(runner.run(runner_rx));

        let connection_guard_state = Arc::new(ConnectionGuardState {
            shutdown_notify: Notify::new(),
            count: AtomicUsize::new(0),
        });

        let socket_path = get_socket_path(args.server);
        let listener = UnixListener::bind(&socket_path).unwrap();

        loop {
            tokio::select! {
                accept_result = listener.accept() => {
                    let (stream, _address) = accept_result.unwrap();

                    // Increment here, decrement is handled automatically by the drop
                    // implementation of ConnectionGuard
                    connection_guard_state.count.fetch_add(1, Ordering::SeqCst);
                    let state_clone = connection_guard_state.clone();


                    let window_id = Arc::new(OnceLock::new());
                    let local_keydo_server = KeydoServerHandle::new(runner_tx.clone(), Arc::clone(&window_id));
                    let local_runner_tx = runner_tx.clone();

                    tokio::spawn(async move {
                        let _guard = ConnectionGuard { state: state_clone };

                        let codec_builder = tokio_util::codec::LengthDelimitedCodec::builder();
                        let server_transport = serde_transport::new(
                            codec_builder.new_framed(stream),
                            MessagePack::default(),
                        );

                        let server = tarpc::server::BaseChannel::with_defaults(server_transport);

                        server
                            .execute(local_keydo_server.serve())
                            .for_each(|response| async move {
                                tokio::spawn(response);
                            })
                            .await;


                        if let Some(window_id) = window_id.get() {
                            let _ = local_runner_tx.send(server::runner::ServerMsg::CloseWindow { window_id: *window_id });
                        }
                    });
                }

                _ = connection_guard_state.shutdown_notify.notified() => {
                    break;
                }
            }
        }

        Ok(())
    }
}
