//! One action per part of the config that can change while keydo runs. Each sends its change to
//! the runner, which applies it between handlers for the rest of the session.

use keydo_core::action::Action;
use keydo_core::action::ActionParams;
use keydo_core::action::ActionParamsHelp;
use keydo_core::action::PluginTarget;
use keydo_core::config::GlobalConfig;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::register_action;
use keydo_core::settings::SettingAction;
use keydo_core::settings::SettingChange;
use serde::Deserialize;
use serde::Serialize;

use crate::CoreActionsPlugin;

const CATEGORY: &str = "Settings";

/// What a setting that is on or off is set to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Switch {
    On,
    Off,
    Toggle,
}

impl Switch {
    /// Sets or flips `flag`, returning whether that changed it.
    pub fn apply(self, flag: &mut bool) -> bool {
        let next = match self {
            Self::On => true,
            Self::Off => false,
            Self::Toggle => !*flag,
        };
        replace(flag, next)
    }
}

impl ActionParams for Switch {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        match argv {
            [word] => match word.as_str() {
                "on" | "true" => Ok(Self::On),
                "off" | "false" => Ok(Self::Off),
                "toggle" => Ok(Self::Toggle),
                _ => anyhow::bail!("Expected on, off or toggle, not `{word}`"),
            },
            _ => anyhow::bail!("Expected one of on, off or toggle"),
        }
    }

    fn help() -> ActionParamsHelp {
        let full = "Usage: <on|off|toggle>\n\n  on, true     Turn it on.\n  off, false   Turn it off.\n  toggle       Flip it.";
        ActionParamsHelp { usage: "<on|off|toggle>".into(), full: Some(full.into()) }
    }
}

/// Sets `field` to `value`, returning whether that changed it.
fn replace<T: PartialEq>(field: &mut T, value: T) -> bool {
    let changed = *field != value;
    *field = value;
    changed
}

/// Sends the change `A` makes with `params` to the runner.
fn set<A: SettingAction>(
    _: &mut CoreActionsPlugin,
    params: &A::Params,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()>
where
    A::Params: Clone,
{
    ctx.dispatch().configure(SettingChange::new::<A>(params.clone()));
    Ok(())
}

pub struct SetTheme;

impl Action for SetTheme {
    const ID: &'static str = "keydo_core_actions.set_theme";
    const TITLE: &'static str = "Set Theme";
    const DESCRIPTION: &'static str = "Draw every window in a theme.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = String;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetTheme {
    fn apply(name: &String, config: &mut GlobalConfig) -> bool {
        replace(&mut config.theme.name, name.clone())
    }
}

register_action!(SetTheme, set::<SetTheme>);

pub struct SetSoftWrap;

impl Action for SetSoftWrap {
    const ID: &'static str = "keydo_core_actions.set_soft_wrap";
    const TITLE: &'static str = "Set Soft Wrap";
    const DESCRIPTION: &'static str = "Wrap lines too long for the view onto the next row.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetSoftWrap {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.soft_wrap.enable)
    }
}

register_action!(SetSoftWrap, set::<SetSoftWrap>);

pub struct SetSoftWrapAtTextWidth;

impl Action for SetSoftWrapAtTextWidth {
    const ID: &'static str = "keydo_core_actions.set_soft_wrap_at_text_width";
    const TITLE: &'static str = "Set Soft Wrap At Text Width";
    const DESCRIPTION: &'static str = "Wrap at the text width when the view is wider than it.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetSoftWrapAtTextWidth {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.soft_wrap.wrap_at_text_width)
    }
}

register_action!(SetSoftWrapAtTextWidth, set::<SetSoftWrapAtTextWidth>);

pub struct SetSoftWrapMaxWrap;

impl Action for SetSoftWrapMaxWrap {
    const ID: &'static str = "keydo_core_actions.set_soft_wrap_max_wrap";
    const TITLE: &'static str = "Set Soft Wrap Max Wrap";
    const DESCRIPTION: &'static str =
        "Set the most space left at the end of a row before a word is split across rows.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = u16;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetSoftWrapMaxWrap {
    fn apply(columns: &u16, config: &mut GlobalConfig) -> bool {
        replace(&mut config.editor.soft_wrap.max_wrap, *columns)
    }
}

register_action!(SetSoftWrapMaxWrap, set::<SetSoftWrapMaxWrap>);

pub struct SetSoftWrapMaxIndentRetain;

impl Action for SetSoftWrapMaxIndentRetain {
    const ID: &'static str = "keydo_core_actions.set_soft_wrap_max_indent_retain";
    const TITLE: &'static str = "Set Soft Wrap Max Indent Retain";
    const DESCRIPTION: &'static str =
        "Set the most indentation a wrapped row carries over from its line.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = u16;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetSoftWrapMaxIndentRetain {
    fn apply(columns: &u16, config: &mut GlobalConfig) -> bool {
        replace(&mut config.editor.soft_wrap.max_indent_retain, *columns)
    }
}

register_action!(SetSoftWrapMaxIndentRetain, set::<SetSoftWrapMaxIndentRetain>);

pub struct SetSoftWrapIndicator;

impl Action for SetSoftWrapIndicator {
    const ID: &'static str = "keydo_core_actions.set_soft_wrap_indicator";
    const TITLE: &'static str = "Set Soft Wrap Indicator";
    const DESCRIPTION: &'static str = "Set what is drawn at the start of each wrapped row.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = String;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetSoftWrapIndicator {
    fn apply(indicator: &String, config: &mut GlobalConfig) -> bool {
        replace(&mut config.editor.soft_wrap.wrap_indicator, indicator.clone())
    }
}

register_action!(SetSoftWrapIndicator, set::<SetSoftWrapIndicator>);

pub struct SetTextWidth;

impl Action for SetTextWidth {
    const ID: &'static str = "keydo_core_actions.set_text_width";
    const TITLE: &'static str = "Set Text Width";
    const DESCRIPTION: &'static str = "Set the preferred line width for wrapping and formatting.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = u16;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetTextWidth {
    fn apply(columns: &u16, config: &mut GlobalConfig) -> bool {
        replace(&mut config.editor.text_width, *columns)
    }
}

register_action!(SetTextWidth, set::<SetTextWidth>);

pub struct SetScrolloff;

impl Action for SetScrolloff {
    const ID: &'static str = "keydo_core_actions.set_scrolloff";
    const TITLE: &'static str = "Set Scrolloff";
    const DESCRIPTION: &'static str = "Set the rows kept visible above and below the cursor.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = u16;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetScrolloff {
    fn apply(rows: &u16, config: &mut GlobalConfig) -> bool {
        replace(&mut config.editor.scrolloff, *rows)
    }
}

register_action!(SetScrolloff, set::<SetScrolloff>);

pub struct SetIndentGuides;

impl Action for SetIndentGuides {
    const ID: &'static str = "keydo_core_actions.set_indent_guides";
    const TITLE: &'static str = "Set Indent Guides";
    const DESCRIPTION: &'static str = "Draw a guide at each level of indentation.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetIndentGuides {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.indent_guides.render)
    }
}

register_action!(SetIndentGuides, set::<SetIndentGuides>);

pub struct SetContinueComments;

impl Action for SetContinueComments {
    const ID: &'static str = "keydo_core_actions.set_continue_comments";
    const TITLE: &'static str = "Set Continue Comments";
    const DESCRIPTION: &'static str =
        "Start a line opened from a line comment with the comment's token.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetContinueComments {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.continue_comments)
    }
}

register_action!(SetContinueComments, set::<SetContinueComments>);

pub struct SetFormatOnSave;

impl Action for SetFormatOnSave {
    const ID: &'static str = "keydo_core_actions.set_format_on_save";
    const TITLE: &'static str = "Set Format On Save";
    const DESCRIPTION: &'static str =
        "Run the language's formatter before each save, where the language does not say.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for SetFormatOnSave {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.format.on_save)
    }
}

register_action!(SetFormatOnSave, set::<SetFormatOnSave>);

#[cfg(test)]
mod tests;
