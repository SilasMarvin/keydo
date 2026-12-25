//! One action per part of the config that can change while keydo runs. Each sends its change to
//! the runner, which applies it between handlers for the rest of the session.

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::action::Switch;
use keydo_core::config::GlobalConfig;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::register_action;
use keydo_core::settings::SettingAction;
use keydo_core::settings::SettingChange;

use crate::CoreActionsPlugin;

const CATEGORY: &str = "Settings";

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

pub struct ToggleSoftWrap;

impl Action for ToggleSoftWrap {
    const ID: &'static str = "keydo_core_actions.toggle_soft_wrap";
    const TITLE: &'static str = "Toggle Soft Wrap";
    const DESCRIPTION: &'static str = "Wrap lines too long for the view onto the next row.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for ToggleSoftWrap {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.soft_wrap.enable)
    }
}

register_action!(ToggleSoftWrap, set::<ToggleSoftWrap>);

pub struct ToggleSoftWrapAtTextWidth;

impl Action for ToggleSoftWrapAtTextWidth {
    const ID: &'static str = "keydo_core_actions.toggle_soft_wrap_at_text_width";
    const TITLE: &'static str = "Toggle Soft Wrap at Text Width";
    const DESCRIPTION: &'static str = "Wrap at the text width when the view is wider than it.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for ToggleSoftWrapAtTextWidth {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.soft_wrap.wrap_at_text_width)
    }
}

register_action!(ToggleSoftWrapAtTextWidth, set::<ToggleSoftWrapAtTextWidth>);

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

pub struct ToggleIndentGuides;

impl Action for ToggleIndentGuides {
    const ID: &'static str = "keydo_core_actions.toggle_indent_guides";
    const TITLE: &'static str = "Toggle Indent Guides";
    const DESCRIPTION: &'static str = "Draw a guide at each level of indentation.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for ToggleIndentGuides {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.indent_guides.render)
    }
}

register_action!(ToggleIndentGuides, set::<ToggleIndentGuides>);

pub struct ToggleCommentContinuation;

impl Action for ToggleCommentContinuation {
    const ID: &'static str = "keydo_core_actions.toggle_comment_continuation";
    const TITLE: &'static str = "Toggle Comment Continuation";
    const DESCRIPTION: &'static str =
        "Start a line opened from a line comment with the comment's token.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = Switch;
    type Target = PluginTarget<CoreActionsPlugin>;
}

impl SettingAction for ToggleCommentContinuation {
    fn apply(switch: &Switch, config: &mut GlobalConfig) -> bool {
        switch.apply(&mut config.editor.continue_comments)
    }
}

register_action!(ToggleCommentContinuation, set::<ToggleCommentContinuation>);

#[cfg(test)]
mod tests;
