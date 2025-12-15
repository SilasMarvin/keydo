use std::sync::Arc;

use crossterm::event::Event;
use keydo_core::buffer::Buffer;
use keydo_core::buffer::BufferError;
use keydo_core::buffer::OpenedBuffer;
use keydo_core::event::EventContext;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeymapMatch;
use keydo_core::term::TerminalEvent;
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
    ctx: &mut EventContext,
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
    local_state.window.set_active_buffer(buffer, ctx, ks.settings.as_ref()).map_err(|source| {
        HandlerError::Whatever {
            message: "Failed to set active buffer".to_string(),
            source: Some(source.into()),
        }
    })?;

    Ok(())
}

/// Handles a terminal event, dispatching it to the active window/widget,
/// which in turn will fire appropriate events into the context.
pub async fn handle_term(
    ks: &mut KeydoServerImpl,
    term_event: Event,
    ctx: &mut EventContext,
) -> Result<(), HandlerError> {
    let chord = match term_event {
        Event::Key(k) => KeyChord::from_key_event(k),
        _ => None,
    };

    if let Some(chord) = chord {
        let mut local_state_lock = ks.local_state.write();
        let local_state = local_state_lock.as_mut().ok_or(HandlerError::NotInitialized)?;

        let Some((focused_id, widget_type)) = local_state.window.focused_widget() else {
            ctx.fire::<TerminalEvent>(term_event);
            return Ok(());
        };

        let Some(mode_id) = local_state.window.current_mode_id(focused_id) else {
            tracing::error!("Focused widget {focused_id} has no active mode");
            ctx.fire::<TerminalEvent>(term_event);
            return Ok(());
        };

        // TODO: We should cache this and only update it when widget_type and mode id combo changes
        // If keys can't be bound dynamically, we can just build a hashmap of trie's over the
        // lifetime of the program / server
        let trie = ks.keymaps.build_trie_for_mode(widget_type, &mode_id);

        local_state.pending_keys.push(chord);
        match trie.r#match(&local_state.pending_keys) {
            KeymapMatch::NoMatch => {
                local_state.pending_keys.clear();
                ctx.fire::<TerminalEvent>(term_event);
            }
            KeymapMatch::Prefix => {}
            KeymapMatch::Exact { invocation } | KeymapMatch::ExactAndPrefix { invocation } => {
                local_state.pending_keys.clear();
                drop(local_state_lock);

                // TODO: See TODO on the method of how ks.dispatch_invocation return type should
                // change
                let handled = ks.dispatch_invocation(invocation, ctx).map_err(|source| {
                    HandlerError::Whatever {
                        message: "Failed to dispatch action".to_string(),
                        source: Some(source.into()),
                    }
                })?;
                if !handled {
                    tracing::error!(
                        "Keybinding action not handled by any plugin: {:?}",
                        invocation.action
                    );
                }
            }
        }

        return Ok(());
    }

    ctx.fire::<TerminalEvent>(term_event);
    Ok(())
}
