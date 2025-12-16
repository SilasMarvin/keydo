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
    #[snafu(display("Widget action registered without any contexts: {action_id:?}"))]
    MissingWidgetContexts {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Widget action has contexts with conflicting widget types: {action_id:?}"))]
    ConflictingWidgetType {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
    },
    #[snafu(display("Duplicate widget context for {action_id:?} in mode {mode:?}"))]
    DuplicateWidgetContext {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: ModeId,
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
        "Widget action {:?} bound for mode {:?} and widget {:?} but not registered for that context",
        action_id,
        mode,
        widget_type,
    ))]
    UnregisteredWidgetContext {
        #[snafu(implicit)]
        location: Location,
        action_id: ActionId,
        mode: ModeId,
        widget_type: TypeId,
    },
}
