use ropey::Rope;

use super::*;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::config::EditorConfig;
use crate::test::runtime;
use crate::test::runtime::NoopDispatchSink;
use crate::test::runtime::Stage;

fn wrapping(live: &LiveConfig) -> Arc<GlobalConfig> {
    let mut config = GlobalConfig::clone(&live.load().config);
    config.editor.soft_wrap.enable = true;
    Arc::new(config)
}

#[test]
fn a_clone_reads_each_change_with_its_revision() {
    let (env, mut writer) = runtime::env_and_writer(EditorConfig::default());
    let held = env.live_config.clone();
    let runtime = Arc::clone(&held.load().runtime);

    writer.store(wrapping(&held), Arc::clone(&runtime));
    writer.store(wrapping(&held), runtime);

    let now = held.load();
    assert!(now.config.editor.soft_wrap.enable);
    assert_eq!(now.revision, 2);
}

#[test]
fn a_snapshot_loaded_before_a_change_keeps_what_it_read() {
    let (env, mut writer) = runtime::env_and_writer(EditorConfig::default());
    let before = env.live_config.load();
    let runtime = Arc::clone(&before.runtime);

    writer.store(wrapping(&env.live_config), runtime);

    assert!(!before.config.editor.soft_wrap.enable);
    assert_eq!(before.revision, 0);
}

#[test]
fn a_handler_reads_the_config_it_started_with() {
    let (env, mut writer) = runtime::env_and_writer(EditorConfig::default());
    let wrapped = wrapping(&env.live_config);
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "live".into() },
        Rope::from_str("text\n"),
        None,
    );
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));

    stage.handle(|ctx| {
        writer.store(wrapped, Arc::clone(ctx.runtime()));

        assert!(!ctx.config().editor.soft_wrap.enable);
        assert!(ctx.live_config().load().config.editor.soft_wrap.enable);
    });
}
