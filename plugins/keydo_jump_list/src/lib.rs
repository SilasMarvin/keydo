//! A per-window list of places the window jumped away from, to go back and forth over.
//!
//! Nothing lands here on its own: whatever moves a window far wraps the move in [`jump`], or
//! calls [`push`] with where it was. The list lives in the window's extensions as a [`JumpList`].

pub mod actions;
pub mod list;
pub mod picker;

use std::sync::Arc;

use keydo_core::buffer::BufferId;
use keydo_core::buffer::store::BufferStore;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::LayerId;
use keydo_core::mark::MarkNamespace;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::WindowClosed;
use keydo_core::window::WindowId;
use keydo_core::window::WindowView;
use keydo_stdx::range::Range as MarkRange;

use crate::list::Jump;
use crate::list::JumpId;
use crate::list::JumpList;
use crate::picker::CancelJumpList;
use crate::picker::JumpListMode;
use crate::picker::NextJumpListMatch;
use crate::picker::PickJump;
use crate::picker::PrevJumpListMatch;

/// A selection in a buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub buffer: BufferId,
    pub selection: Selection,
}

impl Location {
    pub fn of(editor: &Editor) -> Self {
        Self {
            buffer: editor.document.buffer.read().id,
            selection: editor.document.selection().clone(),
        }
    }

    /// Where the window's main editor is, or `None` when its main widget is no editor.
    pub fn main(window: &WindowView<'_>) -> Option<Self> {
        window.main_ref::<Editor>().map(Self::of)
    }

    /// Whether both select the same text, a point being the character its block cursor covers.
    ///
    /// Reads the buffer, so the caller must not hold a write guard on it.
    pub fn same_place(&self, other: &Self, buffers: &BufferStore) -> bool {
        if self.buffer != other.buffer
            || self.selection.primary_index() != other.selection.primary_index()
        {
            return false;
        }
        let Some(buffer) = buffers.get(self.buffer) else { return false };
        let guard = buffer.read();
        let text = guard.rope.slice(..);
        let ends = |location: &Self| -> Vec<(usize, usize)> {
            let ranges = location.selection.ranges().iter();
            ranges
                .map(|range| range.min_width_1(text))
                .map(|range| (range.anchor, range.head))
                .collect()
        };
        ends(self) == ends(other)
    }
}

/// Jump marks, each owned by the window whose list holds it.
pub(crate) struct Jumps;

impl MarkNamespace for Jumps {
    const NAME: &'static str = "keydo_jump_list.jumps";
    type Payload = WindowId;
}

/// Records `from` as a place the current window jumped away from.
///
/// Forgets the jumps ahead of the window's place in the list, as any new jump does, and skips
/// `from` when it is where the newest jump already is. Writes marks into `from`'s buffer, so the
/// caller must not hold a guard on it.
pub fn push(ctx: &mut dyn ExecutionContext, from: Location) {
    let buffers = Arc::clone(ctx.buffers());
    let Some(window_id) = ctx.current_window_id() else { return };
    let Some(window) = ctx.current_window() else { return };
    record(&window, &buffers, window_id, from);
}

/// Runs `go` on `editor`, recording where it was if the selection moved.
pub fn jump(ctx: &mut dyn ExecutionContext, editor: &mut Editor, go: impl FnOnce(&mut Editor)) {
    let from = Location::of(editor);
    go(editor);
    if !Location::of(editor).same_place(&from, ctx.buffers()) {
        push(ctx, from);
    }
}

/// Steps `count` jumps back from `here`, returning where to go.
///
/// From past the newest jump, `here` is recorded first so [`forward`] can come back to it. A
/// jump to where the window already is would do nothing, so it is stepped over.
pub fn backward(ctx: &mut dyn ExecutionContext, here: Location, count: usize) -> Option<Location> {
    let buffers = Arc::clone(ctx.buffers());
    let window_id = ctx.current_window_id()?;
    let window = ctx.current_window()?;
    purge(&window, &buffers);

    let (current, at_head) = {
        let extensions = window.read_extensions()?;
        let list = extensions.get::<JumpList>()?;
        (list.current(), list.at_head())
    };
    let mut target = current.checked_sub(count)?;
    if at_head {
        let evicted = record(&window, &buffers, window_id, here.clone());
        target = target.saturating_sub(evicted);
    }

    let mut to = jump_at(&window, target)?.resolve(&buffers)?;
    if to.same_place(&here, &buffers) && target > 0 {
        target -= 1;
        to = jump_at(&window, target)?.resolve(&buffers)?;
    }
    window.write_extensions()?.get_or_default::<JumpList>().set_current(target);
    Some(to)
}

/// Steps `count` jumps forward, returning where to go, or `None` with too few ahead.
pub fn forward(ctx: &mut dyn ExecutionContext, count: usize) -> Option<Location> {
    let buffers = Arc::clone(ctx.buffers());
    let window = ctx.current_window()?;
    purge(&window, &buffers);

    let target = window.read_extensions()?.get::<JumpList>()?.current() + count;
    let to = jump_at(&window, target)?.resolve(&buffers)?;
    window.write_extensions()?.get_or_default::<JumpList>().set_current(target);
    Some(to)
}

/// Goes to the jump `id` names, returning where it is, or `None` once it has left the list.
///
/// The window is then at that jump, so [`backward`] and [`forward`] carry on from it. From past
/// the newest jump, `here` is recorded first so [`forward`] can come back to it.
pub fn go_to(ctx: &mut dyn ExecutionContext, here: Location, id: JumpId) -> Option<Location> {
    let buffers = Arc::clone(ctx.buffers());
    let window_id = ctx.current_window_id()?;
    let window = ctx.current_window()?;
    purge(&window, &buffers);

    let (index, at_head) = {
        let extensions = window.read_extensions()?;
        let list = extensions.get::<JumpList>()?;
        (list.position(id)?, list.at_head())
    };
    let to = jump_at(&window, index)?.resolve(&buffers)?;
    if at_head {
        record(&window, &buffers, window_id, here);
    }
    let mut extensions = window.write_extensions()?;
    let list = extensions.get_or_default::<JumpList>();
    // Recording `here` can push the oldest jump out; the window is then before every jump.
    list.set_current(list.position(id).unwrap_or(0));
    Some(to)
}

/// Pushes `from`, returning how many old jumps that pushed out of the front of the list.
fn record(
    window: &WindowView<'_>,
    buffers: &BufferStore,
    window_id: WindowId,
    from: Location,
) -> usize {
    purge(window, buffers);
    let Some((ahead, newest)) = window.write_extensions().map(|mut extensions| {
        let list = extensions.get_or_default::<JumpList>();
        (list.truncate_forward(), list.newest().cloned())
    }) else {
        return 0;
    };
    release(buffers, ahead);

    let newest = newest.and_then(|jump| jump.resolve(buffers));
    if newest.is_some_and(|newest| newest.same_place(&from, buffers)) {
        return 0;
    }
    let Some(jump) = place(buffers, window_id, &from) else { return 0 };
    let Some(evicted) = window
        .write_extensions()
        .map(|mut extensions| extensions.get_or_default::<JumpList>().push(jump.clone()))
    else {
        release(buffers, vec![jump]);
        return 0;
    };
    let count = evicted.len();
    release(buffers, evicted);
    count
}

fn jump_at(window: &WindowView<'_>, index: usize) -> Option<Jump> {
    window.read_extensions()?.get::<JumpList>()?.get(index).cloned()
}

/// Forgets jumps into buffers that have closed; their marks went with them.
fn purge(window: &WindowView<'_>, buffers: &BufferStore) {
    if let Some(mut extensions) = window.write_extensions()
        && let Some(list) = extensions.get_mut::<JumpList>()
    {
        list.retain(|jump| buffers.contains(jump.buffer()));
    }
}

fn place(buffers: &BufferStore, window: WindowId, location: &Location) -> Option<Jump> {
    let buffer = buffers.get(location.buffer)?;
    let mut guard = buffer.write();
    let tree = guard.marks.get_mut::<Jumps>();
    let ranges = location
        .selection
        .ranges()
        .iter()
        .map(|range| {
            let id = tree.insert(MarkRange { start: range.from(), end: range.to() }, window);
            (id, range.direction())
        })
        .collect();
    Some(Jump::new(location.buffer, ranges, location.selection.primary_index()))
}

fn release(buffers: &BufferStore, jumps: Vec<Jump>) {
    for jump in jumps {
        let Some(buffer) = buffers.get(jump.buffer()) else { continue };
        let mut guard = buffer.write();
        let tree = guard.marks.get_mut::<Jumps>();
        for id in jump.marks() {
            tree.remove(id);
        }
    }
}

/// Removes the marks a closed window's list still held, since dropping the list leaves them.
fn forget_window(window: &WindowId, ctx: &mut dyn ExecutionContext) -> PluginResult {
    for buffer in ctx.buffers().values() {
        let mut guard = buffer.write();
        if guard.marks.get::<Jumps>().is_some() {
            guard.marks.get_mut::<Jumps>().retain(|_, owner| owner != window);
        }
    }
    Ok(())
}

pub struct JumpListPlugin;

impl Plugin for JumpListPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<WindowClosed>().call(forget_window);
        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_jump_list.defaults"), 10);
        layer.bind::<JumpListMode>().action::<PickJump>().keys("Enter");
        layer.bind::<JumpListMode>().action::<NextJumpListMatch>().keys("Down");
        layer.bind::<JumpListMode>().action::<PrevJumpListMatch>().keys("Up");
        layer.bind::<JumpListMode>().action::<CancelJumpList>().keys("Esc");
        Ok(())
    }
}

#[cfg(test)]
mod tests;
