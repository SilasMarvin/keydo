use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::buffer::events::ClosedBuffer;
use keydo_core::buffer::events::EditedBuffer;
use keydo_core::buffer::events::OpenedBuffer;
use keydo_core::buffer::events::RefreshedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::LayerId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_picker::ColumnSpec;
use keydo_picker::PickerConfig;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerWidget;
use keydo_picker::preview::buffer::BufferPreviewWidget;

use crate::actions::BufferListMode;
use crate::actions::CancelBufferList;
use crate::actions::CloseBufferListSelection;
use crate::actions::NextBufferListMatch;
use crate::actions::OpenBufferListSelection;
use crate::actions::PrevBufferListMatch;
use crate::actions::SaveBufferListSelection;
use crate::actions::ShowBufferList;
use crate::widget::BufferListItem;
use crate::widget::BufferListOpenTarget;
use crate::widget::BufferListPicker;
use crate::widget::CloseBufferListSelectionArgs;
use crate::widget::OpenBufferListSelectionArgs;
use crate::widget::open_buffers;
use crate::widget::relist;

#[derive(Default)]
pub struct BufferListPlugin;

impl BufferListPlugin {
    pub fn new() -> Self {
        Self
    }

    pub fn open(&mut self, _payload: &(), ctx: &mut dyn ExecutionContext) -> PluginActionResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action");
        command.arg(ShowBufferList::ID);
        command.add_server_arg(ctx);
        command.add_origin_window_arg(ctx);
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(PluginActionOutcome::Done)
    }

    pub fn show(&mut self, _payload: &(), ctx: &mut dyn ExecutionContext) -> PluginActionResult {
        let preview = BufferPreviewWidget::new(Box::new(|item: &BufferListItem| item.buffer_id));
        let config = PickerConfig {
            title: "Buffers".into(),
            placeholder: "Filter buffers…".into(),
            columns: vec![
                ColumnSpec::new("", Constraint::Length(2)),
                ColumnSpec::new("Buffer", Constraint::Fill(1)).truncate_start(),
            ],
            preview: Some(Box::new(preview)),
            debounce_ms: 0,
            recreate_injector_on_query_change: false,
        };

        let (mut widget, _injector): (BufferListPicker, _) =
            PickerWidget::new(config, None, None, ctx.dispatch().clone());
        widget.replace_items(open_buffers(&*ctx), |item| item.buffer_id);

        let Some(mut window) = ctx.current_window() else { return Ok(PluginActionOutcome::Done) };
        let handle = window.set_main_focus::<BufferListMode>(widget);
        window.set_focus(handle)?;
        window.on::<PickerRefresh>().target_focus(handle).call(BufferListPicker::on_refresh);
        window.on::<OpenedBuffer>().target_focus(handle).call(relist);
        window.on::<ClosedBuffer>().target_focus(handle).call(relist);
        window.on::<EditedBuffer>().target_focus(handle).call(relist);
        window.on::<SavedBuffer>().target_focus(handle).call(relist);
        window.on::<RefreshedBuffer>().target_focus(handle).call(relist);
        Ok(PluginActionOutcome::Done)
    }
}

impl Plugin for BufferListPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_buffer_list.defaults"), 10);
        let open = |target| OpenBufferListSelectionArgs { target };
        layer
            .bind::<BufferListMode>()
            .action_with_payload::<OpenBufferListSelection, _>(open(BufferListOpenTarget::Current))
            .keys("Enter");
        layer
            .bind::<BufferListMode>()
            .action_with_payload::<OpenBufferListSelection, _>(open(BufferListOpenTarget::NewPane))
            .keys("Ctrl+v");
        layer.bind::<BufferListMode>().action::<SaveBufferListSelection>().keys("Ctrl+s");
        layer
            .bind::<BufferListMode>()
            .action_with_payload::<CloseBufferListSelection, _>(CloseBufferListSelectionArgs {
                force: false,
            })
            .keys("Ctrl+d");
        layer
            .bind::<BufferListMode>()
            .action_with_payload::<CloseBufferListSelection, _>(CloseBufferListSelectionArgs {
                force: true,
            })
            .keys("Alt+d");
        layer.bind::<BufferListMode>().action::<NextBufferListMatch>().keys("Down");
        layer.bind::<BufferListMode>().action::<PrevBufferListMatch>().keys("Up");
        layer.bind::<BufferListMode>().action::<CancelBufferList>().keys("Esc");
        Ok(())
    }
}
