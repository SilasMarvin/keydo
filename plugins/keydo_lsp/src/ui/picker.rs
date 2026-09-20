//! The pieces every LSP picker shares: a parked answer, a floating client, and its list.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use keydo_core::action::ActionRequest;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::mode::Mode;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::deps::clap;
use keydo_core::tui::widget::WidgetId;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use keydo_picker::PickerItem;
use keydo_picker::PickerMatcher;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerWidget;
use keydo_picker::preview::file::FilePreviewWidget;
use keydo_picker::preview::file::FileTarget;
use serde::Deserialize;
use serde::Serialize;

/// How many unclaimed answers to keep.
const UNCLAIMED_LIMIT: usize = 4;

/// Answers waiting for the panes that will show them.
pub(crate) struct Parked<T> {
    waiting: BTreeMap<u64, T>,
    next: u64,
}

impl<T> Default for Parked<T> {
    fn default() -> Self {
        Self { waiting: BTreeMap::new(), next: 0 }
    }
}

impl<T> Parked<T> {
    /// Parks an answer, and returns the number to launch its pane with.
    pub(crate) fn park(&mut self, answer: T) -> u64 {
        self.next += 1;
        self.waiting.insert(self.next, answer);
        while self.waiting.len() > UNCLAIMED_LIMIT {
            self.waiting.pop_first();
        }
        self.next
    }

    /// Takes the answer a pane was launched for.
    pub(crate) fn claim(&mut self, batch: u64) -> Option<T> {
        self.waiting.remove(&batch)
    }

    /// Reads an answer without claiming it.
    pub(crate) fn peek(&self, batch: u64) -> Option<&T> {
        self.waiting.get(&batch)
    }
}

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct BatchArgs {
    /// Which answer to show.
    pub batch: u64,
}

/// Launches a floating client that will run `action`.
pub(crate) fn spawn_float(ctx: &mut dyn ExecutionContext, action: String) -> PluginActionResult {
    let mut command = Command::new("kdc");
    command.arg("--action");
    command.arg(action);
    command.add_server_arg(ctx);
    command.add_origin_window_arg(ctx);
    command.run_in_pane(ctx, LaunchMode::Float)?;
    Ok(PluginActionOutcome::Done)
}

/// A row that stands for somewhere in a file to go.
pub(crate) trait Located: PickerItem {
    fn path(&self) -> &Path;
    /// 1-based.
    fn line(&self) -> usize;
    fn column(&self) -> usize;
}

/// The pane beside the list, showing the file the selected row is in.
pub(crate) fn file_preview<T: Located>(ctx: &dyn ExecutionContext) -> FilePreviewWidget<T> {
    FilePreviewWidget::new(
        // The preview counts lines from zero and a row counts from one.
        Box::new(|item: &T| {
            FileTarget::new(item.path().to_path_buf(), Some(item.line().saturating_sub(1)))
        }),
        ctx,
    )
}

/// Mounts `widget` as this window's main focus and keeps it refreshing as rows arrive.
pub(crate) fn focus<D, M, T>(ctx: &mut dyn ExecutionContext, widget: PickerWidget<M, T>, what: &str)
where
    D: Mode<Widget = PickerWidget<M, T>>,
    M: PickerMatcher<T>,
    T: PickerItem,
{
    let Some(mut window) = ctx.current_window() else { return };
    let handle = window.set_main_focus::<D>(widget);
    if let Err(err) = window.set_focus(handle) {
        tracing::error!("failed to focus the {what} picker: {err}");
        return;
    }
    window.on::<PickerRefresh>().target_focus(handle).call(PickerWidget::<M, T>::on_refresh);
}

/// Opens the selected row in the window the picker was launched from, and closes the picker.
pub(crate) fn open_selected<M, T>(
    picker: &mut PickerWidget<M, T>,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<PickerWidget<M, T>>
where
    M: PickerMatcher<T>,
    T: Located,
{
    let Some(origin) = ctx.current_window().map(|window| window.origin().window_id) else {
        return Ok(WidgetActionOutcome::Done);
    };
    if let Some(item) = picker.selected_item() {
        // Opening a path that is not there makes an empty buffer and takes the one it replaces
        // with it, unsaved edits included.
        if !item.path().is_file() {
            let path = item.path().display().to_string();
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(format!(
                "{path} is not a file on disk"
            )));
            picker.close();
            if let Some(mut window) = ctx.current_window() {
                window.remove_widget(widget_id);
            }
            return Ok(WidgetActionOutcome::Done);
        }
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: item.path().to_path_buf(),
            position: Some(FilePosition { line: item.line(), column: Some(item.column()) }),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(origin, invocation);
        }
    }
    picker.close();
    if let Some(mut window) = ctx.current_window() {
        window.remove_widget(widget_id);
    }
    Ok(WidgetActionOutcome::Done)
}

/// A path as a picker row shows it: relative to the project root when it is inside one.
pub(crate) fn under_root(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_claims_the_answer_it_was_launched_for_and_nothing_else() {
        let mut parked = Parked::default();
        let first = parked.park("one");
        let second = parked.park("two");

        assert_ne!(first, second, "two questions in the air are two numbers");
        assert_eq!(parked.claim(second), Some("two"));
        assert_eq!(parked.claim(second), None, "claimed once");
        assert_eq!(parked.peek(first), Some(&"one"), "someone else's answer is untouched");
    }

    #[test]
    fn the_oldest_unclaimed_answers_are_dropped() {
        let mut parked = Parked::default();
        let numbers: Vec<u64> = (0..UNCLAIMED_LIMIT + 2).map(|n| parked.park(n)).collect();

        assert_eq!(parked.waiting.len(), UNCLAIMED_LIMIT);
        assert_eq!(parked.claim(numbers[0]), None, "the oldest went first");
        assert_eq!(parked.claim(numbers[1]), None);
        assert_eq!(parked.claim(numbers[2]), Some(2), "the newest are still here");
    }

    #[test]
    fn a_path_outside_the_workspace_keeps_its_whole_name() {
        let root = Path::new("/w");

        assert_eq!(under_root(root, Path::new("/w/src/a.rs")), "src/a.rs");
        assert_eq!(under_root(root, Path::new("/elsewhere/b.rs")), "/elsewhere/b.rs");
    }
}
