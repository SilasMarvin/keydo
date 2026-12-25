//! Moving text in and out of registers, the system clipboard among them.

use keydo_clipboard::ClipboardTarget;
use keydo_clipboard::read_system_clipboard;
use keydo_clipboard::write_to_system_clipboard;
use keydo_core::line_ending::LineEnding;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::tui::widget::editor::Editor;

use crate::carets::with_text;
use crate::edit::operate::Taken;
use crate::engine::EditorCtx;
use crate::operator::Target;
use crate::register::Deleted;
use crate::register::Yanked;
use crate::state::shared;

/// Puts the text of `taken` in a register: yanked, or deleted over the target given.
pub(crate) fn store(
    editor: &Editor,
    ctx: &mut EditorCtx<'_>,
    register: Option<char>,
    taken: &[Taken],
    deleted: Option<Target>,
    blockwise: bool,
) {
    let linewise = taken.iter().any(|taken| taken.span.linewise);
    let values: Vec<String> = with_text(editor, |text| {
        let value = |taken: &Taken| {
            let value = text.string(taken.span.start, taken.span.end);
            let mut value = normalize_line_endings(&value, LineEnding::LF).into_owned();
            value.push_str(&" ".repeat(taken.missing));
            if linewise && !value.ends_with('\n') {
                value.push('\n');
            }
            value
        };
        taken.iter().map(value).collect()
    });
    if let Some(target) = clipboard(register) {
        let text = Yanked { values: values.clone(), linewise, blockwise }.text();
        write_to_system_clipboard(text, &mut ctx.in_window_mut(), target);
    }
    if register == Some('_') {
        return;
    }
    let counts_as_lines = |target: Target| matches!(target, Target::Motion(motion) if motion.uses_numbered_register());
    let deleted = deleted.map(|target| {
        let many = blockwise && values.len() > 1;
        let numbered = many
            || linewise
            || counts_as_lines(target)
            || values.iter().any(|value| value.contains('\n'));
        if numbered { Deleted::Numbered } else { Deleted::Small }
    });
    let yanked = Yanked { values, linewise, blockwise };
    shared(ctx, |state| match deleted {
        Some(deleted) => state.registers.delete(register, yanked, deleted),
        None => state.registers.yank(register, yanked),
    });
}

fn clipboard(register: Option<char>) -> Option<ClipboardTarget> {
    match register {
        Some('+') => Some(ClipboardTarget::System),
        Some('*') => Some(ClipboardTarget::Primary),
        _ => None,
    }
}

pub(crate) fn read_register(ctx: &mut EditorCtx<'_>, register: Option<char>) -> Option<Yanked> {
    if let Some(target) = clipboard(register) {
        let text = read_system_clipboard(ctx, target);
        let linewise = text.ends_with('\n');
        return (!text.is_empty()).then(|| Yanked {
            values: vec![text],
            linewise,
            blockwise: false,
        });
    }
    shared(ctx, |state| state.registers.get(register).cloned())
}
