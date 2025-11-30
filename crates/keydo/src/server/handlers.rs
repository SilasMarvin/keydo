use keydo_server_common::ServerResponse;
use snafu::Snafu;
use url::Url;

use crate::buffer::Buffer;
use crate::buffer::BufferError;
use crate::server::KeydoServerImpl;

#[derive(Debug, Snafu)]
pub enum HandlerError {
    #[snafu(transparent)]
    BufferError { source: BufferError },

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

pub async fn handle_open(ks: &KeydoServerImpl, url: Url) -> Result<ServerResponse, HandlerError> {
    let buffer = Buffer::new_from_url(url).await?;
    ks.buffers.write().await.insert(buffer.id, buffer);

    todo!()
}
