use std::path::PathBuf;

use ignore::WalkBuilder;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::keymap::LayerId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_picker::ColumnSpec;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerWidget;
use keydo_picker::preview::file::FilePreviewWidget;
use keydo_picker::preview::file::FileTarget;

use crate::actions::CancelFileSearch;
use crate::actions::FileSearchPickerMode;
use crate::actions::NextFileSearchMatch;
use crate::actions::OpenFileSearchSelection;
use crate::actions::PrevFileSearchMatch;
use crate::widget::FileSearchItem;
use crate::widget::FileSearchPickerWidget;
use crate::widget::OpenFileSearchSelectionArgs;

pub struct FileSearchPlugin;

impl Default for FileSearchPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl FileSearchPlugin {
    pub fn new() -> Self {
        Self
    }

    pub fn open(
        &mut self,
        _payload: &(),
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginActionResult {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action");
        command.arg("keydo_file_search.show");
        command.add_server_arg(ctx);
        command.add_origin_window_arg(ctx);
        command.run_in_pane(ctx, LaunchMode::Float)?;
        Ok(PluginActionOutcome::Done)
    }

    pub fn show(
        &mut self,
        _payload: &(),
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginActionResult {
        let dispatch = ctx.dispatch().clone();
        let root = ctx.workspace().active_root().clone();

        let preview = FilePreviewWidget::new(
            Box::new(|item: &FileSearchItem| FileTarget::new(item.path().clone(), None)),
            &*ctx,
        );
        let config = PickerConfig {
            title: "Files".into(),
            placeholder: "Filter files…".into(),
            columns: vec![
                ColumnSpec::new(
                    "Path",
                    keydo_core::plugin::deps::ratatui::layout::Constraint::Percentage(100),
                )
                .truncate_start(),
            ],
            preview: Some(Box::new(preview)),
            debounce_ms: 0,
            recreate_injector_on_query_change: false,
        };

        let (widget, injector): (FileSearchPickerWidget, _) =
            PickerWidget::new(config, None, None, dispatch.clone());
        spawn_file_walker(root, injector);

        let Some(mut window) = ctx.current_window() else { return Ok(PluginActionOutcome::Done) };
        let widget_handle = window.set_main_focus::<FileSearchPickerMode>(widget);
        window.set_focus(widget_handle)?;

        // TODO: Remove the need to add this here -- the picker should handle this kind of thing
        window
            .on::<PickerRefresh>()
            .target_focus(widget_handle)
            .call(FileSearchPickerWidget::on_refresh);

        Ok(PluginActionOutcome::Done)
    }
}

impl Plugin for FileSearchPlugin {
    type Requires = keydo_core::requires![];

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_file_search.defaults"), 10);
        layer
            .bind::<FileSearchPickerMode>()
            .action_with_payload::<OpenFileSearchSelection, _>(OpenFileSearchSelectionArgs {
                target: crate::widget::FileSearchOpenTarget::Current,
            })
            .keys("Enter");
        layer
            .bind::<FileSearchPickerMode>()
            .action_with_payload::<OpenFileSearchSelection, _>(OpenFileSearchSelectionArgs {
                target: crate::widget::FileSearchOpenTarget::NewPane,
            })
            .keys("Ctrl+v");
        layer.bind::<FileSearchPickerMode>().action::<NextFileSearchMatch>().keys("Down");
        layer.bind::<FileSearchPickerMode>().action::<PrevFileSearchMatch>().keys("Up");
        layer.bind::<FileSearchPickerMode>().action::<CancelFileSearch>().keys("Esc");
        Ok(())
    }
}

/// Spawn a file walker that populates the picker with files.
fn spawn_file_walker(root: PathBuf, injector: PickerInjector<FileSearchItem>) {
    let injector_clone = injector.clone();
    std::thread::Builder::new()
        .name("keydo.file-search-walk".into())
        .spawn(move || {
            let walker = WalkBuilder::new(&root).standard_filters(true).build();
            for entry in walker {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        tracing::warn!("File search: ignore walk error: {err}");
                        continue;
                    }
                };

                if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                    continue;
                }

                let path = entry.path().to_path_buf();
                let item = FileSearchItem::new(path);
                injector_clone.push(item);
            }
        })
        .expect("failed to spawn file search walker thread");
}
