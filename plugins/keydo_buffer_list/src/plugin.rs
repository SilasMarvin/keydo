use keydo_core::action::Action;
use keydo_core::buffer::events::BufferClosed;
use keydo_core::buffer::events::BufferModifiedChanged;
use keydo_core::buffer::events::BufferOpened;
use keydo_core::buffer::events::BufferRetargeted;
use keydo_core::command::CommandExt;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::keymap::LayerId;
use keydo_core::multiplexer::LaunchMode;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core_actions::CoreActionsPlugin;
use keydo_picker::ColumnSpec;
use keydo_picker::PickerConfig;
use keydo_picker::PickerWidget;
use keydo_picker::preview::buffer::BufferPreviewWidget;
use keydo_picker::preview::buffer::BufferTarget;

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

    pub fn open(&mut self, _payload: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action");
        command.arg(ShowBufferList::ID);
        command.add_server_arg(ctx.read_only());
        command.add_origin_window_arg(ctx.read_only());
        command.run_in_pane(ctx.read_only(), LaunchMode::Float)?;
        Ok(())
    }

    pub fn show(&mut self, _payload: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let preview = BufferPreviewWidget::new(Box::new(|item: &BufferListItem| {
            BufferTarget::new(item.buffer_id, None)
        }));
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
        widget.replace_items(open_buffers(ctx.read_only()), |item| item.buffer_id);

        let handle = widget.open::<BufferListMode>(ctx);
        ctx.on::<BufferOpened>().target(handle).call(relist);
        ctx.on::<BufferClosed>().target(handle).call(relist);
        ctx.on::<BufferModifiedChanged>().target(handle).call(relist);
        ctx.on::<BufferRetargeted>().target(handle).call(relist);
        Ok(())
    }
}

impl Plugin for BufferListPlugin {
    type Requires = (CoreActionsPlugin,);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_buffer_list.defaults"), 10);
        let open = |target| OpenBufferListSelectionArgs { target };
        layer
            .bind::<BufferListMode>()
            .action_with::<OpenBufferListSelection>(open(BufferListOpenTarget::Current))
            .keys("Enter");
        layer
            .bind::<BufferListMode>()
            .action_with::<OpenBufferListSelection>(open(BufferListOpenTarget::NewPane))
            .keys("Ctrl+v");
        layer.bind::<BufferListMode>().action::<SaveBufferListSelection>().keys("Ctrl+s");
        layer
            .bind::<BufferListMode>()
            .action_with::<CloseBufferListSelection>(CloseBufferListSelectionArgs { force: false })
            .keys("Ctrl+d");
        layer
            .bind::<BufferListMode>()
            .action_with::<CloseBufferListSelection>(CloseBufferListSelectionArgs { force: true })
            .keys("Alt+d");
        layer.bind::<BufferListMode>().action::<NextBufferListMatch>().keys("Down");
        layer.bind::<BufferListMode>().action::<PrevBufferListMatch>().keys("Up");
        layer.bind::<BufferListMode>().action::<CancelBufferList>().keys("Esc");
        Ok(())
    }
}
