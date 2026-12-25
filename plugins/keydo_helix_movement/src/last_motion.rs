//! The last find, paragraph, syntax or text object motion, for `Alt+.` to make again.

use std::sync::Arc;

use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::mode::ModeId;
use keydo_core::movement::Movement;
use keydo_core::tui::widget::editor::Editor;

use crate::EditorSelect;

type Motion = dyn Fn(&mut Editor, Movement, &mut CtxMut<'_, Of<Editor>>) + Send + Sync;

/// The last motion of any window, with the count it was given.
#[derive(Default)]
struct Last(Option<Arc<Motion>>);

/// Makes `motion` and keeps it to be repeated.
pub(crate) fn make_motion(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    behaviour: Movement,
    motion: impl Fn(&mut Editor, Movement, &mut CtxMut<'_, Of<Editor>>) + Send + Sync + 'static,
) {
    motion(editor, behaviour, ctx);
    if let Some(mut extensions) = ctx.write_global_extensions() {
        extensions.get_or_default::<Last>().0 = Some(Arc::new(motion));
    }
}

/// Makes the last motion again, `times` times or until it goes no further. In select mode it
/// extends the selection, whichever mode it was first made in.
pub(crate) fn repeat_motion(editor: &mut Editor, ctx: &mut CtxMut<'_, Of<Editor>>, times: u16) {
    let last = ctx
        .read_only()
        .read_global_extensions()
        .and_then(|extensions| extensions.get::<Last>()?.0.clone());
    let Some(motion) = last else { return };
    let is_selecting = ctx.mode() == ModeId::of::<EditorSelect>();
    let behaviour = if is_selecting { Movement::Extend } else { Movement::Move };
    for _ in 0..times {
        let before = editor.document().selection().clone();
        motion(editor, behaviour, ctx);
        if *editor.document().selection() == before {
            break;
        }
    }
}
