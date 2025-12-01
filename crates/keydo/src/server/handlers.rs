use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::Event;
use keydo_core::buffer::Buffer;
use keydo_core::buffer::BufferError;
use keydo_core::buffer::BufferId;
use keydo_server_common::ServerEventResponse;
use snafu::OptionExt;
use snafu::Snafu;
use tokio::sync::RwLock;
use url::Url;

use crate::server::KeydoServerImpl;
use crate::server::LocalKeydoState;
use crate::server::macros::ensure_local_state;

#[derive(Debug, Snafu)]
pub enum HandlerError {
    #[snafu(transparent)]
    BufferError { source: BufferError },

    #[snafu(display("Not initialized. Call init before making other requests"))]
    NotInitialized,

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

pub async fn handle_open(
    ks: &mut KeydoServerImpl,
    url: Url,
) -> Result<ServerEventResponse, HandlerError> {
    let buffer = {
        let buffer = Buffer::new_from_url(url).await?;
        let buffer_id = buffer.id;
        let buffer = Arc::new(RwLock::new(buffer));
        ks.buffers.write().await.insert(buffer_id, Arc::clone(&buffer));
        buffer
    };

    let local_state = ks.local_state.write().await.as_mut().ok_or(HandlerError::NotInitialized)?;
    local_state.window.set_active_buffer(buffer);

    todo!()
}

pub async fn handle_term(
    ks: &KeydoServerImpl,
    term_event: Event,
) -> Result<ServerEventResponse, HandlerError> {
    todo!()
}
