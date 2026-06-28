use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use snafu::ResultExt;
use snafu::Snafu;

use crate::action::ActionInvocation;
use crate::action::ActionKind;
use crate::action::ActionRegistry;
use crate::action::KeydoAction;
use crate::action::WidgetTargetOf;
use crate::action::metadata::ActionParamsError;
use crate::action::registry::ActionRegistryError;
use crate::action::resolve_dispatch;

#[derive(Debug, Snafu)]
pub enum ActionRequestError {
    #[snafu(transparent)]
    Registry { source: ActionRegistryError },

    #[snafu(display("Unknown action: {action}"))]
    UnknownAction { action: String },

    #[snafu(display("Action resolved to missing registration: {action:?}"))]
    MissingRegistration { action: crate::action::ActionId },

    #[snafu(display("Action {action} is not a plugin action"))]
    NotPlugin { action: String },

    #[snafu(display("Action {action} is not a widget action"))]
    NotWidget { action: String },

    #[snafu(display("Failed to decode params for action {action}: {source}"))]
    DecodeParams { action: String, source: ActionParamsError },

    #[snafu(display("Failed to resolve dispatch: {source}"))]
    ResolveDispatch { source: crate::action::ActionDispatchError },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ActionRequest {
    CommandLine(CommandLineRequest),
    TypedPlugin(TypedPluginRequest),
    TypedWidget(TypedWidgetRequest),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandLineRequest {
    command_line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypedPluginRequest {
    action: String,
    params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypedWidgetRequest {
    action: String,
    params: Value,
}

impl ActionRequest {
    pub fn command_line(command_line: impl Into<String>) -> Self {
        ActionRequest::CommandLine(CommandLineRequest { command_line: command_line.into() })
    }

    pub fn typed_widget<A, P>(params: P) -> anyhow::Result<Self>
    where
        A: KeydoAction,
        A::Target: WidgetTargetOf,
        A::Params: serde::Serialize,
        P: Into<A::Params>,
    {
        let params = params.into();
        Ok(ActionRequest::TypedWidget(TypedWidgetRequest {
            action: A::ID.to_string(),
            params: serde_json::to_value(params)?,
        }))
    }

    pub fn typed_plugin<A, P>(params: P) -> anyhow::Result<Self>
    where
        A: KeydoAction,
        A::Params: serde::Serialize,
        P: Into<A::Params>,
    {
        let params = params.into();
        Ok(ActionRequest::TypedPlugin(TypedPluginRequest {
            action: A::ID.to_string(),
            params: serde_json::to_value(params)?,
        }))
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
                let registered = registry
                    .get(&invocation.action)
                    .ok_or(ActionRequestError::MissingRegistration { action: invocation.action })?;
                (invocation, registered)
            }
            ActionRequest::TypedPlugin(request) => {
                let Some(action_id) = registry.find_id(&request.action) else {
                    return Err(ActionRequestError::UnknownAction { action: request.action });
                };
                let registered = registry
                    .get(&action_id)
                    .ok_or(ActionRequestError::MissingRegistration { action: action_id })?;
                if !matches!(registered.kind(), ActionKind::Plugin { .. }) {
                    return Err(ActionRequestError::NotPlugin { action: request.action });
                }
                let params = (registered.decode_params)(request.params)
                    .context(DecodeParamsSnafu { action: request.action })?;
                let invocation = ActionInvocation { action: action_id, params, dispatch: None };
                (invocation, registered)
            }
            ActionRequest::TypedWidget(request) => {
                let Some(action_id) = registry.find_id(&request.action) else {
                    return Err(ActionRequestError::UnknownAction { action: request.action });
                };
                let registered = registry
                    .get(&action_id)
                    .ok_or(ActionRequestError::MissingRegistration { action: action_id })?;
                if !matches!(registered.kind(), ActionKind::Widget { .. }) {
                    return Err(ActionRequestError::NotWidget { action: request.action });
                }
                let params = (registered.decode_params)(request.params)
                    .context(DecodeParamsSnafu { action: request.action })?;
                let invocation = ActionInvocation { action: action_id, params, dispatch: None };
                (invocation, registered)
            }
        };

        invocation.dispatch = resolve_dispatch(registered.kind(), registered.dispatch, None)
            .context(ResolveDispatchSnafu)?;
        Ok(Some(invocation))
    }
}
