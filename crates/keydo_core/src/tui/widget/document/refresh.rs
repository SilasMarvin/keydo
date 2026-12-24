use keydo_stdx::error::with_causes;

use crate::buffer::events::BufferRefreshed;
use crate::buffer::shared::SharedBuffer;
use crate::dispatch::DispatchBus;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::runtime::GlobalRuntime;

/// Reload a buffer's contents from disk under its write lock.
///
/// On success, dispatches `BufferRefreshed`. On failure, logs the error
/// and dispatches a `UserNotification` toast so the user sees what went
/// wrong. Memory buffers are a silent no-op.
pub fn refresh_buffer(buffer: &SharedBuffer, runtime: &GlobalRuntime, dispatch: &DispatchBus) {
    let buffer_id = buffer.read().id;
    let result = {
        let mut guard = buffer.write();
        guard.refresh_from_disk(runtime.languages())
    };
    match result {
        Ok(()) => {
            dispatch.dispatch_event::<BufferRefreshed>(buffer_id);
        }
        Err(err) => {
            // Each error names the file and what was being done to it.
            let message = with_causes(&err);
            tracing::error!(%buffer_id, "{message}");
            dispatch.dispatch_event::<UserNotification>(Notification::error(message));
        }
    }
}
