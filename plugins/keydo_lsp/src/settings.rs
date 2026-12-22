//! Actions that change how language server answers are shown while keydo runs.

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::config::GlobalConfig;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::register_action;
use keydo_core::settings::SettingAction;
use keydo_core::settings::SettingChange;
use keydo_core_actions::settings::Switch;

use crate::LspPlugin;

/// Shows or hides every window's hints for the session. Hidden ones are kept up to date, so they
/// come back without waiting for the server.
pub struct SetInlayHints;

impl Action for SetInlayHints {
    const ID: &'static str = "keydo_lsp.set_inlay_hints";
    const TITLE: &'static str = "Set Inlay Hints";
    const DESCRIPTION: &'static str =
        "Show the language server's types and parameter names inline.";
    const CATEGORY: &'static str = "LSP";
    type Params = Switch;
    type Target = PluginTarget<LspPlugin>;
}

impl SettingAction for SetInlayHints {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.inlay_hints)
    }
}

register_action!(SetInlayHints, LspPlugin::set_inlay_hints);

impl LspPlugin {
    fn set_inlay_hints(
        &mut self,
        switch: &Switch,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        ctx.dispatch().configure(SettingChange::new::<SetInlayHints>(*switch));
        Ok(())
    }
}
