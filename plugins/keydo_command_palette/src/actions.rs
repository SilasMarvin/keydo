use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::mode::Mode;
use keydo_core::register_action;
use keydo_core::register_mode;

use crate::plugin::CommandPalettePlugin;
use crate::widget::CommandPaletteWidget;

const COMMAND_PALETTE_MODE: &str = "keydo_command_palette.palette";

pub(crate) struct CommandPaletteMode;

impl Mode for CommandPaletteMode {
    const ID: &'static str = COMMAND_PALETTE_MODE;
    const TITLE: &'static str = "Command Palette";
    const DESCRIPTION: &'static str = "Modal context for entering commands into the palette.";
    type Widget = CommandPaletteWidget;
}

register_mode!(CommandPaletteMode);

register_action!(OpenCommandPalette, CommandPalettePlugin::open);
register_action!(ShowCommandPalette, CommandPalettePlugin::show);

pub struct OpenCommandPalette;

impl Action for OpenCommandPalette {
    const ID: &'static str = "keydo_command_palette.open_command_palette";
    const TITLE: &'static str = "Open Command Palette";
    const DESCRIPTION: &'static str = "Search for an action and run it.";
    const CATEGORY: &'static str = "Command Palette";
    type Params = ();
    type Target = PluginTarget<CommandPalettePlugin>;
}

pub struct ShowCommandPalette;

impl Action for ShowCommandPalette {
    const ID: &'static str = "keydo_command_palette.show_command_palette";
    const TITLE: &'static str = "Show Command Palette";
    const DESCRIPTION: &'static str = "Show the command palette in the current window.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<CommandPalettePlugin>;
}

pub(crate) struct RunSelectedCommand;

impl Action for RunSelectedCommand {
    const ID: &'static str = "keydo_command_palette.run_selected_command";
    const TITLE: &'static str = "Run Selected Command";
    const DESCRIPTION: &'static str = "Run the selected command and close the palette.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(RunSelectedCommand, in CommandPaletteMode, CommandPaletteWidget::accept);

pub(crate) struct CancelCommandPalette;

impl Action for CancelCommandPalette {
    const ID: &'static str = "keydo_command_palette.cancel_command_palette";
    const TITLE: &'static str = "Cancel Command Palette";
    const DESCRIPTION: &'static str = "Close the command palette without running a command.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(CancelCommandPalette, in CommandPaletteMode, CommandPaletteWidget::cancel);

pub(crate) struct CompleteSelectedCommand;

impl Action for CompleteSelectedCommand {
    const ID: &'static str = "keydo_command_palette.complete_selected_command";
    const TITLE: &'static str = "Complete Selected Command";
    const DESCRIPTION: &'static str =
        "Fill in the selected command's id, keeping the arguments typed.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(CompleteSelectedCommand, in CommandPaletteMode, CommandPaletteWidget::complete);

pub(crate) struct NextCommandItem;

impl Action for NextCommandItem {
    const ID: &'static str = "keydo_command_palette.next_command_item";
    const TITLE: &'static str = "Next Command Item";
    const DESCRIPTION: &'static str = "Move to the next command in the palette.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(NextCommandItem, in CommandPaletteMode, CommandPaletteWidget::select_next);

pub(crate) struct PrevCommandItem;

impl Action for PrevCommandItem {
    const ID: &'static str = "keydo_command_palette.prev_command_item";
    const TITLE: &'static str = "Previous Command Item";
    const DESCRIPTION: &'static str = "Move to the previous command in the palette.";
    const CATEGORY: &'static str = "Command Palette";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CommandPaletteWidget>;
}

register_action!(PrevCommandItem, in CommandPaletteMode, CommandPaletteWidget::select_prev);
