use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;

use crate::plugin::BufferListPlugin;
use crate::widget::BufferListPicker;
use crate::widget::CloseBufferListSelectionArgs;
use crate::widget::OpenBufferListSelectionArgs;

pub const BUFFER_LIST_MODE: &str = "keydo_buffer_list.buffer_list";

pub struct BufferListMode;

register_mode! {
    BufferListMode {
        const ID: &'static str = BUFFER_LIST_MODE;
        const TITLE: &'static str = "Buffer List";
        const DESCRIPTION: &'static str = "Buffer list picker modal context.";
        type Widget = BufferListPicker;
    }
}

pub struct OpenBufferList;

impl KeydoAction for OpenBufferList {
    const ID: &'static str = "keydo_buffer_list.open";
    const TITLE: &'static str = "Open Buffer List";
    const DESCRIPTION: &'static str = "Open the list of open buffers in a floating client.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = PluginTarget<BufferListPlugin>;
}

register_action!(OpenBufferList, BufferListPlugin::open);

pub struct ShowBufferList;

impl KeydoAction for ShowBufferList {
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

impl KeydoAction for OpenBufferListSelection {
    const ID: &'static str = "keydo_buffer_list.open_selection";
    const TITLE: &'static str = "Open Buffer List Selection";
    const DESCRIPTION: &'static str =
        "Show the selected buffer in the current window or a new pane.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ParsedActionParams<OpenBufferListSelectionArgs>;
    type Target = WidgetTarget<BufferListPicker>;
}

register_widget_action_in!(OpenBufferListSelection, BufferListMode, crate::widget::open_selected);

pub struct SaveBufferListSelection;

impl KeydoAction for SaveBufferListSelection {
    const ID: &'static str = "keydo_buffer_list.save_selection";
    const TITLE: &'static str = "Save Buffer List Selection";
    const DESCRIPTION: &'static str = "Save the selected buffer to its file.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_widget_action_in!(SaveBufferListSelection, BufferListMode, crate::widget::save_selected);

pub struct CloseBufferListSelection;

impl KeydoAction for CloseBufferListSelection {
    const ID: &'static str = "keydo_buffer_list.close_selection";
    const TITLE: &'static str = "Close Buffer List Selection";
    const DESCRIPTION: &'static str =
        "Close the selected buffer, refusing unsaved changes unless forced.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ParsedActionParams<CloseBufferListSelectionArgs>;
    type Target = WidgetTarget<BufferListPicker>;
}

register_widget_action_in!(CloseBufferListSelection, BufferListMode, crate::widget::close_selected);

pub struct NextBufferListMatch;

impl KeydoAction for NextBufferListMatch {
    const ID: &'static str = "keydo_buffer_list.next_match";
    const TITLE: &'static str = "Next Buffer List Match";
    const DESCRIPTION: &'static str = "Move selection to the next buffer.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_widget_action_in!(NextBufferListMatch, BufferListMode, BufferListPicker::select_next);

pub struct PrevBufferListMatch;

impl KeydoAction for PrevBufferListMatch {
    const ID: &'static str = "keydo_buffer_list.prev_match";
    const TITLE: &'static str = "Previous Buffer List Match";
    const DESCRIPTION: &'static str = "Move selection to the previous buffer.";
    const CATEGORY: &'static str = "Buffer List";
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_widget_action_in!(PrevBufferListMatch, BufferListMode, BufferListPicker::select_prev);

pub struct CancelBufferList;

impl KeydoAction for CancelBufferList {
    const ID: &'static str = "keydo_buffer_list.cancel";
    const TITLE: &'static str = "Cancel Buffer List";
    const DESCRIPTION: &'static str = "Close the buffer list.";
    const CATEGORY: &'static str = "Buffer List";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<BufferListPicker>;
}

register_widget_action_in!(CancelBufferList, BufferListMode, BufferListPicker::cancel);
