use std::path::PathBuf;

use ignore::WalkBuilder;
use keydo_core::action::Action;
use keydo_core::command::CommandExt;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::multiplexer::LaunchMode;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core_actions::CoreActionsPlugin;
use keydo_picker::ColumnSpec;
use keydo_picker::OpenSelectionArgs;
use keydo_picker::OpenTarget;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerWidget;
use keydo_picker::preview::file::FilePreviewWidget;
use keydo_picker::preview::file::FileTarget;
use keydo_stdx::error::with_causes;

use crate::actions::CancelFileSearch;
use crate::actions::FileSearchPickerMode;
use crate::actions::NextFileItem;
use crate::actions::OpenSelectedFile;
use crate::actions::PrevFileItem;
use crate::actions::ShowFileSearch;
use crate::widget::FileSearchItem;
use crate::widget::FileSearchPickerWidget;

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

    pub fn open(&mut self, _payload: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let mut command = std::process::Command::new("kdc");
        command.arg("--action");
        command.arg(ShowFileSearch::ID);
        command.add_server_arg(ctx.read_only());
        command.add_origin_window_arg(ctx.read_only());
        command.run_in_pane(ctx.read_only(), LaunchMode::Float)?;
        Ok(())
    }

    pub fn show(&mut self, _payload: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let dispatch = ctx.dispatch().clone();
        let root = ctx.origin_root().to_path_buf();

        let preview = FilePreviewWidget::new(
            Box::new(|item: &FileSearchItem| FileTarget::new(item.path().clone(), None)),
            ctx.read_only(),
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

        widget.open::<FileSearchPickerMode>(ctx);
        Ok(())
    }
}

impl Plugin for FileSearchPlugin {
    type Requires = (CoreActionsPlugin,);

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        let layer = registrar.default_keys();
        layer
            .bind::<FileSearchPickerMode>()
            .action_with::<OpenSelectedFile>(OpenSelectionArgs { target: OpenTarget::Current })
            .keys("Enter");
        layer
            .bind::<FileSearchPickerMode>()
            .action_with::<OpenSelectedFile>(OpenSelectionArgs { target: OpenTarget::NewPane })
            .keys("Ctrl+v");
        layer.bind::<FileSearchPickerMode>().action::<NextFileItem>().keys("Down");
        layer.bind::<FileSearchPickerMode>().action::<PrevFileItem>().keys("Up");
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
                        tracing::warn!(
                            "Could not list a file for file search: {}",
                            with_causes(&err)
                        );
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
        .expect("Could not spawn file search walker thread");
}
