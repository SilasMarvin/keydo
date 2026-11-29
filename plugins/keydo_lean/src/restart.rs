//! Lean's "Restart File": the server checks a file afresh against its imports as they are now,
//! which it asks for when an import changed under an open file.

use keydo_core::action::ActionParams;
use keydo_core::action::ActionParamsHelp;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::deps::anyhow;
use keydo_core::register_action;
use keydo_lsp::extension;
use keydo_lsp::extension::Reopen;
use serde::Deserialize;
use serde::Serialize;

use crate::LeanPlugin;
use crate::goal::cursor_of;

/// Which files a restart checks afresh.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Restart {
    /// The file the current window shows.
    #[default]
    Current,
    /// Every open Lean file.
    All,
}

impl ActionParams for Restart {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        match argv {
            [] => Ok(Self::Current),
            [word] => match word.as_str() {
                "current" => Ok(Self::Current),
                "all" => Ok(Self::All),
                _ => anyhow::bail!("Expected current or all, not `{word}`"),
            },
            _ => anyhow::bail!("Expected one of current or all"),
        }
    }

    fn help() -> ActionParamsHelp {
        let full = "Usage: [current|all]\n\n  current   The file in this window (the default).\n  all       Every open Lean file.";
        ActionParamsHelp { usage: "[current|all]".into(), full: Some(full.into()) }
    }
}

pub struct RestartFile;

impl KeydoAction for RestartFile {
    const ID: &'static str = "keydo_lean.restart_file";
    const TITLE: &'static str = "Restart File";
    const DESCRIPTION: &'static str =
        "Check Lean files afresh against their imports as they are now.";
    const CATEGORY: &'static str = "Lean";
    type Params = Restart;
    type Target = PluginTarget<LeanPlugin>;
}

register_action!(RestartFile, crate::LeanPlugin::restart_file);

impl LeanPlugin {
    pub(crate) fn restart_file(
        &mut self,
        restart: &Restart,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let candidates: Vec<BufferId> = match restart {
            Restart::Current => ctx
                .window(window_id)
                .and_then(|window| window.active_buffer_id())
                .into_iter()
                .collect(),
            Restart::All => ctx.buffers().values().iter().map(|buffer| buffer.read().id).collect(),
        };
        let buffer_ids: Vec<BufferId> =
            candidates.into_iter().filter(|buffer_id| self.is_lean(*buffer_id, ctx)).collect();
        if buffer_ids.is_empty() {
            return Ok(PluginActionOutcome::Done);
        }
        // Goals asked before the restart describe the file as it was checked then.
        self.asked.clear();
        let reopen = Reopen { server: self.server.clone(), buffer_ids };
        extension::reopen(ctx.dispatch(), window_id, reopen);
        if self.panels.contains_key(&window_id)
            && let Some(at) = cursor_of(window_id, ctx)
        {
            self.ask_goals(window_id, at, ctx);
        }
        Ok(PluginActionOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(argv: &[&str]) -> anyhow::Result<Restart> {
        Restart::parse(&argv.iter().map(|word| word.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_restart_is_of_the_current_file_unless_it_says_all() {
        assert_eq!(parse(&[]).ok(), Some(Restart::Current));
        assert_eq!(parse(&["current"]).ok(), Some(Restart::Current));
        assert_eq!(parse(&["all"]).ok(), Some(Restart::All));
        assert!(parse(&["some"]).is_err());
    }
}
