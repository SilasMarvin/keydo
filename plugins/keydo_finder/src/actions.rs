use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::register_mode;

use crate::plugin::FinderPlugin;
use crate::widget::FinderPickerWidget;
use crate::widget::OpenFinderSelectionArgs;

pub const FINDER_MODE: &str = "keydo_finder.finder";

pub struct FinderPickerMode;

register_mode! {
    FinderPickerMode {
        const ID: &'static str = FINDER_MODE;
        const TITLE: &'static str = "Finder";
        const DESCRIPTION: &'static str = "File finder picker modal context.";
        type Widget = FinderPickerWidget;
    }
}

pub struct OpenFinder;

impl KeydoAction for OpenFinder {
    const ID: &'static str = "keydo_finder.open";
    const TITLE: &'static str = "Open Finder";
    const DESCRIPTION: &'static str = "Open the finder widget in a floating client.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = PluginTarget<FinderPlugin>;
}

keydo_core::register_action!(OpenFinder, FinderPlugin::open);

pub struct ShowFinder;

impl KeydoAction for ShowFinder {
    const ID: &'static str = "keydo_finder.show";
    const TITLE: &'static str = "Show Finder";
    const DESCRIPTION: &'static str = "Show the finder widget in the current window.";
    const CATEGORY: &'static str = "Finder";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<FinderPlugin>;
}

keydo_core::register_action!(ShowFinder, FinderPlugin::show);

pub struct OpenFinderSelection;

impl KeydoAction for OpenFinderSelection {
    const ID: &'static str = "keydo_finder.open_selection";
    const TITLE: &'static str = "Open Finder Selection";
    const DESCRIPTION: &'static str =
        "Open the selected finder entry in the current window or a new pane.";
    const CATEGORY: &'static str = "Finder";
    type Params = ParsedActionParams<OpenFinderSelectionArgs>;
    type Target = keydo_core::action::WidgetTarget<FinderPickerWidget>;
}

keydo_core::register_widget_action_in!(
    OpenFinderSelection,
    FinderPickerMode,
    crate::widget::open_selected
);

pub struct NextFinderMatch;

impl KeydoAction for NextFinderMatch {
    const ID: &'static str = "keydo_finder.next_match";
    const TITLE: &'static str = "Next Finder Match";
    const DESCRIPTION: &'static str = "Move selection to the next finder match.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FinderPickerWidget>;
}

keydo_core::register_widget_action_in!(
    NextFinderMatch,
    FinderPickerMode,
    FinderPickerWidget::select_next
);

pub struct PrevFinderMatch;

impl KeydoAction for PrevFinderMatch {
    const ID: &'static str = "keydo_finder.prev_match";
    const TITLE: &'static str = "Previous Finder Match";
    const DESCRIPTION: &'static str = "Move selection to the previous finder match.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FinderPickerWidget>;
}

keydo_core::register_widget_action_in!(
    PrevFinderMatch,
    FinderPickerMode,
    FinderPickerWidget::select_prev
);

pub struct CancelFinder;

impl KeydoAction for CancelFinder {
    const ID: &'static str = "keydo_finder.cancel";
    const TITLE: &'static str = "Cancel Finder";
    const DESCRIPTION: &'static str = "Cancel the picker.";
    const CATEGORY: &'static str = "Finder";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = keydo_core::action::WidgetTarget<FinderPickerWidget>;
}

keydo_core::register_widget_action_in!(CancelFinder, FinderPickerMode, FinderPickerWidget::cancel);
