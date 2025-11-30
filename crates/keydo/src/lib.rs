use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use ahash::AHashMap;
use clap::Parser;
use futures::StreamExt;
use keydo_server_common::KeydoServer;
use keydo_server_common::get_socket_path;
use snafu::ResultExt;
use tarpc::serde_transport;
use tarpc::server::Channel;
use tarpc::tokio_serde::formats::Json;
use tarpc::tokio_util;
use tokio::net::UnixListener;
use tokio::net::UnixSocket;
use tokio::net::UnixStream;
use tokio::sync::Notify;
use tokio::sync::RwLock;

pub mod action;
pub mod buffer;
pub mod builder;
mod server;

use snafu::prelude::*;

use crate::action::Action;
use crate::buffer::Buffer;
use crate::builder::KeydoBuilder;
use crate::server::KeydoServerImpl;

#[derive(Debug, Snafu)]
pub enum Error {
    #[snafu(display("File not found: {path:?}"))]
    ReadingFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

pub type KeydoResult<T> = Result<T, Error>;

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

pub struct Keydo {}

impl Keydo {
    pub fn builder() -> KeydoBuilder {
        KeydoBuilder::default()
    }

    pub async fn run(&self) {
        let args = Args::parse();

        let keydo_server = KeydoServerImpl { buffers: Arc::new(RwLock::new(AHashMap::new())) };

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

                    let local_keydo_server = keydo_server.clone();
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
    }
}
