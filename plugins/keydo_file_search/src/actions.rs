use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::mode::Mode;
use keydo_core::register_mode;

use crate::plugin::FileSearchPlugin;
use crate::widget::FileSearchPickerWidget;
use crate::widget::OpenFileSearchSelectionArgs;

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
    const ID: &'static str = "keydo_file_search.open";
    const TITLE: &'static str = "Open File Search";
    const DESCRIPTION: &'static str = "Open the file search widget in a floating client.";
    const CATEGORY: &'static str = "File Search";
    type Params = ();
    type Target = PluginTarget<FileSearchPlugin>;
}

keydo_core::register_action!(OpenFileSearch, FileSearchPlugin::open);

pub struct ShowFileSearch;

impl Action for ShowFileSearch {
    const ID: &'static str = "keydo_file_search.show";
    const TITLE: &'static str = "Show File Search";
    const DESCRIPTION: &'static str = "Show the file search widget in the current window.";
    const CATEGORY: &'static str = "File Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<FileSearchPlugin>;
}

keydo_core::register_action!(ShowFileSearch, FileSearchPlugin::show);

pub struct OpenFileSearchSelection;

impl Action for OpenFileSearchSelection {
    const ID: &'static str = "keydo_file_search.open_selection";
    const TITLE: &'static str = "Open File Search Selection";
    const DESCRIPTION: &'static str =
        "Open the selected file search entry in the current window or a new pane.";
    const CATEGORY: &'static str = "File Search";
    type Params = ClapParams<OpenFileSearchSelectionArgs>;
    type Target = keydo_core::action::WidgetTarget<FileSearchPickerWidget>;
}

keydo_core::register_action!(OpenFileSearchSelection, in FileSearchPickerMode, crate::widget::open_selected
);

pub struct NextFileSearchMatch;

impl Action for NextFileSearchMatch {
    const ID: &'static str = "keydo_file_search.next_match";
    const TITLE: &'static str = "Next File Search Match";
    const DESCRIPTION: &'static str = "Move selection to the next file search match.";
    const CATEGORY: &'static str = "File Search";
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FileSearchPickerWidget>;
}

keydo_core::register_action!(NextFileSearchMatch, in FileSearchPickerMode, FileSearchPickerWidget::select_next
);

pub struct PrevFileSearchMatch;

impl Action for PrevFileSearchMatch {
    const ID: &'static str = "keydo_file_search.prev_match";
    const TITLE: &'static str = "Previous File Search Match";
    const DESCRIPTION: &'static str = "Move selection to the previous file search match.";
    const CATEGORY: &'static str = "File Search";
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FileSearchPickerWidget>;
}

keydo_core::register_action!(PrevFileSearchMatch, in FileSearchPickerMode, FileSearchPickerWidget::select_prev
);

pub struct CancelFileSearch;

impl Action for CancelFileSearch {
    const ID: &'static str = "keydo_file_search.cancel";
    const TITLE: &'static str = "Cancel File Search";
    const DESCRIPTION: &'static str = "Cancel the picker.";
    const CATEGORY: &'static str = "File Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FileSearchPickerWidget>;
}

keydo_core::register_action!(CancelFileSearch, in FileSearchPickerMode, FileSearchPickerWidget::cancel
);
