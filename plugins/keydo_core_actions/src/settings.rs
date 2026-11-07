use clap::Parser;
use clap::builder::PossibleValuesParser;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::settings;
use keydo_core::settings::SettingEdit;
use serde::Deserialize;
use serde::Serialize;

use crate::CoreActionsPlugin;

#[derive(Debug, Clone, Parser, Serialize, Deserialize)]
pub struct SetSettingArgs {
    /// The setting's path in the config, such as `editor.soft_wrap.enable`.
    #[arg(value_parser = PossibleValuesParser::new(settings::all().iter().map(|s| s.name())))]
    pub name: String,
    #[arg(allow_hyphen_values = true)]
    pub value: String,
}

pub struct SetSetting;

impl KeydoAction for SetSetting {
    const ID: &'static str = "keydo_core_actions.set";
    const TITLE: &'static str = "Set Setting";
    const DESCRIPTION: &'static str = "Change a setting for the rest of the session.";
    const CATEGORY: &'static str = "Core";
    type Params = ParsedActionParams<SetSettingArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(SetSetting, set_setting);

fn set_setting(
    params: &ParsedActionParams<SetSettingArgs>,
    ctx: &mut dyn ExecutionContext,
) -> PluginActionResult {
    let SetSettingArgs { name, value } = &params.params;
    match settings::find(name).and_then(|setting| Ok((setting, setting.parse(value)?))) {
        Ok((setting, value)) => ctx.dispatch().configure(setting, SettingEdit::Set(value)),
        Err(err) => {
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(err.to_string()))
        }
    }
    Ok(PluginActionOutcome::Done)
}

#[derive(Debug, Clone, Parser, Serialize, Deserialize)]
pub struct ToggleSettingArgs {
    /// The path in the config of a setting that is on or off, such as `editor.soft_wrap.enable`.
    #[arg(value_parser = PossibleValuesParser::new(
        settings::all().iter().filter(|s| s.is_flag()).map(|s| s.name()),
    ))]
    pub name: String,
}

pub struct ToggleSetting;

impl KeydoAction for ToggleSetting {
    const ID: &'static str = "keydo_core_actions.toggle";
    const TITLE: &'static str = "Toggle Setting";
    const DESCRIPTION: &'static str = "Turn a setting on or off for the rest of the session.";
    const CATEGORY: &'static str = "Core";
    type Params = ParsedActionParams<ToggleSettingArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(ToggleSetting, toggle_setting);

fn toggle_setting(
    params: &ParsedActionParams<ToggleSettingArgs>,
    ctx: &mut dyn ExecutionContext,
) -> PluginActionResult {
    match settings::find(&params.params.name) {
        Ok(setting) => ctx.dispatch().configure(setting, SettingEdit::Toggle),
        Err(err) => {
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(err.to_string()))
        }
    }
    Ok(PluginActionOutcome::Done)
}

#[cfg(test)]
mod tests;
