//! Git pickers (floating clients) and their shared diff preview.

pub mod changed_files;
pub mod hunks;
pub mod preview;

use std::path::PathBuf;

use clap::Parser;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::mode::Mode;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerMatcher;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerWidget;
use serde::Deserialize;
use serde::Serialize;

/// The `base` parameter carried by every comparison action (changed-files, hunks). The
/// base rides the action itself — there is no global "set base" mode — and defaults to
/// `head` (working-tree vs `HEAD`). Accepts `head`, `index`, `branch:<name>`, `rev:<ref>`,
/// or a bare ref. See [`crate::diff::DiffBase::parse`].
#[derive(Debug, Clone, Parser, Serialize, Deserialize)]
pub struct BaseArgs {
    #[arg(default_value = "head")]
    pub base: String,
}

impl Default for BaseArgs {
    fn default() -> Self {
        Self { base: "head".to_string() }
    }
}

/// Launch a floating `kdc` client that runs `show_action` with `base` as its argument — how
/// each `open_*` comparison action opens its picker in a fresh pane. The base rides the
/// action string (shell-escaped by `command_to_script`), never shared state, so it scopes to
/// that picker alone and never re-points the always-on gutter diff.
pub(crate) fn spawn_float_picker(
    ctx: &mut dyn ExecutionContext,
    show_action: &str,
    base: &str,
) -> PluginActionResult {
    let mut command = std::process::Command::new("kdc");
    command.arg("--action");
    command.arg(format!("{show_action} {base}"));
    command.add_server_arg(ctx);
    command.add_origin_window_arg(ctx);
    command.run_in_pane(ctx, LaunchMode::Float)?;
    Ok(PluginActionOutcome::Done)
}

/// Build a nucleo picker from `config`, stream items into it via `walker` (which spawns its
/// own worker), and mount it as the window's main focus wired for live refresh. Shared by the
/// git pickers, which differ only in item type, columns, and how they enumerate rows.
pub(crate) fn mount_picker<M, Item>(
    ctx: &mut dyn ExecutionContext,
    config: PickerConfig<Item>,
    walker: impl FnOnce(PathBuf, PickerInjector<Item>),
) where
    M: Mode<Widget = PickerWidget<NucleoMatcher<Item>, Item>>,
    Item: PickerItem,
    NucleoMatcher<Item>: PickerMatcher<Item>,
{
    let dispatch = ctx.dispatch().clone();
    let root = ctx.workspace().active_root().clone();

    let (widget, injector): (PickerWidget<NucleoMatcher<Item>, Item>, _) =
        PickerWidget::new(config, None, None, dispatch);
    walker(root, injector);

    let Some(mut window) = ctx.current_window() else { return };
    let handle = window.set_main_focus::<M>(widget);
    if let Err(err) = window.set_focus(handle) {
        tracing::error!("failed to focus {} picker: {err}", M::TITLE);
        return;
    }
    window
        .on::<PickerRefresh>()
        .target_focus(handle)
        .call(PickerWidget::<NucleoMatcher<Item>, Item>::on_refresh);
}
