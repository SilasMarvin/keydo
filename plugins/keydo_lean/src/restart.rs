//! Lean's "Restart File": the server checks a file afresh against its imports as they are now,
//! which it asks for when an import changed under an open file.

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::register_action;
use keydo_lsp::extension::Reopen;
use keydo_lsp::extension::ReopenDocuments;

use crate::LeanPlugin;

pub struct RestartLeanFile;

impl Action for RestartLeanFile {
    const ID: &'static str = "keydo_lean.restart_lean_file";
    const TITLE: &'static str = "Restart Lean File";
    const DESCRIPTION: &'static str =
        "Check the file in this window afresh against its imports as they are now.";
    const CATEGORY: &'static str = "Lean";
    type Params = ();
    type Target = PluginTarget<LeanPlugin>;
}

register_action!(RestartLeanFile, crate::LeanPlugin::restart_file);

pub struct RestartAllLeanFiles;

impl Action for RestartAllLeanFiles {
    const ID: &'static str = "keydo_lean.restart_all_lean_files";
    const TITLE: &'static str = "Restart All Lean Files";
    const DESCRIPTION: &'static str =
        "Check every open Lean file afresh against its imports as they are now.";
    const CATEGORY: &'static str = "Lean";
    type Params = ();
    type Target = PluginTarget<LeanPlugin>;
}

register_action!(RestartAllLeanFiles, crate::LeanPlugin::restart_all_files);

impl LeanPlugin {
    pub(crate) fn restart_file(
        &mut self,
        _: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        self.restart(ctx.active_buffer_id().into_iter().collect(), ctx)
    }

    pub(crate) fn restart_all_files(
        &mut self,
        _: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let open = ctx.buffers().values().iter().map(|buffer| buffer.read().id()).collect();
        self.restart(open, ctx)
    }

    /// Restarts those of `candidates` that are Lean files.
    fn restart(
        &mut self,
        candidates: Vec<BufferId>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let buffer_ids: Vec<BufferId> = candidates
            .into_iter()
            .filter(|buffer_id| self.is_lean(*buffer_id, ctx.read_only()))
            .collect();
        if buffer_ids.is_empty() {
            return Ok(());
        }
        let reopen = Reopen { server: self.server.clone(), buffer_ids: buffer_ids.clone() };
        ctx.dispatch_action_here::<ReopenDocuments>(reopen);
        // Goals asked before the restart describe the file as it was checked then.
        for buffer_id in buffer_ids {
            self.ask_again(buffer_id, None, ctx);
        }
        Ok(())
    }
}
