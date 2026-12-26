use keydo_core::config::GlobalConfig;
use keydo_core::editor::EditorBuilder;
use keydo_core::engine::Engine;
use keydo_core::logging::LoggingConfig;
use keydo_core::test::engine::RecordingMultiplexer;
use keydo_core::tui::widget::editor::NoopEditorMovementFactory;
use keydo_types::ServerId;
use tempfile::TempDir;
use tokio::time::Instant;

use super::*;

/// An engine that is never run, which is enough for clients that open no window.
fn engine() -> (Engine, EngineHandle) {
    let config = GlobalConfig::new(
        Arc::new(NoopEditorMovementFactory),
        Arc::new(RecordingMultiplexer::default()),
    );
    let editor = EditorBuilder::new(config).build().expect("an editor");
    let logging = LoggingConfig::new("keydo.log".into(), "info".to_string());
    Engine::new(editor, ServerId::new(1), logging).expect("an engine")
}

fn listener() -> (TempDir, UnixListener) {
    let dir = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(dir.path().join("server.sock")).unwrap();
    (dir, listener)
}

#[tokio::test(start_paused = true)]
async fn a_server_no_client_connects_to_stops() {
    let ((_engine, handle), (_dir, listener)) = (engine(), listener());
    let started = Instant::now();

    accept(&listener, &handle).await.unwrap();

    assert!(started.elapsed() >= FIRST_CLIENT_TIMEOUT);
}

#[tokio::test(start_paused = true)]
async fn a_connected_client_keeps_the_server_until_it_goes() {
    let ((_engine, handle), (dir, listener)) = (engine(), listener());
    let client = UnixStream::connect(dir.path().join("server.sock")).await.unwrap();
    let accepting = accept(&listener, &handle);
    tokio::pin!(accepting);

    tokio::select! {
        biased;
        _ = &mut accepting => panic!("stopped with a client connected"),
        () = sleep(FIRST_CLIENT_TIMEOUT * 10) => {}
    }
    drop(client);

    accepting.await.unwrap();
}
