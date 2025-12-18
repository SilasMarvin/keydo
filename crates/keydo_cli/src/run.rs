use std::io::Stdout;
use std::io::{self};
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;

use crossterm::cursor::MoveTo;
use crossterm::cursor::SetCursorStyle;
use crossterm::cursor::Show;
use crossterm::event::read;
use crossterm::execute;
use keydo_core::tui::widget::cursor::CursorStyle as CoreCursorStyle;
use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoServerClient;
use keydo_server_common::RenderResult;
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
    render: RenderResult,
) -> Result<CompletedFrame<'a>, RunError> {
    let frame = terminal
        .draw(|frame| {
            frame.buffer_mut().merge(&render.buffer);
        })
        .context(DrawTerminalSnafu)?;

    apply_cursor(&render)?;

    Ok(frame)
}

// TODO: Hide cursor if its not provided on RenderResult?
fn apply_cursor(render: &RenderResult) -> Result<(), RunError> {
    let Some(cursor) = &render.cursor else {
        return Ok(());
    };

    let style = match (cursor.primary.style, cursor.primary.blink) {
        (CoreCursorStyle::Block, true) => SetCursorStyle::BlinkingBlock,
        (CoreCursorStyle::Block, false) => SetCursorStyle::SteadyBlock,
        (CoreCursorStyle::Underline, true) => SetCursorStyle::BlinkingUnderScore,
        (CoreCursorStyle::Underline, false) => SetCursorStyle::SteadyUnderScore,
        (CoreCursorStyle::Bar, true) => SetCursorStyle::BlinkingBar,
        (CoreCursorStyle::Bar, false) => SetCursorStyle::SteadyBar,
    };

    execute!(
        std::io::stdout(),
        Show,
        style,
        MoveTo(cursor.primary.position.0, cursor.primary.position.1),
    )
    .context(DrawTerminalSnafu)?;

    Ok(())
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

    let render = match client.render(context::current()).await.context(RPCSnafu)? {
        ServerResponse::Ok(render) => render,
        ServerResponse::Err(e) => {
            panic!("{e}")
        }
    };
    draw(&mut terminal, render)?;

    loop {
        let event = read().context(CrosstermEventSnafu)?;
        let res = client
            .handle_event(context::current(), ClientEvent::Term(event))
            .await
            .context(RPCSnafu)?;

        match res {
            ServerResponse::Ok(res) => match res {
                ServerEventResponse::ReDraw(render) => {
                    draw(&mut terminal, render)?;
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
