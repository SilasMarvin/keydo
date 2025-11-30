use std::io::{self};
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;

use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoServerClient;
use keydo_server_common::get_socket_path;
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

    #[snafu(whatever, display("{message}"))]
    Generic {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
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

pub async fn run(server_id: Option<u32>, files: Option<Vec<Url>>) -> Result<(), RunError> {
    let client = get_client(server_id).await.unwrap();

    if let Some(file) = files {
        for f in file {
            let res = client
                .handle_event(context::current(), ClientEvent::Open(f))
                .await
                .context(RPCSnafu)?;
            println!("{:?}", res);
        }
    }

    let res = client.hello(context::current(), "test".to_string()).await.unwrap();
    println!("{:?}", res);

    // loop {
    //     // let event = read()?;
    //
    //     // match read()? {
    //     //     Event::FocusGained => println!("FocusGained"),
    //     //     Event::FocusLost => println!("FocusLost"),
    //     //     Event::Key(event) => println!("{:?}", event),
    //     //     Event::Mouse(event) => println!("{:?}", event),
    //     //     #[cfg(feature = "bracketed-paste")]
    //     //     Event::Paste(data) => println!("Pasted {:?}", data),
    //     //     Event::Resize(width, height) => println!("New size {}x{}", width, height),
    //     // }
    // }

    Ok(())
}
