use std::io::Stdout;
use std::io::{self};
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;

use crossterm::event::read;
use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoServerClient;
use keydo_server_common::ServerEventResponse;
use keydo_server_common::ServerResponse;
use keydo_server_common::get_socket_path;
use ratatui::CompletedFrame;
use ratatui::Terminal;
use ratatui::prelude::CrosstermBackend;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use tarpc::client;
use tarpc::context;
use tarpc::serde_transport;
use tokio::net::UnixStream;
use tokio_serde::formats::Json;
use url::Url;

#[derive(Debug, Snafu)]
pub enum RunError {
    #[snafu(display("Error connecting to keydo_user_instance: {source:?}"))]
    ConnectingToUnixStream {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Spawning keydo_user_instance: {source:?}"))]
    SpawningKeydoUserInstance {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Error with RPC request to keydo_user_instance: {source:?}"))]
    RPC {
        source: tarpc::client::RpcError,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Error reading terminal event: {source:?}"))]
    CrosstermEvent {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Error drawing terminal: {source:?}"))]
    DrawTerminal {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(whatever, display("{message}"))]
    Generic {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

fn draw<'a>(
    terminal: &'a mut Terminal<CrosstermBackend<Stdout>>,
    buffer: ratatui::buffer::Buffer,
) -> Result<CompletedFrame<'a>, RunError> {
    terminal
        .draw(|frame| {
            frame.buffer_mut().merge(&buffer);
        })
        .context(DrawTerminalSnafu)
}

async fn get_client(server_id: Option<u32>) -> Result<KeydoServerClient, RunError> {
    let codec_builder = tokio_util::codec::LengthDelimitedCodec::builder();

    if let Some(server_id) = server_id {
        let socket_path = get_socket_path(server_id);
        let conn = UnixStream::connect(&socket_path).await.context(ConnectingToUnixStreamSnafu)?;

        Ok(KeydoServerClient::new(
            client::Config::default(),
            serde_transport::new(codec_builder.new_framed(conn), Json::default()),
        )
        .spawn())
    } else {
        let server_id: u32 = rand::random();

        // TODO: Add error handling??? I'm not sure how we want to do this yet?
        Command::new("keydo_user_instance")
            .arg("--server")
            .arg(server_id.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context(SpawningKeydoUserInstanceSnafu)?;

        let socket_path = get_socket_path(server_id);

        // Wait for socket to appear
        let mut wait_attempts = 0;
        while !socket_path.exists() && wait_attempts < 20 {
            tokio::time::sleep(Duration::from_millis(wait_attempts * 2)).await;
            wait_attempts += 1;
        }

        let conn = UnixStream::connect(&socket_path).await.context(ConnectingToUnixStreamSnafu)?;
        Ok(KeydoServerClient::new(
            client::Config::default(),
            serde_transport::new(codec_builder.new_framed(conn), Json::default()),
        )
        .spawn())
    }
}

pub async fn run(
    server_id: Option<u32>,
    files: Option<Vec<Url>>,
    mut terminal: Terminal<CrosstermBackend<Stdout>>,
) -> Result<(), RunError> {
    let client = get_client(server_id).await.unwrap();

    let (terminal_width, terminal_height) =
        crossterm::terminal::size().whatever_context("Error reading terminal size")?;

    if let ServerResponse::Err(e) =
        client.init(context::current(), terminal_width, terminal_height).await.context(RPCSnafu)?
    {
        panic!("{e}")
    }

    if let Some(file) = files {
        for f in file {
            if let ServerResponse::Err(e) = client
                .handle_event(context::current(), ClientEvent::Open(f))
                .await
                .context(RPCSnafu)?
            {
                panic!("{e}")
            }
        }
    }

    let buffer = match client.render(context::current()).await.context(RPCSnafu)? {
        ServerResponse::Ok(buffer) => buffer,
        ServerResponse::Err(e) => {
            panic!("{e}")
        }
    };
    draw(&mut terminal, buffer)?;

    loop {
        let event = read().context(CrosstermEventSnafu)?;
        let res = client
            .handle_event(context::current(), ClientEvent::Term(event))
            .await
            .context(RPCSnafu)?;

        match res {
            ServerResponse::Ok(res) => match res {
                ServerEventResponse::ReDraw(buffer) => {
                    draw(&mut terminal, buffer)?;
                }
                ServerEventResponse::Nop => continue,
                ServerEventResponse::Exit => break,
            },
            ServerResponse::Err(e) => {
                panic!("{e}");
            }
        }
    }

    Ok(())
}
