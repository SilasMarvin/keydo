//! What the LSP pickers are all made of.
//!
//! References, symbols and code actions are the same pane: the plugin parks an answer, launches
//! a floating client for it, and that client mounts a list over it. Only the rows differ, so
//! everything up to the rows lives here.

use std::collections::BTreeMap;
use std::path::Path;

use keydo_core::action::ActionRequest;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::mode::Mode;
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
///
/// An answer is parked until its pane appears and claims it, and a pane that never appears —
/// a multiplexer that refused to open one — would otherwise hold its answer forever.
const UNCLAIMED_LIMIT: usize = 4;

/// Answers waiting for the panes that will show them.
///
/// The window that asked and the window that shows the list are not the same window, so an
/// answer is parked here under a number and the pane is launched with it. Numbered rather than
/// held in a single slot because two questions can be in the air at once — a double-tapped key
/// is two — and a pane that found someone else's answer would be a pane with nothing in it.
///
/// Each store counts on its own: a number only ever travels inside one picker's actions.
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
    /// Parks an answer, and returns the number to launch its pane with. The oldest unclaimed
    /// answers are dropped once there are more than [`UNCLAIMED_LIMIT`] of them.
    pub(crate) fn park(&mut self, answer: T) -> u64 {
        self.next += 1;
        self.waiting.insert(self.next, answer);
        while self.waiting.len() > UNCLAIMED_LIMIT {
            let Some((&oldest, _)) = self.waiting.first_key_value() else { break };
            self.waiting.remove(&oldest);
        }
        self.next
    }

    /// Takes the answer a pane was launched for. A pane shows the answer it was launched for
    /// and claims it: nothing else will.
    pub(crate) fn claim(&mut self, batch: u64) -> Option<T> {
        self.waiting.remove(&batch)
    }

    /// Reads an answer without claiming it, for a picker whose rows name what they would do
    /// rather than carry it — the answer has to still be here when a row is chosen.
    pub(crate) fn peek(&self, batch: u64) -> Option<&T> {
        self.waiting.get(&batch)
    }
}

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct BatchArgs {
    /// Which answer to show. A pane launched for one question does not show another's.
    pub batch: u64,
}

/// Launches a floating client that will run `action`.
pub(crate) fn spawn_float(ctx: &mut dyn ExecutionContext, action: String) -> PluginActionResult {
    let mut command = std::process::Command::new("kdc");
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
    /// 1-based, as the open-file action counts.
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
///
/// `what` names the picker in the log line a failure leaves behind, and nowhere else.
pub(crate) fn focus<D, M, T>(ctx: &mut dyn ExecutionContext, widget: PickerWidget<M, T>, what: &str)
where
    D: Mode<Widget = PickerWidget<M, T>>,
    M: PickerMatcher<T>,
    T: PickerItem,
{
    let handle = ctx.window().set_main_focus::<D>(widget);
    if let Err(err) = ctx.window().set_focus(handle) {
        tracing::error!("failed to focus the {what} picker: {err}");
        return;
    }
    ctx.window().on::<PickerRefresh>().target_focus(handle).call(PickerWidget::<M, T>::on_refresh);
}

/// Opens the selected row in the window the picker was launched from, and closes the picker.
///
/// The jump goes to the origin window rather than this one: a floating pane is where the list
/// is, and the file belongs back where the question was asked.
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
    let origin = ctx.window().origin().window_id;
    if let Some(item) = picker.selected_item() {
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: item.path().to_path_buf(),
            position: Some(FilePosition { line: item.line(), column: Some(item.column()) }),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(origin, invocation);
        }
    }
    picker.close();
    ctx.window().remove_widget(widget_id);
    Ok(WidgetActionOutcome::Done)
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

    /// A pane that never appears — a multiplexer that refused to open one — would otherwise
    /// hold its answer forever.
    #[test]
    fn the_oldest_unclaimed_answers_are_dropped() {
        let mut parked = Parked::default();
        let numbers: Vec<u64> = (0..UNCLAIMED_LIMIT + 2).map(|n| parked.park(n)).collect();

        assert_eq!(parked.waiting.len(), UNCLAIMED_LIMIT);
        assert_eq!(parked.claim(numbers[0]), None, "the oldest went first");
        assert_eq!(parked.claim(numbers[1]), None);
        assert_eq!(parked.claim(numbers[2]), Some(2), "the newest are still here");
    }
}
