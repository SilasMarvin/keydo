use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::register_mode;

use crate::plugin::FileSearchPlugin;
use crate::widget::FileSearchPickerWidget;
use crate::widget::OpenFileSearchSelectionArgs;

pub const FILE_SEARCH_MODE: &str = "keydo_file_search.file_search";

pub struct FileSearchPickerMode;

register_mode! {
    FileSearchPickerMode {
        const ID: &'static str = FILE_SEARCH_MODE;
        const TITLE: &'static str = "File Search";
        const DESCRIPTION: &'static str = "File search picker modal context.";
        type Widget = FileSearchPickerWidget;
    }
}

pub struct OpenFileSearch;

impl KeydoAction for OpenFileSearch {
    const ID: &'static str = "keydo_file_search.open";
    const TITLE: &'static str = "Open File Search";
    const DESCRIPTION: &'static str = "Open the file search widget in a floating client.";
    const CATEGORY: &'static str = "File Search";
    type Params = ();
    type Target = PluginTarget<FileSearchPlugin>;
}

keydo_core::register_action!(OpenFileSearch, FileSearchPlugin::open);

pub struct ShowFileSearch;

impl KeydoAction for ShowFileSearch {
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

impl KeydoAction for OpenFileSearchSelection {
    const ID: &'static str = "keydo_file_search.open_selection";
    const TITLE: &'static str = "Open File Search Selection";
    const DESCRIPTION: &'static str =
        "Open the selected file search entry in the current window or a new pane.";
    const CATEGORY: &'static str = "File Search";
    type Params = ParsedActionParams<OpenFileSearchSelectionArgs>;
    type Target = keydo_core::action::WidgetTarget<FileSearchPickerWidget>;
}

keydo_core::register_widget_action_in!(
    OpenFileSearchSelection,
    FileSearchPickerMode,
    crate::widget::open_selected
);

pub struct NextFileSearchMatch;

impl KeydoAction for NextFileSearchMatch {
    const ID: &'static str = "keydo_file_search.next_match";
    const TITLE: &'static str = "Next File Search Match";
    const DESCRIPTION: &'static str = "Move selection to the next file search match.";
    const CATEGORY: &'static str = "File Search";
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FileSearchPickerWidget>;
}

keydo_core::register_widget_action_in!(
    NextFileSearchMatch,
    FileSearchPickerMode,
    FileSearchPickerWidget::select_next
);

pub struct PrevFileSearchMatch;

impl KeydoAction for PrevFileSearchMatch {
    const ID: &'static str = "keydo_file_search.prev_match";
    const TITLE: &'static str = "Previous File Search Match";
    const DESCRIPTION: &'static str = "Move selection to the previous file search match.";
    const CATEGORY: &'static str = "File Search";
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FileSearchPickerWidget>;
}

keydo_core::register_widget_action_in!(
    PrevFileSearchMatch,
    FileSearchPickerMode,
    FileSearchPickerWidget::select_prev
);

pub struct CancelFileSearch;

impl KeydoAction for CancelFileSearch {
    const ID: &'static str = "keydo_file_search.cancel";
    const TITLE: &'static str = "Cancel File Search";
    const DESCRIPTION: &'static str = "Cancel the picker.";
    const CATEGORY: &'static str = "File Search";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FileSearchPickerWidget>;
}

keydo_core::register_widget_action_in!(
    CancelFileSearch,
    FileSearchPickerMode,
    FileSearchPickerWidget::cancel
);
