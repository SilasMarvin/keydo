use std::path::PathBuf;

use clap::Parser;
use clap::ValueEnum;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use serde::Deserialize;
use serde::Serialize;

pub type FileSearchPickerWidget = PickerWidget<NucleoMatcher<FileSearchItem>, FileSearchItem>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSearchItem {
    pub path: PathBuf,
    pub display: String,
}

impl FileSearchItem {
    pub fn new(path: PathBuf) -> Self {
        let display = path.to_string_lossy().to_string();
        Self { path, display }
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }
}

impl PickerItem for FileSearchItem {
    fn filter_text(&self) -> String {
        self.display.clone()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(&self.display)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

use keydo_core::action::ActionRequest;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::tui::widget::WidgetId;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ValueEnum)]
pub enum FileSearchOpenTarget {
    Current,
    NewPane,
}

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct OpenFileSearchSelectionArgs {
    #[arg(long, value_enum)]
    pub target: FileSearchOpenTarget,
}

pub fn open_selected(
    picker_widget: &mut FileSearchPickerWidget,
    widget_id: WidgetId,
    payload: &ParsedActionParams<OpenFileSearchSelectionArgs>,
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> WidgetActionResult<FileSearchPickerWidget> {
    let Some(origin_window_id) = ctx.current_window().map(|window| window.origin().window_id)
    else {
        return Ok(WidgetActionOutcome::Done);
    };

    if let Some(item) = picker_widget.selected_item() {
        match payload.params.target {
            FileSearchOpenTarget::Current => {
                let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
                    path: item.path().clone(),
                    position: None,
                })?;
                if let Some(invocation) = request.resolve(ctx.action_registry())? {
                    ctx.dispatch().dispatch_action_to(origin_window_id, invocation);
                }
            }
            FileSearchOpenTarget::NewPane => {
                let mut command = std::process::Command::new("kdc");
                command.arg("run");
                command.add_server_arg(ctx);
                command.arg(item.path().as_os_str());
                command.run_in_pane(ctx, LaunchMode::NewPane)?;
            }
        }
    }

    picker_widget.close();
    if let Some(mut window) = ctx.current_window() {
        window.remove_widget(widget_id);
    }
    Ok(WidgetActionOutcome::Done)
}
