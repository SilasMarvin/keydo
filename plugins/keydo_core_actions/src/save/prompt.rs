use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::ensure;
use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::shared::SharedBuffer;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::keymap::LayerId;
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
use keydo_core::tui::popup::PROMPT_Z;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::document::save;
use keydo_core::tui::widget::document::save::SaveTarget;
use keydo_core::tui::widget::input_line::InputLine;
use keydo_stdx::path::expand_tilde;

use super::SaveAsReady;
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
    from: Option<PathBuf>,
    base: PathBuf,
    input: InputLine,
    overwrite: Option<SaveTarget>,
    matches: VecDeque<String>,
    error: Option<String>,
}

pub(super) fn open(
    buffer: &SharedBuffer,
    path: Option<&Path>,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let (id, from) = {
        let buffer = buffer.read();
        let from = buffer.source().path();
        ensure!(from.is_none() || buffer.holds_whole_file(), "Cannot save a partial file");
        (buffer.id(), from.map(Path::to_owned))
    };
    let base = from.as_deref().and_then(Path::parent).unwrap_or(ctx.cwd()).to_path_buf();
    let mut input =
        InputLine::new().with_mapper(TextInputMapper::new(TextInputConfig::single_line()));
    if let Some(initial) = path.or(from.as_deref()) {
        let text = initial.to_str().context("Cannot edit a non-UTF-8 filename")?;
        ensure!(!text.chars().any(char::is_control), "Invalid character in filename");
        input.set_text(text);
    }
    let mut prompt = Prompt {
        buffer: id,
        from,
        base,
        input,
        overwrite: None,
        matches: VecDeque::new(),
        error: None,
    };
    if path.is_some() && prompt.submit(&mut ctx.global_mut())? {
        return Ok(());
    }
    let handle = ctx.add_floating_focus::<SaveAsMode>(prompt, PROMPT_Z);
    ctx.set_focus(handle);
    Ok(())
}

impl Prompt {
    fn submit(&mut self, ctx: &mut CtxMut<'_, Global>) -> anyhow::Result<bool> {
        let buffer = ctx.buffers().get(self.buffer).context("The buffer was closed")?;
        ensure!(
            buffer.read().source().path() == self.from.as_deref(),
            "The buffer changed paths. Start Save As again."
        );
        let text = self.input.text();
        ensure!(!text.is_empty() && !text.ends_with('/'), "Enter a filename");
        let path = self.base.join(expand_tilde(Path::new(&text)));
        if self.from.as_ref() == Some(&path) {
            save::save_buffer(buffer, ctx.dispatch().clone());
            return Ok(true);
        }
        let target = match self.overwrite.take() {
            Some(confirmed) => confirmed,
            None => {
                let target = SaveTarget::prepare(ctx.buffers(), self.buffer, path)?;
                if target.needs_confirmation() {
                    self.overwrite = Some(target);
                    return Ok(false);
                }
                target
            }
        };
        target.submit::<SaveAsReady>(ctx)?;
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
            Err(err) => self.error = Some(err.to_string()),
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

    fn complete(
        &mut self,
        _: &(),
        _: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        self.overwrite = None;
        self.error = None;
        if self.matches.is_empty() {
            match completions(&self.base, &self.input.text()) {
                Ok(matches) => self.matches = matches.into(),
                Err(err) => {
                    self.error = Some(err.to_string());
                    return Ok(WidgetActionOutcome::done());
                }
            }
        }
        if let Some(next) = self.matches.front() {
            self.input.set_text(next);
            if self.matches.len() == 1 {
                self.matches.clear();
            } else {
                self.matches.rotate_left(1);
            }
        } else {
            self.error = Some("No matching paths".into());
        }
        Ok(WidgetActionOutcome::done())
    }
}

fn completions(base: &Path, text: &str) -> anyhow::Result<Vec<String>> {
    let (directory, prefix) = text.split_at(text.rfind('/').map_or(0, |i| i + 1));
    let root = base.join(expand_tilde(Path::new(directory)));
    let mut matches = Vec::new();
    for entry in fs::read_dir(&root).with_context(|| format!("Cannot read {}", root.display()))? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else { continue };
        if !name.starts_with(prefix) || name.chars().any(char::is_control) {
            continue;
        }
        let kind = entry.file_type()?;
        let directory_entry = kind.is_dir() || (kind.is_symlink() && entry.path().is_dir());
        let suffix = if directory_entry { "/" } else { "" };
        matches.push(format!("{directory}{name}{suffix}"));
    }
    matches.sort_unstable();
    Ok(matches)
}

impl Renderable for Prompt {
    type Mount = Focus;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let theme = ctx.runtime().theme();
        let title =
            if self.overwrite.is_some() { " Overwrite? " } else { " Save As · all panes " };
        PopupFrame::block(theme).title(title).render(area, buf);
        let inner = PopupFrame::inner(area);
        self.input.render(inner, buf);
        if inner.height > 1 {
            let (hint, style) = if let Some(error) = &self.error {
                (error.as_str(), "error")
            } else if self.overwrite.is_some() {
                ("Enter to overwrite · Esc to cancel", "warning")
            } else {
                ("Tab complete · Enter save · Esc cancel", "ui.text.muted")
            };
            let row = Rect::new(inner.x, inner.y + 1, inner.width, 1);
            Line::styled(hint, theme.get(style)).render(row, buf);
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
        self.matches.clear();
        self.overwrite = None;
        self.error = None;
    }
}

impl Floatable for Prompt {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        let height = 2 + PopupFrame::CHROME.height;
        Some(ctx.window_area().centered(Constraint::Length(80), Constraint::Length(height)))
    }
}

macro_rules! prompt_action {
    ($action:ident, $id:literal, $title:literal, $handler:ident) => {
        struct $action;

        impl Action for $action {
            const ID: &'static str = concat!("keydo_core_actions.", $id);
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $title;
            const CATEGORY: &'static str = "Core";
            const SEARCHABLE: bool = false;
            type Params = ();
            type Target = WidgetTarget<Prompt>;
        }

        register_action!($action, in SaveAsMode, Prompt::$handler);
    };
}

prompt_action!(Confirm, "confirm_save_as", "Confirm Save As", confirm);
prompt_action!(Cancel, "cancel_save_as", "Cancel Save As", cancel);
prompt_action!(Complete, "complete_save_as", "Complete File Path", complete);

pub(super) fn bind(registrar: &mut PluginRegistrar<'_, CoreActionsPlugin>) {
    let layer = registrar.keymaps_mut().push_layer(LayerId::new("keydo_core_actions.defaults"), 0);
    layer.bind::<SaveAsMode>().action::<Confirm>().keys("Enter");
    layer.bind::<SaveAsMode>().action::<Cancel>().keys("Esc");
    layer.bind::<SaveAsMode>().action::<Complete>().keys("Tab");
}

#[cfg(test)]
mod tests;
