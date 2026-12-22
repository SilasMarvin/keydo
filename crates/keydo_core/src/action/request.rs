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

    #[snafu(display("Unknown action: {action}"))]
    #[non_exhaustive]
    UnknownAction { action: String },

    #[snafu(display("Action resolved to missing registration: {action:?}"))]
    #[non_exhaustive]
    MissingRegistration { action: crate::action::ActionId },

    #[snafu(display("Failed to encode params for action {action}: {source}"))]
    #[non_exhaustive]
    EncodeParams { action: String, source: serde_json::Error },

    #[snafu(display("Failed to decode params for action {action}: {source}"))]
    #[non_exhaustive]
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

#[cfg(test)]
mod tests {
    use clap::Parser;
    use serde::Deserialize;
    use serde::Serialize;

    use super::*;
    use crate::action::ActionId;
    use crate::action::ActionParams;
    use crate::action::ClapParams;
    use crate::action::PluginTarget;
    use crate::action::registry::ActionRegistryBuilder;
    use crate::keymap::ParamsSource;
    use crate::plugin::Plugin;

    struct Owner;
    impl Plugin for Owner {
        type Requires = ();
    }

    #[derive(Debug, Default, Parser, Serialize, Deserialize)]
    struct GoArgs {
        line: u32,
    }

    struct Go;
    impl Action for Go {
        const ID: &'static str = "test.request.go";
        const TITLE: &'static str = "Go";
        const DESCRIPTION: &'static str = "Goes to a line.";
        const CATEGORY: &'static str = "test";
        type Params = ClapParams<GoArgs>;
        type Target = PluginTarget<Owner>;
    }

    #[test]
    fn an_invocation_by_type_reads_back_only_as_its_action() {
        let go = ActionInvocation::of::<Go>(GoArgs { line: 7 });

        assert_eq!(go.params_of::<Go>().map(|args| args.line), Some(7));
        assert!(go.params_of::<Unregistered>().is_none());
    }

    struct Unregistered;
    impl Action for Unregistered {
        const ID: &'static str = "test.request.unregistered";
        const TITLE: &'static str = "Unregistered";
        const DESCRIPTION: &'static str = "Never registered.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<Owner>;
    }

    fn registry() -> ActionRegistry {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_plugin_action::<Go>().expect("registers");
        builder.finish().expect("finishes")
    }

    #[test]
    fn a_malformed_command_reports_the_parser_error_without_dropping_arguments() {
        let request = ActionRequest::command_line("test.request.go --invalid 7");
        let args = ["--invalid".to_owned(), "7".to_owned()];
        let error = ClapParams::<GoArgs>::parse(&args).unwrap_err();
        assert_eq!(request.resolve(&registry()).unwrap_err().to_string(), error.to_string());
    }

    #[test]
    fn a_typed_request_arrives_with_the_params_it_was_given() {
        let request = ActionRequest::typed::<Go>(GoArgs { line: 7 }).expect("encodes");

        let invocation = request.resolve(&registry()).expect("resolves").expect("an invocation");

        assert_eq!(invocation.action(), ActionId::of::<Go>());
        let ParamsSource::Static(params) = invocation.params() else { panic!("static params") };
        let params = params.downcast_ref::<ClapParams<GoArgs>>().expect("Go's params");
        assert_eq!(params.line, 7);
    }

    #[test]
    fn a_typed_request_for_an_unregistered_action_is_refused() {
        let request = ActionRequest::typed::<Unregistered>(()).expect("encodes");

        let refused = request.resolve(&registry());

        assert!(matches!(refused, Err(ActionRequestError::UnknownAction { .. })), "{refused:?}");
    }

    #[test]
    fn params_that_do_not_fit_the_action_are_refused() {
        let request = ActionRequest::Typed(TypedRequest {
            action: Go::ID.to_string(),
            params: serde_json::json!({ "line": "seven" }),
        });

        let refused = request.resolve(&registry());

        assert!(matches!(refused, Err(ActionRequestError::DecodeParams { .. })), "{refused:?}");
    }
}
