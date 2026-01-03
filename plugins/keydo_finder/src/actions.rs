use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;

use crate::plugin::FinderPlugin;
use crate::widget::FinderMode;
use crate::widget::FinderWidget;
use crate::widget::OpenFinderSelectionArgs;

pub struct OpenFinder;

impl KeydoAction for OpenFinder {
    const ID: &'static str = "keydo_finder.open";
    const TITLE: &'static str = "Open Finder";
    const DESCRIPTION: &'static str = "Open the finder widget in a floating client.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = PluginTarget<FinderPlugin>;
}

register_action!(OpenFinder, FinderPlugin::open);

pub struct ShowFinder;

impl KeydoAction for ShowFinder {
    const ID: &'static str = "keydo_finder.show";
    const TITLE: &'static str = "Show Finder";
    const DESCRIPTION: &'static str = "Show the finder widget in the current window.";
    const CATEGORY: &'static str = "Finder";
    type Params = ParsedActionParams<crate::plugin::ShowFinderArgs>;
    type Target = PluginTarget<FinderPlugin>;
}

register_action!(ShowFinder, FinderPlugin::show);

pub struct OpenFinderSelection;

impl KeydoAction for OpenFinderSelection {
    const ID: &'static str = "keydo_finder.open_selection";
    const TITLE: &'static str = "Open Finder Selection";
    const DESCRIPTION: &'static str =
        "Open the selected finder entry in the current window or a new pane.";
    const CATEGORY: &'static str = "Finder";
    type Params = ParsedActionParams<OpenFinderSelectionArgs>;
    type Target = WidgetTarget<FinderWidget>;
}

register_widget_action_in!(OpenFinderSelection, FinderMode, FinderWidget::open_selected);

pub struct NextFinderMatch;

impl KeydoAction for NextFinderMatch {
    const ID: &'static str = "keydo_finder.next_match";
    const TITLE: &'static str = "Next Finder Match";
    const DESCRIPTION: &'static str = "Move selection to the next finder match.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = WidgetTarget<FinderWidget>;
}

register_widget_action_in!(NextFinderMatch, FinderMode, FinderWidget::select_next);

pub struct PrevFinderMatch;

impl KeydoAction for PrevFinderMatch {
    const ID: &'static str = "keydo_finder.prev_match";
    const TITLE: &'static str = "Previous Finder Match";
    const DESCRIPTION: &'static str = "Move selection to the previous finder match.";
    const CATEGORY: &'static str = "Finder";
    type Params = ();
    type Target = WidgetTarget<FinderWidget>;
}

register_widget_action_in!(PrevFinderMatch, FinderMode, FinderWidget::select_prev);
