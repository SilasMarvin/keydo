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
    #[non_exhaustive]
    Registry { source: ActionRegistryError },

    #[snafu(display("Could not find the action `{action}`"))]
    #[non_exhaustive]
    UnknownAction { action: String },

    #[snafu(display("Could not encode the arguments to `{action}`"))]
    #[non_exhaustive]
    EncodeParams { action: String, source: serde_json::Error },

    #[snafu(transparent)]
    #[non_exhaustive]
    DecodeParams { source: ActionParamsError },
}

impl ActionRequestError {
    /// The help clap rendered for `--help` or `--version`, which is an answer and not a failure.
    pub(crate) fn help(&self) -> Option<&str> {
        match self {
            Self::Registry {
                source:
                    ActionRegistryError::ParseParams { source: ActionParamsError::Help { text } },
            } => Some(text),
            _ => None,
        }
    }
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
    {
        let params = serde_json::to_value(params.into())
            .context(EncodeParamsSnafu { action: A::ID.to_string() })?;
        Ok(ActionRequest::Typed(TypedRequest { action: A::ID.to_string(), params }))
    }

    pub fn resolve(
        self,
        registry: &ActionRegistry,
    ) -> Result<Option<ActionInvocation>, ActionRequestError> {
        match self {
            // Parsing found the registration, and set its dispatch on the invocation.
            ActionRequest::CommandLine(request) => {
                Ok(registry.parse_command_line(&request.command_line)?)
            }
            ActionRequest::Typed(request) => {
                let Some(registered) = registry.find(&request.action) else {
                    return Err(ActionRequestError::UnknownAction { action: request.action });
                };
                let params = (registered.decode_params)(request.params)?;
                Ok(Some(ActionInvocation::new(registered.id, params, registered.dispatch)))
            }
        }
    }
}

#[cfg(test)]
mod tests;
