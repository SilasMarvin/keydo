//! Indentation actions on the focused editor, all computed from its buffer's indentation.

use keydo_core::action::Action;
use keydo_core::action::ActionParams;
use keydo_core::action::ActionParamsHelp;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::indent::IndentStyle;
use keydo_core::indent::MAX_INDENT;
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

/// What [`SetIndentStyle`] sets the buffer's indent style to, or `Show` to only say what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndentStyleChoice {
    Show,
    Tabs,
    /// `1..=MAX_INDENT` spaces.
    Spaces(u8),
}

impl ActionParams for IndentStyleChoice {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        let word = match argv {
            [] => return Ok(Self::Show),
            [word] => word.as_str(),
            _ => anyhow::bail!("Expected tabs or a number of spaces"),
        };
        if matches!(word, "tabs" | "t" | "0") {
            return Ok(Self::Tabs);
        }
        match word.parse::<u8>() {
            Ok(spaces @ 1..=MAX_INDENT) => Ok(Self::Spaces(spaces)),
            _ => anyhow::bail!("Expected tabs or 1 to {MAX_INDENT} spaces, not `{word}`"),
        }
    }

    fn help() -> ActionParamsHelp {
        let full = format!(
            "Usage: [tabs|1-{MAX_INDENT}]\n\n  (none)       Show the buffer's indent style.\n  tabs, t, 0   Indent with tabs.\n  1-{MAX_INDENT}         Indent with that many spaces."
        );
        ActionParamsHelp { usage: format!("[tabs|1-{MAX_INDENT}]").into(), full: Some(full.into()) }
    }
}

pub struct SetIndentStyle;

impl Action for SetIndentStyle {
    const ID: &'static str = "keydo_core_actions.set_indent_style";
    const TITLE: &'static str = "Set Indent Style";
    const DESCRIPTION: &'static str = "Indent the focused buffer with tabs or a number of spaces, \
                                       over what it was detected or configured to use.";
    const CATEGORY: &'static str = CATEGORY;
    type Params = IndentStyleChoice;
    type Target = WidgetTarget<Editor>;
}

fn set_indent_style(
    editor: &mut Editor,
    choice: &IndentStyleChoice,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    match *choice {
        IndentStyleChoice::Show => {
            let indentation = editor.document().buffer().read().indentation(&ctx.config().editor);
            let message = match indentation.style() {
                IndentStyle::Tabs => "Indenting with tabs".to_owned(),
                IndentStyle::Spaces(1) => "Indenting with 1 space".to_owned(),
                IndentStyle::Spaces(spaces) => format!("Indenting with {spaces} spaces"),
            };
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::info(message));
        }
        IndentStyleChoice::Tabs => set_override(editor, IndentStyle::Tabs),
        IndentStyleChoice::Spaces(spaces @ 1..=MAX_INDENT) => {
            set_override(editor, IndentStyle::Spaces(spaces));
        }
        IndentStyleChoice::Spaces(spaces) => {
            anyhow::bail!("An indent is 1 to {MAX_INDENT} spaces, not {spaces}")
        }
    }
    Ok(WidgetActionOutcome::done())
}

fn set_override(editor: &Editor, style: IndentStyle) {
    editor.document().buffer().write().set_indent_override(Some(style));
}

register_action!(SetIndentStyle, in *, set_indent_style);

#[cfg(test)]
mod tests;
