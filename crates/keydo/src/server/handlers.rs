use std::sync::Arc;

use crossterm::event::Event;
use keydo_core::buffer::Buffer;
use keydo_core::buffer::BufferError;
use keydo_core::buffer::OpenedBuffer;
use keydo_core::context::ActionContext;
use parking_lot::RwLock;
use snafu::Snafu;
use url::Url;

use crate::server::KeydoServerImpl;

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

/// Handles opening a file, creating a buffer, and setting it as active.
/// This function performs the initial state change and fires the `OpenedBuffer`
/// and `ChangedActiveBuffer` events into the context for later processing.
pub async fn handle_open(
    ks: &mut KeydoServerImpl,
    url: Url,
    ctx: &mut ActionContext,
) -> Result<(), HandlerError> {
    let (buffer, buffer_id) = {
        let buffer = Buffer::new_from_url(url).await?;
        let buffer_id = buffer.id;
        let buffer_arc = Arc::new(RwLock::new(buffer));
        ks.buffers.write().insert(buffer_id, Arc::clone(&buffer_arc));
        (buffer_arc, buffer_id)
    };

    // Fire the first event for the opened buffer.
    ctx.fire::<OpenedBuffer>(buffer_id);

    let mut local_state_lock = ks.local_state.write();
    let local_state = local_state_lock.as_mut().ok_or(HandlerError::NotInitialized)?;
    local_state.window.set_active_buffer(buffer, ctx);

    Ok(())
}

/// Handles a terminal event, dispatching it to the active window/widget,
/// which in turn will fire appropriate events into the context.
pub async fn handle_term(
    ks: &mut KeydoServerImpl,
    term_event: Event,
    ctx: &mut ActionContext,
) -> Result<(), HandlerError> {
    let mut local_state_lock = ks.local_state.write();
    let local_state = local_state_lock.as_mut().ok_or(HandlerError::NotInitialized)?;

    todo!();

    Ok(())
}
