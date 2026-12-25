//! A stage for the edits, showing text marked with its selection.

use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::test::plain;
use keydo_core::test::print;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::editor::Editor;

/// A stage showing `marked`, written as [`print`] reads it.
pub(crate) fn stage(marked: &str) -> Stage {
    let (text, selection) = print(marked);
    let buffer = Buffer::builder().from_rope("shown", text.into()).build().expect("a buffer");
    let env = runtime::env(EditorConfig::default());
    let mut stage = Stage::new(env, buffer, Arc::new(Recorder::default()));
    stage.act(|editor: &mut Editor, _| editor.set_selection(selection));
    stage
}

pub(crate) fn shown(stage: &mut Stage) -> String {
    stage.act(|editor: &mut Editor, _| {
        plain(editor.document().buffer().read().rope().clone(), editor.document().selection())
    })
}

/// Edits the editor on `stage`, and gives what the edit returns.
pub(crate) fn edit(
    stage: &mut Stage,
    edit: impl FnOnce(&mut Editor, &GlobalRuntime) -> bool,
) -> bool {
    stage.act(|editor: &mut Editor, ctx| edit(editor, ctx.runtime()))
}
