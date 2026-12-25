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
    builder.finish()
}

#[test]
fn a_malformed_command_reports_the_parser_error_without_dropping_arguments() {
    let request = ActionRequest::command_line("test.request.go --invalid 7");
    let args = ["--invalid".to_owned(), "7".to_owned()];
    let error = ClapParams::<GoArgs>::parse(&args).unwrap_err();
    let resolved = request.resolve(&registry()).unwrap_err();
    assert_eq!(
        keydo_stdx::error::with_causes(&resolved),
        format!("Could not parse the arguments to `test.request.go`: {error}")
    );
}

#[test]
fn a_missing_argument_is_named() {
    let request = ActionRequest::command_line("test.request.go");

    let resolved = request.resolve(&registry()).unwrap_err();

    let shown = keydo_stdx::error::with_causes(&resolved);
    assert!(
        shown.starts_with(
            "Could not parse the arguments to `test.request.go`: error: the following \
                 required arguments were not provided:\n  <LINE>"
        ),
        "{shown}"
    );
}

#[test]
fn a_clap_error_is_the_cause_with_its_tip_and_usage() {
    let request = ActionRequest::command_line("test.request.go --lien 7");

    let shown = keydo_stdx::error::with_causes(&request.resolve(&registry()).unwrap_err());

    assert!(
        shown.starts_with(
            "Could not parse the arguments to `test.request.go`: \
                 error: unexpected argument '--lien' found"
        ),
        "{shown}"
    );
    assert!(shown.contains("tip: "), "{shown}");
    assert!(shown.contains("Usage: "), "{shown}");
}

#[test]
fn help_is_clap_s_whole_help_and_not_a_failure_to_parse() {
    let request = ActionRequest::command_line("test.request.go --help");

    let shown = keydo_stdx::error::with_causes(&request.resolve(&registry()).unwrap_err());

    assert!(shown.starts_with("Usage: "), "{shown}");
    assert!(shown.lines().any(|line| line.trim_start().starts_with("<LINE>")), "{shown}");
}

#[test]
fn a_plugin_asking_for_help_shows_it_as_information_and_sends_nothing() {
    use std::sync::Arc;

    use crate::buffer::core::Buffer;
    use crate::config::EditorConfig;
    use crate::notification::NotificationLevel;
    use crate::notification::UserNotification;
    use crate::test::engine;

    let recorder = Arc::new(engine::Recorder::default());
    let env = engine::env_with_actions(EditorConfig::default(), registry());
    let buffer = Buffer::builder().scratch("").build().expect("a buffer");
    let mut stage = engine::Stage::new(env, buffer, recorder.clone());
    recorder.take();

    let request = ActionRequest::command_line("test.request.go --help");
    stage.handle(|ctx| ctx.dispatch_request_here(request)).expect("help is an answer");

    let shown = recorder.take_events::<UserNotification>();
    let [notification] = shown.as_slice() else { panic!("shown once: {shown:?}") };
    assert_eq!(notification.level, NotificationLevel::Info);
    assert!(notification.message.starts_with("Usage: "), "{notification:?}");
    assert!(recorder.take_actions().is_empty());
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
