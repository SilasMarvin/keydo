//! Opening a buffer in the window a call runs for.

use url::Url;

use super::CtxMut;
use super::InWindow;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferBuilderError;
use crate::buffer::store::BufferHandle;
use crate::buffer::store::BufferReads;
use crate::position::Position;
use crate::position::pos_at_coords;
use crate::selection::Selection;

/// Shows the file `url` names in this window, opening it unless a buffer already holds it.
pub fn open_buffer_from_url(
    ctx: &mut CtxMut<'_, InWindow>,
    url: Url,
) -> Result<BufferHandle, BufferBuilderError> {
    open_buffer_from_url_at(ctx, url, None, None)
}

/// [`open_buffer_from_url`] at a (1-based) line and column; `None` for the line keeps the
/// selection the editor opens with.
pub fn open_buffer_from_url_at(
    ctx: &mut CtxMut<'_, InWindow>,
    url: Url,
    line: Option<usize>,
    column: Option<usize>,
) -> Result<BufferHandle, BufferBuilderError> {
    let handle = match already_open(ctx.buffers(), &url) {
        Some(handle) => handle,
        None => {
            let buffer = Buffer::builder()
                .with_loader(ctx.runtime().syntax_loader())
                .from_url(url)?
                .build()?;
            ctx.insert_buffer(buffer)
        }
    };
    let selection = line.map(|line| {
        let buffer = ctx.buffers().get_from_handle(&handle);
        let guard = buffer.read();
        let row = line.saturating_sub(1);
        let col = column.unwrap_or(1).saturating_sub(1);
        Selection::point(pos_at_coords(guard.rope.slice(..), Position::new(row, col), true))
    });
    match selection {
        Some(selection) => ctx.set_active_buffer_with_selection(handle.clone(), selection),
        None => ctx.set_active_buffer(handle.clone()),
    }
    Ok(handle)
}

/// A new handle on the buffer holding the file `url` names, when one is open.
pub fn already_open(buffers: &BufferReads, url: &Url) -> Option<BufferHandle> {
    let path = url.to_file_path().ok()?;
    let held = *buffers.holding_file(&path).first()?;
    buffers.lease(held)
}
