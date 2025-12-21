use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use clap::Parser;
use futures::StreamExt;
use keydo_core::action::KeymapValidationError;
use keydo_core::plugin::RunnablePlugin;
use keydo_core::settings::GlobalSettings;
use keydo_server_common::KeydoServer;
use keydo_server_common::get_socket_path;
use tarpc::serde_transport;
use tarpc::server::Channel;
use tarpc::tokio_util;
use tokio::net::UnixListener;
use tokio::sync::Notify;

pub mod builder;
mod server;

use snafu::prelude::*;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::FmtSubscriber;
use tracing_subscriber::filter::Directive;

use crate::builder::KeydoBuilder;
use crate::server::KeydoServerHandle;
use crate::server::runner::RunnerDispatchSink;
use crate::server::runner::ServerRunner;

#[derive(Debug, Snafu)]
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
        source: Box<dyn std::error::Error>,
        plugin_name: String,
    },

    #[snafu(transparent)]
    KeymapValidation { source: KeymapValidationError },

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

pub type KeydoResult<T> = Result<T, Error>;

pub fn init_logging() {
    let mut filter = EnvFilter::from_env("KEYDO_LOG");
    let tarpc_directive: Directive = "tarpc=warn".parse().expect("valid tarpc directive");
    let tantivy_directive: Directive = "tantivy=warn".parse().expect("valid tantivy directive");
    filter = filter.add_directive(tarpc_directive).add_directive(tantivy_directive);
    let builder = FmtSubscriber::builder().with_env_filter(filter);

    // TODO: Get the log file
    let file = fs::File::create("log.txt").unwrap();
    let builder = builder.with_writer(file);

    if let Err(e) = builder.try_init() {
        eprintln!("Failed to install global tracing subscriber: {e:?}");
    }
}

#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    #[arg(short, long)]
    server: u32,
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
            println!("Last client disconnected. Shutting down.");
            self.state.shutdown_notify.notify_waiters();
        }
    }
}

pub struct Keydo {
    plugins: Vec<Box<dyn RunnablePlugin>>,
    settings: Arc<GlobalSettings>,
    actions: Arc<keydo_core::action::ActionRegistry>,
    keymaps: Arc<keydo_core::keymap::KeymapRegistry>,
}

impl Keydo {
    pub fn builder(settings: GlobalSettings) -> KeydoBuilder {
        KeydoBuilder::new(settings)
    }

    pub async fn run(self) -> Result<(), Error> {
        let args = Args::parse();

        self.actions.validate_keymaps(&self.keymaps)?;

        let (runner_tx, runner_rx) = tokio::sync::mpsc::unbounded_channel();
        let dispatch_sink = std::sync::Arc::new(RunnerDispatchSink::new(runner_tx.clone()));
        let runner = ServerRunner::new(
            self.plugins,
            self.settings,
            self.actions,
            self.keymaps,
            dispatch_sink,
        );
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


                    let local_keydo_server = KeydoServerHandle::new(runner_tx.clone());

                    tokio::spawn(async move {
                        let _guard = ConnectionGuard { state: state_clone };

                        let codec_builder = tokio_util::codec::LengthDelimitedCodec::builder();
                        let server_transport =
                            serde_transport::new(codec_builder.new_framed(stream), tokio_serde::formats::Json::default());

                        let server = tarpc::server::BaseChannel::with_defaults(server_transport);

                        server
                            .execute(local_keydo_server.serve())
                            .for_each(|response| async move {
                                tokio::spawn(response);
                            })
                            .await;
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
