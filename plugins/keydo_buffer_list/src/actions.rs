use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::mode::Mode;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_picker::OpenSelectionArgs;

use crate::plugin::BufferListPlugin;
use crate::widget::BufferListPicker;
use crate::widget::CloseBufferListSelectionArgs;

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
    const ID: &'static str = "keydo_buffer_list.open_buffer_list";
    const TITLE: &'static str = "Open Buffer List";
    const DESCRIPTION: &'static str = "List the open buffers.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = PluginTarget<BufferListPlugin>;
}

register_action!(OpenBufferList, BufferListPlugin::open);

pub struct ShowBufferList;

impl Action for ShowBufferList {
    const ID: &'static str = "keydo_buffer_list.show_buffer_list";
    const TITLE: &'static str = "Show Buffer List";
    const DESCRIPTION: &'static str = "Show the list of open buffers in the current window.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<BufferListPlugin>;
}

register_action!(ShowBufferList, BufferListPlugin::show);

pub struct OpenSelectedBuffer;

impl Action for OpenSelectedBuffer {
    const ID: &'static str = "keydo_buffer_list.open_selected_buffer";
    const TITLE: &'static str = "Open Selected Buffer";
    const DESCRIPTION: &'static str =
        "Show the selected buffer in the current window or a new pane.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<OpenSelectionArgs>;
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(OpenSelectedBuffer, in BufferListMode, crate::widget::open_selected);

pub struct SaveSelectedBuffer;

impl Action for SaveSelectedBuffer {
    const ID: &'static str = "keydo_buffer_list.save_selected_buffer";
    const TITLE: &'static str = "Save Selected Buffer";
    const DESCRIPTION: &'static str = "Save the selected buffer to its file.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(SaveSelectedBuffer, in BufferListMode, crate::widget::save_selected);

pub struct CloseSelectedBuffer;

impl Action for CloseSelectedBuffer {
    const ID: &'static str = "keydo_buffer_list.close_selected_buffer";
    const TITLE: &'static str = "Close Selected Buffer";
    const DESCRIPTION: &'static str =
        "Close the selected buffer, refusing unsaved changes unless forced.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<CloseBufferListSelectionArgs>;
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(CloseSelectedBuffer, in BufferListMode, crate::widget::close_selected);

pub struct NextBufferItem;

impl Action for NextBufferItem {
    const ID: &'static str = "keydo_buffer_list.next_buffer_item";
    const TITLE: &'static str = "Next Buffer Item";
    const DESCRIPTION: &'static str = "Move to the next buffer in the list.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(NextBufferItem, in BufferListMode, BufferListPicker::select_next);

pub struct PrevBufferItem;

impl Action for PrevBufferItem {
    const ID: &'static str = "keydo_buffer_list.prev_buffer_item";
    const TITLE: &'static str = "Previous Buffer Item";
    const DESCRIPTION: &'static str = "Move to the previous buffer in the list.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(PrevBufferItem, in BufferListMode, BufferListPicker::select_prev);

pub struct CancelBufferList;

impl Action for CancelBufferList {
    const ID: &'static str = "keydo_buffer_list.cancel_buffer_list";
    const TITLE: &'static str = "Cancel Buffer List";
    const DESCRIPTION: &'static str = "Close the buffer list.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_action!(CancelBufferList, in BufferListMode, BufferListPicker::cancel);
