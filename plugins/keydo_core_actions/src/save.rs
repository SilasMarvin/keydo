use std::path::PathBuf;

use anyhow::Context as _;
use clap::Parser;
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::register_action;
use keydo_core::tui::widget::document::save;
use keydo_core::tui::widget::editor::Editor;
use serde::Deserialize;
use serde::Serialize;

use crate::CoreActionsPlugin;

mod prompt;

pub(super) use prompt::bind;

pub struct SaveBuffer;

#[derive(Debug, Clone, Default, Parser, Serialize, Deserialize)]
pub struct SaveBufferArgs {
    /// Save a named buffer before returning. Scratch buffers still prompt for a path.
    #[arg(long)]
    pub sync: bool,
}

impl Action for SaveBuffer {
    const ID: &'static str = "keydo_core_actions.save_buffer";
    const TITLE: &'static str = "Save Buffer";
    const DESCRIPTION: &'static str = "Save the currently focused editor buffer.";
    const CATEGORY: &'static str = "Core";
    type Params = ClapParams<SaveBufferArgs>;
    type Target = WidgetTarget<Editor>;
}

register_action!(SaveBuffer, in *, save_buffer);

pub struct SaveAs;

#[derive(Debug, Clone, Default, Parser, Serialize, Deserialize)]
pub struct SaveAsArgs {
    /// New filename, relative to the current file's directory or the working directory for
    /// scratch.
    pub path: Option<PathBuf>,
    /// The buffer to name. Defaults to the active buffer.
    #[arg(long)]
    pub buffer_id: Option<BufferId>,
}

impl SaveAsArgs {
    /// Prompt for the path of a particular buffer, even when a picker has focus.
    pub fn for_buffer(buffer_id: BufferId) -> Self {
        Self { buffer_id: Some(buffer_id), path: None }
    }
}

impl Action for SaveAs {
    const ID: &'static str = "keydo_core_actions.save_as";
    const TITLE: &'static str = "Save As";
    const DESCRIPTION: &'static str = "Save the buffer under a new path in every pane showing it.";
    const CATEGORY: &'static str = "Core";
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
    prompt::open(&buffer, params.path.as_deref(), ctx)
}

pub struct SaveAll;

impl Action for SaveAll {
    const ID: &'static str = "keydo_core_actions.save_all";
    const TITLE: &'static str = "Save All";
    const DESCRIPTION: &'static str = "Save every open file with unsaved changes.";
    const CATEGORY: &'static str = "Core";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(SaveAll, save_all);

fn save_buffer(
    editor: &mut Editor,
    params: &ClapParams<SaveBufferArgs>,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let buffer = editor.document().buffer();
    if buffer.read().source().path().is_none() {
        ctx.dispatch_action_here::<SaveAs>(SaveAsArgs::for_buffer(buffer.read().id()));
    } else if params.sync {
        editor.document().save_buffer_sync(ctx.dispatch())?;
    } else {
        editor.document().save_buffer(ctx.dispatch().clone());
    }
    Ok(WidgetActionOutcome::done())
}

fn save_all(
    _: &mut CoreActionsPlugin,
    _payload: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let dispatch = ctx.dispatch().clone();
    let buffers = ctx.buffers().values();
    for buffer in buffers {
        let unsaved = {
            let guard = buffer.read();
            guard.holds_whole_file() && guard.is_modified()
        };
        if unsaved {
            save::save_buffer(buffer, dispatch.clone());
        }
    }
    Ok(())
}
