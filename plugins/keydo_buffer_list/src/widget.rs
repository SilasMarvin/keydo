use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use clap::ValueEnum;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferLifetime;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::store::RemoveBufferError;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::DispatchBus;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::tui::widget::document::save;
use keydo_core_actions::ShowBuffer;
use keydo_core_actions::ShowBufferArgs;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use parking_lot::RwLock;
use serde::Deserialize;
use serde::Serialize;

pub type BufferListPicker = PickerWidget<NucleoMatcher<BufferListItem>, BufferListItem>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferListItem {
    pub buffer_id: BufferId,
    pub name: String,
    pub modified: bool,
}

impl PickerItem for BufferListItem {
    fn filter_text(&self) -> String {
        self.name.clone()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(if self.modified { "+" } else { "" }).cell(&self.name)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Those of `buffers` that stay open until closed, by name.
pub(crate) fn listed(buffers: Vec<Arc<RwLock<Buffer>>>, root: &Path) -> Vec<BufferListItem> {
    let mut items: Vec<BufferListItem> = buffers
        .iter()
        .filter_map(|buffer| {
            let buffer = buffer.read();
            (buffer.lifetime() == BufferLifetime::UntilRemoved).then(|| BufferListItem {
                buffer_id: buffer.id,
                name: name(&buffer, root),
                modified: buffer.is_modified(),
            })
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name).then(a.buffer_id.cmp(&b.buffer_id)));
    items
}

pub(crate) fn open_buffers(ctx: Ctx<'_, InWindow>) -> Vec<BufferListItem> {
    listed(ctx.buffers().values(), ctx.active_root())
}

/// A file's path relative to `root` when it is inside it, or a memory buffer's name.
fn name(buffer: &Buffer, root: &Path) -> String {
    match &buffer.source {
        BufferSource::File { path, .. } => {
            path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned()
        }
        BufferSource::Memory { name } => name.clone(),
    }
}

/// Lists the open buffers again.
pub(crate) fn relist<P>(
    picker: &mut BufferListPicker,
    _: &P,
    ctx: &mut CtxMut<'_, Of<BufferListPicker>>,
) -> PluginResult {
    picker.replace_items(open_buffers(ctx.in_window()), |item| item.buffer_id);
    Ok(())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ValueEnum)]
pub enum BufferListOpenTarget {
    Current,
    NewPane,
}

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct OpenBufferListSelectionArgs {
    #[arg(long, value_enum)]
    pub target: BufferListOpenTarget,
}

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct CloseBufferListSelectionArgs {
    /// Discard unsaved changes.
    #[arg(long)]
    pub force: bool,
}

pub fn open_selected(
    picker: &mut BufferListPicker,
    payload: &ParsedActionParams<OpenBufferListSelectionArgs>,
    ctx: &mut CtxMut<'_, Of<BufferListPicker>>,
) -> WidgetActionResult<BufferListPicker> {
    let origin_window_id = ctx.origin().window_id;

    if let Some(item) = picker.selected_item() {
        match payload.params.target {
            BufferListOpenTarget::Current => {
                let request = ActionRequest::typed_plugin::<ShowBuffer, _>(ShowBufferArgs {
                    buffer_id: item.buffer_id,
                })?;
                if let Some(invocation) = request.resolve(ctx.action_registry())? {
                    ctx.dispatch().dispatch_action_to(origin_window_id, invocation);
                }
            }
            BufferListOpenTarget::NewPane => {
                let mut command = std::process::Command::new("kdc");
                command.arg("--action");
                command.arg(format!("{} {}", ShowBuffer::ID, item.buffer_id));
                command.add_server_arg(ctx.read_only());
                command.run_in_pane(ctx.in_window(), LaunchMode::NewPane)?;
            }
        }
    }

    picker.close();
    ctx.remove();
    Ok(WidgetActionOutcome::Done)
}

pub fn save_selected(
    picker: &mut BufferListPicker,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<BufferListPicker>>,
) -> WidgetActionResult<BufferListPicker> {
    let Some(item) = picker.selected_item() else { return Ok(WidgetActionOutcome::Done) };
    let Some(buffer) = ctx.buffers().get(item.buffer_id) else {
        return Ok(WidgetActionOutcome::Done);
    };
    if matches!(buffer.read().source, BufferSource::Memory { .. }) {
        notify_error(ctx.dispatch(), format!("{} has no file to save to", item.name));
        return Ok(WidgetActionOutcome::Done);
    }
    save::save_buffer(buffer, ctx.dispatch().clone());
    Ok(WidgetActionOutcome::Done)
}

pub fn close_selected(
    picker: &mut BufferListPicker,
    payload: &ParsedActionParams<CloseBufferListSelectionArgs>,
    ctx: &mut CtxMut<'_, Of<BufferListPicker>>,
) -> WidgetActionResult<BufferListPicker> {
    let Some(item) = picker.selected_item() else { return Ok(WidgetActionOutcome::Done) };
    if let Err(refused) = close(&mut ctx.global_mut(), item.buffer_id, payload.params.force) {
        let reason = match refused {
            CloseRefused::Unsaved => "has unsaved changes",
            CloseRefused::Shown => "is still shown in a window",
        };
        notify_error(ctx.dispatch(), format!("{} {reason}", item.name));
    }
    Ok(WidgetActionOutcome::Done)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CloseRefused {
    Unsaved,
    Shown,
}

/// Removes the buffer unless it has unsaved changes and `force` is off, or something holds it.
pub(crate) fn close(
    ctx: &mut CtxMut<'_, Global>,
    buffer_id: BufferId,
    force: bool,
) -> Result<(), CloseRefused> {
    let modified = ctx.buffers().get(buffer_id).is_some_and(|buffer| buffer.read().is_modified());
    if modified && !force {
        return Err(CloseRefused::Unsaved);
    }
    match ctx.remove_buffer(buffer_id) {
        Ok(()) | Err(RemoveBufferError::NotOpen { .. }) => Ok(()),
        Err(RemoveBufferError::InUse { .. }) => Err(CloseRefused::Shown),
    }
}

fn notify_error(dispatch: &DispatchBus, message: String) {
    dispatch.dispatch_event::<UserNotification>(Notification::error(message));
}

#[cfg(test)]
mod tests;
