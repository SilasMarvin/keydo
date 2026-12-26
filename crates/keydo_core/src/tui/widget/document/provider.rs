//! What the document providers are asked about: a [`DocumentView`], with a windowless
//! [`Ctx<Global>`](crate::context::Ctx) for config, theme and global state.
//!
//! A provider runs while its document is laid out or drawn, which happens inside the hosting
//! widget's own calls, so it reaches no window of its own. The caller holds the buffer's read
//! lock: a provider that locked the buffer again would deadlock behind any queued writer.

use keydo_types::BufferId;
use keydo_types::WindowId;
use ropey::RopeSlice;

use crate::buffer::core::Buffer;
use crate::extensions::Extensible;
use crate::extensions::Extensions;
use crate::mark::store::MarkStore;

/// A document's stored state and its primary cursor: everything a layout may depend on.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct DocumentView<'a> {
    pub buffer_id: BufferId,
    pub text: RopeSlice<'a>,
    /// The buffer's mutation epoch, which every change to the text advances.
    pub epoch: u64,
    /// The primary cursor's char index.
    pub cursor: usize,
    /// The buffer's marks; a provider reads its own namespace.
    pub marks: &'a MarkStore,
    pub buffer_ext: &'a Extensions,
    /// The state of the one view of the buffer being laid out or drawn.
    pub view_ext: &'a Extensions,
    /// The window the view is laid out or drawn in.
    pub window: WindowId,
}

impl<'a> DocumentView<'a> {
    pub(crate) fn new(
        buffer: &'a Buffer,
        view_ext: &'a Extensions,
        cursor: usize,
        window: WindowId,
    ) -> Self {
        DocumentView {
            buffer_id: buffer.id,
            text: buffer.rope.slice(..),
            epoch: buffer.history.mutation_epoch(),
            cursor,
            marks: buffer.marks(),
            buffer_ext: buffer.extensions(),
            view_ext,
            window,
        }
    }

    /// A document of `text` and `marks` with its cursor at `cursor`, as no buffer holds it, drawn
    /// in `window`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(
        text: RopeSlice<'a>,
        marks: &'a MarkStore,
        extensions: &'a Extensions,
        cursor: usize,
        window: WindowId,
    ) -> Self {
        DocumentView {
            buffer_id: BufferId::new(1),
            text,
            epoch: 0,
            cursor,
            marks,
            buffer_ext: extensions,
            view_ext: extensions,
            window,
        }
    }
}
