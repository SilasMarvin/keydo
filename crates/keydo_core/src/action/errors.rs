use std::any::TypeId;

use snafu::Location;
use snafu::Snafu;

use super::metadata::ActionId;
use crate::mode::ModeId;

#[derive(Snafu, Debug)]
#[snafu(visibility(pub))]
pub enum RegisterActionError {
    #[snafu(display("ActionId already exists: {action_id:?}"))]
    DuplicateActionId {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Widget action registered without any bindings: {action_id:?}"))]
    MissingWidgetBindings {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Widget action has bindings with conflicting widget types: {action_id:?}"))]
    ConflictingWidgetType {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Duplicate widget binding for {action_id:?} in mode {mode:?}"))]
    DuplicateWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: Option<ModeId>,
    },
}

#[derive(Snafu, Debug)]
#[snafu(visibility(pub))]
pub enum KeymapValidationError {
    #[snafu(display("Keybinding references unknown action: {action_id:?}"))]
    UnknownAction {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display(
        "Widget action {:?} bound for mode {:?} and widget {:?} but not registered for that binding",
        action_id,
        mode,
        widget_type,
    ))]
    UnregisteredWidgetBinding {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: ModeId,
        widget_type: TypeId,
    },
}
