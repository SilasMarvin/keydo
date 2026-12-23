use std::time::Duration;

use ropey::Rope;

use super::*;
use crate::buffer::core::Buffer;
use crate::config::EditorConfig;
use crate::plugin::registrar::PluginRegistrar;
use crate::test::runtime;
use crate::test::runtime::NoopDispatchSink;

/// Shouts at once with `loud`; keeps `quiet`'s replies, and notes what `quiet` is told to stop.
#[derive(Default)]
struct Formatters {
    kept: Vec<FormatReply>,
    stopped: Vec<FormatRequestId>,
}

impl Plugin for Formatters {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_formatter("loud", |_, request, reply, _| {
            let text = request.text.to_string().to_uppercase();
            reply.send(Ok(FormatOutput::Text(Rope::from(text))));
        });
        registrar
            .register_formatter(String::from("quiet"), |plugin, _, reply, _| {
                plugin.kept.push(reply)
            })
            .on_cancel(|plugin, id, _| plugin.stopped.push(id));
        Ok(())
    }
}

fn stage() -> (Stage, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("a.rs");
    std::fs::write(&path, "fn a() {}\n").expect("write");
    let env = runtime::env(EditorConfig::default());
    let configured = env.live_config().load();
    let buffer = Buffer::builder()
        .with_languages(configured.runtime.languages())
        .from_file(path)
        .build()
        .expect("buffer");
    (Stage::new(env, buffer, Arc::new(NoopDispatchSink)), dir)
}

#[test]
fn a_formatter_answers_the_request_it_is_handed() {
    let (mut stage, _dir) = stage();
    let mut plugged = Plugged::new(Formatters::default(), stage.env());
    let request = request(&stage);
    assert_eq!(request.language.name(), "rust");

    let mut call = format(&mut stage, &mut plugged, "loud", request);

    let Some(Ok(FormatOutput::Text(text))) = call.try_answer() else { panic!("answered") };
    assert_eq!(text.to_string(), "FN A() {}\n");
}

#[test]
fn another_formatter_name_is_not_called() {
    let (mut stage, _dir) = stage();
    let mut plugged = Plugged::new(Formatters::default(), stage.env());

    let mut call = {
        let request = request(&stage);
        format(&mut stage, &mut plugged, "quiet", request)
    };

    assert!(call.try_answer().is_none(), "kept, not answered");
    assert_eq!(plugged.plugin().kept.len(), 1);
}

#[tokio::test]
async fn cancelling_tells_the_reply_and_the_hook() {
    let (mut stage, _dir) = stage();
    let mut plugged = Plugged::new(Formatters::default(), stage.env());
    let call = {
        let request = request(&stage);
        format(&mut stage, &mut plugged, "quiet", request)
    };
    let reply = plugged.plugin().kept.pop().expect("kept");
    let cancelled = reply.cancelled();
    assert!(!reply.is_cancelled());

    call.cancel(&mut stage, &mut plugged);

    assert!(reply.is_cancelled());
    tokio::time::timeout(Duration::from_secs(5), cancelled).await.expect("resolves");
    assert_eq!(plugged.plugin().stopped, [call.id()]);
}

#[tokio::test]
async fn a_reply_dropped_unsent_answers_failed() {
    let (mut stage, _dir) = stage();
    let mut plugged = Plugged::new(Formatters::default(), stage.env());
    let mut call = {
        let request = request(&stage);
        format(&mut stage, &mut plugged, "quiet", request)
    };

    drop(plugged.plugin().kept.pop());

    let answer = call.answer(Duration::from_secs(5)).await.expect("answered");
    assert!(matches!(answer, Err(FormatError::Failed { .. })), "{answer:?}");
}

#[test]
#[should_panic(expected = "the plugin registers no formatter named \"absent\"")]
fn a_formatter_no_plugin_registers_is_a_test_error() {
    let (mut stage, _dir) = stage();
    let mut plugged = Plugged::new(Formatters::default(), stage.env());
    let request = request(&stage);

    format(&mut stage, &mut plugged, "absent", request);
}
