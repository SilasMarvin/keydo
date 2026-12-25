use std::sync::Arc;

use keydo_core::action::Switch;
use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;

use super::*;

#[test]
fn a_late_branch_lookup_cannot_replace_the_branch_for_a_new_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("before");
    let buffer = Buffer::builder().from_file(path.clone()).build().unwrap();
    let mut stage =
        Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink));
    let buffer_id = stage.buffer().id();
    let new = dir.path().join("after");
    let mut git = GitPlugin::new();
    stage.handle_windowless(|ctx| {
        ctx.retarget_buffers(&[(buffer_id, new.clone())]);
        for (path, branch) in [(new, "current"), (path, "stale")] {
            let result =
                ResolvedBranch { buffer_id, path, branch: Some(branch.into()), dirty: false };
            git.on_branch_resolved(&result, ctx).unwrap();
        }
    });
    assert_eq!(stage.read_only(branch_text).as_deref(), Some("current"));
}

#[test]
fn blame_is_switched_on_and_off_or_toggled() {
    let buffer = Buffer::builder().from_rope("notes", "one\n".into()).build().unwrap();
    let mut stage =
        Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink));
    let mut git = GitPlugin::new();
    for (switch, shown) in [
        (Switch::On, true),
        (Switch::On, true),
        (Switch::Toggle, false),
        (Switch::Off, false),
        (Switch::Toggle, true),
    ] {
        stage.handle(|ctx| blame::toggle_blame(&mut git, &switch, ctx)).unwrap();
        assert_eq!(git.shared.blame_visible.load(Ordering::Relaxed), shown, "{switch:?}");
    }
}
