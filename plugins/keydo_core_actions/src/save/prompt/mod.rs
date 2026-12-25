use std::path::Path;
use std::path::PathBuf;

use anyhow::anyhow;
use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::save;
use keydo_core::buffer::save::AfterSave;
use keydo_core::buffer::save::SaveTarget;
use keydo_core::buffer::shared::SharedBuffer;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::mode::Mode;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::term::KeyCode;
use keydo_core::term::KeyModifiers;
use keydo_core::term::TerminalInput;
use keydo_core::theme::ui;
use keydo_core::tui::popup::PROMPT_Z;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_stdx::error::with_causes;
use keydo_stdx::path::expand_tilde;

use crate::CoreActionsPlugin;

struct SaveAsMode;

impl Mode for SaveAsMode {
    const ID: &'static str = "keydo_core_actions.save_as_prompt";
    const TITLE: &'static str = "Save As";
    const DESCRIPTION: &'static str = "Choose a filename for this buffer.";
    type Widget = Prompt;
}

register_mode!(SaveAsMode);

struct Prompt {
    buffer: BufferId,
    source_generation: u64,
    from: Option<PathBuf>,
    base: PathBuf,
    input: InputLine,
    overwrite: Option<SaveTarget>,
    error: Option<String>,
    then: Option<AfterSave>,
}

pub(super) fn open(
    buffer: &SharedBuffer,
    path: Option<&Path>,
    then: Option<AfterSave>,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let (id, source_generation, from, whole) = {
        let buffer = buffer.read();
        let from = buffer.source().path().map(Path::to_owned);
        (buffer.id(), buffer.source_generation(), from, buffer.holds_whole_file())
    };
    let base = from.as_deref().and_then(Path::parent).unwrap_or(ctx.cwd()).to_path_buf();
    let target = path.map(|path| base.join(expand_tilde(path)));
    // With a path this call saves, so a failure says so; without one it only opens the prompt,
    // and the action's own `Could not run` says enough.
    let refuse = |condition: &str| match &target {
        Some(target) => anyhow!("Could not save {target:?}: {condition}"),
        None => anyhow!("{condition}"),
    };
    // A buffer with no file behind it, such as a scratch buffer, has no part to lose.
    if from.is_some() && !whole {
        return Err(refuse("The buffer holds only part of the file"));
    }
    let mut input =
        InputLine::new().with_mapper(TextInputMapper::new(TextInputConfig::single_line()));
    if let Some(initial) = path.or(from.as_deref()) {
        // Without a path to save to, this only fills the prompt with the current file's name.
        let Some(text) = initial.to_str() else {
            return Err(refuse("The file name is not UTF-8"));
        };
        if text.chars().any(char::is_control) {
            return Err(refuse("The file name has a control character"));
        }
        input.set_text(text);
    }
    let mut prompt = Prompt {
        buffer: id,
        source_generation,
        from,
        base,
        input,
        overwrite: None,
        error: None,
        then,
    };
    if path.is_some() && prompt.submit(&mut ctx.global_mut())? {
        return Ok(());
    }
    let handle = ctx.add_floating_focus::<SaveAsMode>(prompt, PROMPT_Z);
    ctx.set_focus(handle);
    Ok(())
}

/// Why Save As did not save what was typed.
#[derive(Debug)]
enum SubmitError {
    Closed,
    PathsChanged,
    NoFilename,
    Save(save::SaveFailed),
}

impl std::fmt::Display for SubmitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => f.write_str("The buffer was closed"),
            Self::PathsChanged => f.write_str("The buffer changed paths. Start Save As again."),
            Self::NoFilename => f.write_str("Enter a filename"),
            Self::Save(failed) => failed.fmt(f),
        }
    }
}

impl std::error::Error for SubmitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Save(failed) => Some(failed),
            Self::Closed | Self::PathsChanged | Self::NoFilename => None,
        }
    }
}

impl From<save::SaveFailed> for SubmitError {
    fn from(failed: save::SaveFailed) -> Self {
        Self::Save(failed)
    }
}

impl Prompt {
    /// Saves to the path typed, or asks first to overwrite another file; `true` once saved.
    fn submit(&mut self, ctx: &mut CtxMut<'_, Global>) -> Result<bool, SubmitError> {
        let overwrite = self.overwrite.take();
        let buffer = ctx.buffers().get(self.buffer).ok_or(SubmitError::Closed)?;
        if buffer.read().source_generation() != self.source_generation {
            return Err(SubmitError::PathsChanged);
        }
        let text = self.input.text();
        if text.is_empty() || text.ends_with('/') || text.ends_with("/.") {
            return Err(SubmitError::NoFilename);
        }
        let path = self.base.join(expand_tilde(Path::new(&text)));
        if self.from.as_ref() == Some(&path) {
            save::request_save(&buffer, self.then.take(), ctx);
            return Ok(true);
        }
        let target = match overwrite {
            Some(confirmed) => confirmed,
            None => {
                let target = SaveTarget::prepare(ctx.buffers(), self.buffer, path.clone())
                    .map_err(|err| save::SaveFailed::new(err, Some(&path)))?;
                if target.needs_confirmation() {
                    self.overwrite = Some(target);
                    return Ok(false);
                }
                target
            }
        };
        // A failed write leaves the prompt open to retry, so `then` waits for the next attempt.
        target
            .save(self.then.clone(), ctx)
            .map_err(|err| save::SaveFailed::new(err, Some(&path)))?;
        Ok(true)
    }

    fn confirm(
        &mut self,
        _: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        self.error = None;
        match self.submit(&mut ctx.global_mut()) {
            Ok(true) => ctx.remove(),
            Ok(false) => {}
            Err(err) => self.error = Some(with_causes(&err)),
        }
        Ok(WidgetActionOutcome::done())
    }

    fn cancel(
        &mut self,
        _: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        ctx.remove();
        Ok(WidgetActionOutcome::done())
    }
}

impl Renderable for Prompt {
    type Mount = Focus;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let theme = ctx.runtime().theme();
        let title = if self.overwrite.is_some() { " Overwrite? " } else { " Save As " };
        PopupFrame::block(theme).title(title).render(area, buf);
        let inner = PopupFrame::inner(area);
        self.input.render(inner, buf);
        if let Some(error) = &self.error
            && inner.height > 1
        {
            let row = Rect::new(inner.x, inner.y + 1, inner.width, 1);
            Line::styled(error.as_str(), theme.get(ui::ERROR)).render(row, buf);
        }
    }
}

impl Focusable for Prompt {
    fn cursor(&self, area: Rect, _ctx: Ctx<'_, Of<Self>>) -> Option<Cursor> {
        self.input.cursor(PopupFrame::inner(area))
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut CtxMut<'_, Of<Self>>) {
        if let TerminalInput::Paste(text) = input
            && text.chars().any(char::is_control)
        {
            self.overwrite = None;
            self.error = Some("Paste a single filename".into());
            return;
        }
        if let TerminalInput::Key(key) = input
            && key.modifiers == KeyModifiers::CONTROL
            && key.code == KeyCode::Char('u')
        {
            self.input.set_text("");
        } else if !self.input.edit(input, &ctx.config().editor) {
            return;
        }
        self.overwrite = None;
        self.error = None;
    }
}

impl Floatable for Prompt {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let height = PopupFrame::CHROME.height + 1 + u16::from(self.error.is_some());
        Some(ctx.window_area().centered(Constraint::Length(80), Constraint::Length(height)))
    }
}

macro_rules! prompt_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $handler:ident) => {
        struct $action;

        impl Action for $action {
            const ID: &'static str = concat!("keydo_core_actions.", $id);
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = "Buffers";
            const SEARCHABLE: bool = false;
            type Params = ();
            type Target = WidgetTarget<Prompt>;
        }

        register_action!($action, in SaveAsMode, Prompt::$handler);
    };
}

prompt_action!(
    ConfirmSaveAs,
    "confirm_save_as",
    "Confirm Save As",
    "Save the buffer under the path typed.",
    confirm
);
prompt_action!(
    CancelSaveAs,
    "cancel_save_as",
    "Cancel Save As",
    "Close the save as prompt without saving.",
    cancel
);

pub(crate) fn bind(registrar: &mut PluginRegistrar<'_, CoreActionsPlugin>) {
    let layer = registrar.default_keys();
    layer.bind::<SaveAsMode>().action::<ConfirmSaveAs>().keys("Enter");
    layer.bind::<SaveAsMode>().action::<CancelSaveAs>().keys("Esc");
}

#[cfg(test)]
mod tests;
