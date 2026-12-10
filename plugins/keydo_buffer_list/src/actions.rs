use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::mode::Mode;
use keydo_core::register_action;
use keydo_core::register_mode;

use crate::plugin::BufferListPlugin;
use crate::widget::BufferListPicker;
use crate::widget::CloseBufferListSelectionArgs;
use crate::widget::OpenBufferListSelectionArgs;

pub const BUFFER_LIST_MODE: &str = "keydo_buffer_list.buffer_list";

pub struct BufferListMode;

impl Mode for BufferListMode {
    const ID: &'static str = BUFFER_LIST_MODE;
    const TITLE: &'static str = "Buffer List";
    const DESCRIPTION: &'static str = "Buffer list picker modal context.";
    type Widget = BufferListPicker;
}

register_mode!(BufferListMode);

pub struct OpenBufferList;

impl Action for OpenBufferList {
    const ID: &'static str = "keydo_buffer_list.open";
    const TITLE: &'static str = "Open Buffer List";
    const DESCRIPTION: &'static str = "Open the list of open buffers in a floating client.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = PluginTarget<BufferListPlugin>;
}

register_action!(OpenBufferList, BufferListPlugin::open);

pub struct ShowBufferList;

impl Action for ShowBufferList {
    const ID: &'static str = "keydo_buffer_list.show";
    const TITLE: &'static str = "Show Buffer List";
    const DESCRIPTION: &'static str = "Show the list of open buffers in the current window.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<BufferListPlugin>;
}

register_action!(ShowBufferList, BufferListPlugin::show);

pub struct OpenBufferListSelection;

impl Action for OpenBufferListSelection {
    const ID: &'static str = "keydo_buffer_list.open_selection";
    const TITLE: &'static str = "Open Buffer List Selection";
    const DESCRIPTION: &'static str =
        "Show the selected buffer in the current window or a new pane.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ClapParams<OpenBufferListSelectionArgs>;
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(OpenBufferListSelection, in BufferListMode, crate::widget::open_selected);

pub struct SaveBufferListSelection;

impl Action for SaveBufferListSelection {
    const ID: &'static str = "keydo_buffer_list.save_selection";
    const TITLE: &'static str = "Save Buffer List Selection";
    const DESCRIPTION: &'static str = "Save the selected buffer to its file.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(SaveBufferListSelection, in BufferListMode, crate::widget::save_selected);

pub struct CloseBufferListSelection;

impl Action for CloseBufferListSelection {
    const ID: &'static str = "keydo_buffer_list.close_selection";
    const TITLE: &'static str = "Close Buffer List Selection";
    const DESCRIPTION: &'static str =
        "Close the selected buffer, refusing unsaved changes unless forced.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ClapParams<CloseBufferListSelectionArgs>;
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(CloseBufferListSelection, in BufferListMode, crate::widget::close_selected);

pub struct NextBufferListMatch;

impl Action for NextBufferListMatch {
    const ID: &'static str = "keydo_buffer_list.next_match";
    const TITLE: &'static str = "Next Buffer List Match";
    const DESCRIPTION: &'static str = "Move selection to the next buffer.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(NextBufferListMatch, in BufferListMode, BufferListPicker::select_next);

pub struct PrevBufferListMatch;

impl Action for PrevBufferListMatch {
    const ID: &'static str = "keydo_buffer_list.prev_match";
    const TITLE: &'static str = "Previous Buffer List Match";
    const DESCRIPTION: &'static str = "Move selection to the previous buffer.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(PrevBufferListMatch, in BufferListMode, BufferListPicker::select_prev);

pub struct CancelBufferList;

impl Action for CancelBufferList {
    const ID: &'static str = "keydo_buffer_list.cancel";
    const TITLE: &'static str = "Cancel Buffer List";
    const DESCRIPTION: &'static str = "Close the buffer list.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(CancelBufferList, in BufferListMode, BufferListPicker::cancel);
