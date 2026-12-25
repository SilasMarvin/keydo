use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::mode::Mode;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_picker::OpenSelectionArgs;

use crate::plugin::FileSearchPlugin;
use crate::widget::FileSearchPickerWidget;

pub const FILE_SEARCH_MODE: &str = "keydo_file_search.file_search";

pub struct FileSearchPickerMode;

impl Mode for FileSearchPickerMode {
    const ID: &'static str = FILE_SEARCH_MODE;
    const TITLE: &'static str = "File Search";
    const DESCRIPTION: &'static str = "File search picker modal context.";
    type Widget = FileSearchPickerWidget;
}

register_mode!(FileSearchPickerMode);

pub struct OpenFileSearch;

impl Action for OpenFileSearch {
    const ID: &'static str = "keydo_file_search.open_file_search";
    const TITLE: &'static str = "Open File Search";
    const DESCRIPTION: &'static str = "Search the project's files by name.";
    const CATEGORY: &'static str = "File Search";
    type Params = ();
    type Target = PluginTarget<FileSearchPlugin>;
}

keydo_core::register_action!(OpenFileSearch, FileSearchPlugin::open);

pub struct ShowFileSearch;

impl Action for ShowFileSearch {
    const ID: &'static str = "keydo_file_search.show_file_search";
    const TITLE: &'static str = "Show File Search";
    const DESCRIPTION: &'static str = "Show the file search in the current window.";
    const CATEGORY: &'static str = "File Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<FileSearchPlugin>;
}

keydo_core::register_action!(ShowFileSearch, FileSearchPlugin::show);

pub struct OpenSelectedFile;

impl Action for OpenSelectedFile {
    const ID: &'static str = "keydo_file_search.open_selected_file";
    const TITLE: &'static str = "Open Selected File";
    const DESCRIPTION: &'static str = "Open the selected file in the current window or a new pane.";
    const CATEGORY: &'static str = "File Search";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<OpenSelectionArgs>;
    type Target = WidgetTarget<FileSearchPickerWidget>;
}

register_action!(
    OpenSelectedFile,
    in FileSearchPickerMode,
    crate::widget::open_selected
);

pub struct NextFileItem;

impl Action for NextFileItem {
    const ID: &'static str = "keydo_file_search.next_file_item";
    const TITLE: &'static str = "Next File Item";
    const DESCRIPTION: &'static str = "Move to the next file in the list.";
    const CATEGORY: &'static str = "File Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<FileSearchPickerWidget>;
}

register_action!(
    NextFileItem,
    in FileSearchPickerMode,
    FileSearchPickerWidget::select_next
);

pub struct PrevFileItem;

impl Action for PrevFileItem {
    const ID: &'static str = "keydo_file_search.prev_file_item";
    const TITLE: &'static str = "Previous File Item";
    const DESCRIPTION: &'static str = "Move to the previous file in the list.";
    const CATEGORY: &'static str = "File Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<FileSearchPickerWidget>;
}

register_action!(
    PrevFileItem,
    in FileSearchPickerMode,
    FileSearchPickerWidget::select_prev
);

pub struct CancelFileSearch;

impl Action for CancelFileSearch {
    const ID: &'static str = "keydo_file_search.cancel_file_search";
    const TITLE: &'static str = "Cancel File Search";
    const DESCRIPTION: &'static str = "Close the file search.";
    const CATEGORY: &'static str = "File Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<FileSearchPickerWidget>;
}

register_action!(
    CancelFileSearch,
    in FileSearchPickerMode,
    FileSearchPickerWidget::cancel
);
