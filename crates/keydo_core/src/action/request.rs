use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use snafu::ResultExt;
use snafu::Snafu;

use crate::action::Action;
use crate::action::invocation::ActionInvocation;
use crate::action::metadata::ActionParamsError;
use crate::action::registry::ActionRegistry;
use crate::action::registry::ActionRegistryError;

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum ActionRequestError {
    #[snafu(transparent)]
    Registry { source: ActionRegistryError },

    #[snafu(display("Unknown action: {action}"))]
    UnknownAction { action: String },

    #[snafu(display("Action resolved to missing registration: {action:?}"))]
    MissingRegistration { action: crate::action::ActionId },

    #[snafu(display("Failed to encode params for action {action}: {source}"))]
    EncodeParams { action: String, source: serde_json::Error },

    #[snafu(display("Failed to decode params for action {action}: {source}"))]
    DecodeParams { action: String, source: ActionParamsError },
}

/// Names an action to run, by command line or by type. Resolved against the registry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ActionRequest {
    CommandLine(CommandLineRequest),
    Typed(TypedRequest),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandLineRequest {
    command_line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypedRequest {
    action: String,
    params: Value,
}

impl ActionRequest {
    pub fn command_line(command_line: impl Into<String>) -> Self {
        ActionRequest::CommandLine(CommandLineRequest { command_line: command_line.into() })
    }

    /// Runs `A` with `params`.
    pub fn typed<A>(params: impl Into<A::Params>) -> Result<Self, ActionRequestError>
    where
        A: Action,
        A::Params: Serialize,
    {
        let params = serde_json::to_value(params.into())
            .context(EncodeParamsSnafu { action: A::ID.to_string() })?;
        Ok(ActionRequest::Typed(TypedRequest { action: A::ID.to_string(), params }))
    }

    pub fn resolve(
        self,
        registry: &ActionRegistry,
    ) -> Result<Option<ActionInvocation>, ActionRequestError> {
        let (mut invocation, registered) = match self {
            ActionRequest::CommandLine(request) => {
                let Some(invocation) = registry.parse_command_line(&request.command_line)? else {
                    return Ok(None);
                };
                let registered = registry.get(&invocation.action()).ok_or(
                    ActionRequestError::MissingRegistration { action: invocation.action() },
                )?;
                (invocation, registered)
            }
            ActionRequest::Typed(request) => {
                let Some(action_id) = registry.find_id(&request.action) else {
                    return Err(ActionRequestError::UnknownAction { action: request.action });
                };
                let registered = registry
                    .get(&action_id)
                    .ok_or(ActionRequestError::MissingRegistration { action: action_id })?;
                let params = (registered.decode_params)(request.params)
                    .context(DecodeParamsSnafu { action: request.action })?;
                (ActionInvocation::new(action_id, params, None), registered)
            }
        };

        invocation.set_dispatch(registered.dispatch);
        Ok(Some(invocation))
    }
}
