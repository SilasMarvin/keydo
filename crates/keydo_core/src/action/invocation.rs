use crate::action::ActionId;
use crate::action::WidgetDispatch;

/// A concrete request to run an action with parameters and (optionally) a widget dispatch strategy.
///
/// This is a request to run an action that still needs to be validated.
///
/// We keep this as a struct instead of an enum (Plugin vs Widget) because the action kind is
/// resolved via the registry at runtime. An enum would still require validating that the action
/// ID matches the variant, and would potentially force command-line parsing to look up the registry
/// just to decide which variant to build. Keeping a single struct keeps the pipeline simpler while
/// the runtime checks remain in one place.
#[derive(Debug, Clone)]
pub struct ActionInvocation {
    pub action: ActionId,
    pub params: crate::keymap::ParamsSource,
    pub dispatch: Option<WidgetDispatch>,
}
