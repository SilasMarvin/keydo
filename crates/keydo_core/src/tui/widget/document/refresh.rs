use std::sync::Arc;

use parking_lot::RwLock;

use crate::buffer::core::Buffer;
use crate::buffer::events::RefreshedBuffer;
use crate::dispatch::DispatchBus;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::runtime::GlobalRuntime;

/// Reload a buffer's contents from disk under its write lock.
///
/// On success, dispatches `RefreshedBuffer`. On failure, logs the error
/// and dispatches a `UserNotification` toast so the user sees what went
/// wrong. Memory buffers are a silent no-op.
pub fn refresh_buffer(
    buffer: &Arc<RwLock<Buffer>>,
    runtime: &GlobalRuntime,
    dispatch: &DispatchBus,
) {
    let buffer_id = buffer.read().id;
    let result = {
        let mut guard = buffer.write();
        guard.refresh_from_disk(runtime.syntax_loader())
    };
    match result {
        Ok(()) => {
            dispatch.dispatch_event::<RefreshedBuffer>(buffer_id);
        }
        Err(err) => {
            tracing::error!("Failed to refresh buffer {buffer_id}: {err:#}");
            let message = format!("Refresh failed: {err}");
            dispatch.dispatch_event::<UserNotification>(Notification::error(message));
        }
    }
}
