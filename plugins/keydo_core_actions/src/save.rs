use std::convert::Infallible;
use std::path::PathBuf;

use anyhow::Context as _;
use clap::Parser;
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::action::request::ActionRequest;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::save;
use keydo_core::buffer::save::AfterSave;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::context::Windowed;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;
use serde::Deserialize;
use serde::Serialize;

use crate::CloseWindow;
use crate::CloseWindowArgs;
use crate::CoreActionsPlugin;

mod prompt;

pub(super) use prompt::bind;

pub struct SaveBuffer;

#[derive(Debug, Clone, Default, Parser, Serialize, Deserialize)]
pub struct SaveBufferArgs {
    /// A command line to run in this window once the file is written, such as
    /// `keydo_core_actions.close_window`. A failed save does not run it.
    #[arg(long, value_name = "ACTION", value_parser = command_line)]
    pub then: Option<ActionRequest>,
}

impl SaveBufferArgs {
    /// Runs `then` in this window once the file is written.
    pub fn then(then: ActionRequest) -> Self {
        Self { then: Some(then) }
    }
}

fn command_line(line: &str) -> Result<ActionRequest, Infallible> {
    Ok(ActionRequest::command_line(line))
}

impl Action for SaveBuffer {
    const ID: &'static str = "keydo_core_actions.save_buffer";
    const TITLE: &'static str = "Save Buffer";
    const DESCRIPTION: &'static str = "Save the currently focused editor buffer.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ClapParams<SaveBufferArgs>;
    type Target = WidgetTarget<Editor>;
}

register_action!(SaveBuffer, in *, save_buffer);

/// Closing the window waits for the file to be written, and does not happen if that fails.
pub struct SaveAndCloseWindow;

impl Action for SaveAndCloseWindow {
    const ID: &'static str = "keydo_core_actions.save_and_close_window";
    const TITLE: &'static str = "Save and Close Window";
    const DESCRIPTION: &'static str = "Save the focused editor's buffer, then close the window.";
    const CATEGORY: &'static str = "Window";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SaveAndCloseWindow, in *, save_and_close);

fn save_and_close(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let close = ActionRequest::typed::<CloseWindow>(CloseWindowArgs::default())?;
    save_buffer(editor, &SaveBufferArgs::then(close).into(), ctx)
}

pub struct SaveAs;

#[derive(Debug, Clone, Default, Parser, Serialize, Deserialize)]
pub struct SaveAsArgs {
    /// New filename, relative to the current file's directory or the working directory for
    /// scratch.
    pub path: Option<PathBuf>,
    /// The buffer to name. Defaults to the active buffer.
    #[arg(long)]
    pub buffer_id: Option<BufferId>,
    /// A command line to run in this window once the file is written. A failed or cancelled save
    /// does not run it.
    #[arg(long, value_name = "ACTION", value_parser = command_line)]
    pub then: Option<ActionRequest>,
}

impl SaveAsArgs {
    /// Prompt for the path of a particular buffer, even when a picker has focus.
    pub fn for_buffer(buffer_id: BufferId) -> Self {
        Self { buffer_id: Some(buffer_id), path: None, then: None }
    }
}

impl Action for SaveAs {
    const ID: &'static str = "keydo_core_actions.save_as";
    const TITLE: &'static str = "Save As";
    const DESCRIPTION: &'static str = "Save the buffer under a new path in every pane showing it.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ClapParams<SaveAsArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(SaveAs, save_as);

fn save_as(
    _: &mut CoreActionsPlugin,
    params: &ClapParams<SaveAsArgs>,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let id = params.buffer_id.or_else(|| ctx.active_buffer_id()).context("No buffer to save")?;
    let buffer = ctx.buffers().get(id).context("The buffer was closed")?;
    let then = after_save(params.then.as_ref(), ctx)?;
    prompt::open(&buffer, params.path.as_deref(), then, ctx)
}

/// Resolves `then` now, so a mistyped action fails before anything is saved.
fn after_save<S: Windowed>(
    then: Option<&ActionRequest>,
    ctx: &CtxMut<'_, S>,
) -> anyhow::Result<Option<AfterSave>> {
    let Some(then) = then else { return Ok(None) };
    let invocation = then.clone().resolve(ctx.actions())?;
    Ok(invocation.map(|invocation| AfterSave::new(ctx.window_id(), invocation)))
}

pub struct SaveAllBuffers;

impl Action for SaveAllBuffers {
    const ID: &'static str = "keydo_core_actions.save_all_buffers";
    const TITLE: &'static str = "Save All Buffers";
    const DESCRIPTION: &'static str = "Save every open file with unsaved changes.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(SaveAllBuffers, save_all);

fn save_buffer(
    editor: &mut Editor,
    params: &ClapParams<SaveBufferArgs>,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let buffer = editor.document().buffer();
    if buffer.read().source().path().is_none() {
        let args =
            SaveAsArgs { then: params.then.clone(), ..SaveAsArgs::for_buffer(buffer.read().id()) };
        ctx.dispatch_action_here::<SaveAs>(args);
    } else {
        let then = after_save(params.then.as_ref(), ctx)?;
        save::request_save(buffer, then, ctx);
    }
    Ok(WidgetActionOutcome::done())
}

fn save_all(
    _: &mut CoreActionsPlugin,
    _payload: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let buffers = ctx.buffers().values();
    for buffer in buffers {
        let unsaved = {
            let guard = buffer.read();
            guard.holds_whole_file() && guard.is_modified()
        };
        if unsaved {
            save::request_save(&buffer, None, ctx);
        }
    }
    Ok(())
}
