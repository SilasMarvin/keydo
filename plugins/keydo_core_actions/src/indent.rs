//! Indentation actions on the focused editor, all computed from its buffer's indentation.

use keydo_core::action::Action;
use keydo_core::action::ActionParams;
use keydo_core::action::ActionParamsHelp;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::indent::IndentStyle;
use keydo_core::indent::IndentWidth;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;
use serde::Deserialize;
use serde::Serialize;

const CATEGORY: &str = "Editing";

pub struct InsertTab;

impl Action for InsertTab {
    const ID: &'static str = "keydo_core_actions.insert_tab";
    const TITLE: &'static str = "Insert Tab";
    const DESCRIPTION: &'static str =
        "Indent at each cursor to the next multiple of the buffer's indent width.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

fn insert_tab(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    editor.insert_tab(1, &ctx.config().editor, ctx.runtime());
    Ok(WidgetActionOutcome::done())
}

register_action!(InsertTab, in *, insert_tab);

pub struct SmartTab;

impl Action for SmartTab {
    const ID: &'static str = "keydo_core_actions.smart_tab";
    const TITLE: &'static str = "Smart Tab";
    const DESCRIPTION: &'static str = "After text on the line, move past the end of the syntax \
                                       node at each cursor; otherwise insert a tab.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

fn smart_tab(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    editor.smart_tab(&ctx.config().editor, ctx.runtime());
    Ok(WidgetActionOutcome::done())
}

register_action!(SmartTab, in *, smart_tab);

pub struct ReindentSelection;

impl Action for ReindentSelection {
    const ID: &'static str = "keydo_core_actions.reindent_selection";
    const TITLE: &'static str = "Reindent Selection";
    const DESCRIPTION: &'static str =
        "Indent every selected line as its language's indent query says.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

fn reindent_selection(
    editor: &mut Editor,
    _: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    editor.reindent_selection(&ctx.config().editor, ctx.runtime());
    Ok(WidgetActionOutcome::done())
}

register_action!(ReindentSelection, in *, reindent_selection);

/// What [`SetIndentStyle`] sets the buffer's indent style to: `Auto` drops the style set before,
/// and `Show` only says what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndentStyleChoice {
    Show,
    Auto,
    Tabs,
    /// 1 to [`IndentWidth::MAX`] spaces.
    Spaces(u8),
}

const MAX: u8 = IndentWidth::MAX;

impl ActionParams for IndentStyleChoice {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        let word = match argv {
            [] => return Ok(Self::Show),
            [word] => word.as_str(),
            _ => anyhow::bail!("Expected tabs or a number of spaces"),
        };
        match word {
            "auto" => return Ok(Self::Auto),
            "tabs" | "t" | "0" => return Ok(Self::Tabs),
            _ => {}
        }
        match word.parse::<u8>().ok().and_then(IndentWidth::new) {
            Some(width) => Ok(Self::Spaces(width.get())),
            None => anyhow::bail!("Expected auto, tabs or 1 to {MAX} spaces, not `{word}`"),
        }
    }

    fn help() -> ActionParamsHelp {
        let full = format!(
            "Usage: [auto|tabs|1-{MAX}]\n\n  (none)       Show the buffer's indent style.\n  auto         Indent as the file and its configuration say.\n  tabs, t, 0   Indent with tabs.\n  1-{MAX}         Indent with that many spaces."
        );
        ActionParamsHelp { usage: format!("[auto|tabs|1-{MAX}]").into(), full: Some(full.into()) }
    }
}

pub struct SetIndentStyle;

impl Action for SetIndentStyle {
    const ID: &'static str = "keydo_core_actions.set_indent_style";
    const TITLE: &'static str = "Set Indent Style";
    const DESCRIPTION: &'static str = "Indent the focused buffer with tabs or a number of spaces, \
                                       over what it was detected or configured to use, or go back \
                                       to that with `auto`.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = IndentStyleChoice;
    type Target = WidgetTarget<Editor>;
}

fn set_indent_style(
    editor: &mut Editor,
    choice: &IndentStyleChoice,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let style = match *choice {
        IndentStyleChoice::Show => {
            let buffer = editor.document().buffer().read();
            let indentation = buffer.indentation(&ctx.config().editor);
            let mut message = match (indentation.style(), indentation.level_width()) {
                (IndentStyle::Tabs, _) => "Indenting with tabs".to_owned(),
                (_, 1) => "Indenting with 1 space".to_owned(),
                (_, spaces) => format!("Indenting with {spaces} spaces"),
            };
            if buffer.indent_override().is_some() {
                message.push_str(" (set for this buffer)");
            }
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::info(message));
            return Ok(WidgetActionOutcome::done());
        }
        IndentStyleChoice::Auto => None,
        IndentStyleChoice::Tabs => Some(IndentStyle::Tabs),
        IndentStyleChoice::Spaces(spaces) => match IndentWidth::new(spaces) {
            Some(width) => Some(IndentStyle::Spaces(width)),
            None => anyhow::bail!("An indent is 1 to {MAX} spaces, not {spaces}"),
        },
    };
    editor.document().buffer().write().set_indent_override(style);
    Ok(WidgetActionOutcome::done())
}

register_action!(SetIndentStyle, in *, set_indent_style);

#[cfg(test)]
mod tests;
