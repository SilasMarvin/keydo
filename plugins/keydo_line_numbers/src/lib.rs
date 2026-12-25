//! A gutter of line numbers: absolute, relative to the cursor's line, or both.
//!
//! Add [`LineNumberPlugin`] with `add_plugin(LineNumberPlugin::new(config))`. A
//! [`LineNumberConfig`] picks the style. `Relative` and `Hybrid` number lines relative to the
//! cursor in the modes their [`RelativeConfig`] allows and absolutely elsewhere; `Hybrid` keeps
//! the gutter wide enough for absolute numbers. [`RelativeCurrentLine`] says what the cursor's
//! own line shows. Each style says whether virtual and soft-wrapped lines are numbered. The plugin
//! has no actions.

use keydo_core::context::Ctx;
use keydo_core::context::Global;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::theme::ui;
use keydo_core::tui::widget::document::gutter::GutterItem;
use keydo_core::tui::widget::document::gutter::GutterLine;
use keydo_core::tui::widget::document::gutter::GutterLines;
use keydo_core::tui::widget::document::gutter::GutterRenderer;
use keydo_core::tui::widget::document::provider::DocumentView;

#[derive(Debug, Clone)]
pub enum LineNumberConfig {
    Absolute { show_on_virtual: bool, show_on_wrapped: bool },
    Relative { relative: RelativeConfig, show_on_virtual: bool, show_on_wrapped: bool },
    Hybrid { relative: RelativeConfig, show_on_virtual: bool, show_on_wrapped: bool },
}

#[derive(Debug, Clone)]
pub struct RelativeConfig {
    pub enabled_modes: Vec<ModeId>,
    pub disabled_modes: Vec<ModeId>,
    pub current_line: RelativeCurrentLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelativeCurrentLine {
    Absolute,
    Zero,
}

pub struct LineNumberPlugin {
    config: LineNumberConfig,
}

impl LineNumberPlugin {
    pub fn new(config: LineNumberConfig) -> Self {
        Self { config }
    }
}

impl Plugin for LineNumberPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_gutter("line_numbers", LineNumberGutter::new(self.config.clone()));
        Ok(())
    }
}

pub struct LineNumberGutter {
    config: LineNumberConfig,
}

impl LineNumberGutter {
    pub fn new(config: LineNumberConfig) -> Self {
        Self { config }
    }

    /// A document drawn in no mode, such as a preview, is numbered absolutely.
    fn relative_enabled_for_mode(&self, mode: Option<ModeId>) -> bool {
        let Some(mode) = mode else { return false };
        let relative = match &self.config {
            LineNumberConfig::Relative { relative, .. } => relative,
            LineNumberConfig::Hybrid { relative, .. } => relative,
            LineNumberConfig::Absolute { .. } => return false,
        };
        if relative.disabled_modes.contains(&mode) {
            return false;
        }
        if relative.enabled_modes.is_empty() {
            return true;
        }
        relative.enabled_modes.contains(&mode)
    }

    fn digit_width(&self, lines: &GutterLines, relative_active: bool) -> usize {
        if matches!(
            self.config,
            LineNumberConfig::Absolute { .. } | LineNumberConfig::Hybrid { .. }
        ) || !relative_active
        {
            return (lines.line_count + lines.line_number_offset).max(1).to_string().len();
        }

        let view_lines = lines.area.height as usize;
        let max_relative = view_lines.saturating_sub(1);
        let max_relative = max_relative.min(lines.line_count.saturating_sub(1));
        max_relative.max(1).to_string().len()
    }
}

impl GutterRenderer for LineNumberGutter {
    fn width(&self, _: Ctx<'_, Global>, _: DocumentView<'_>, lines: &GutterLines) -> u16 {
        let relative_active = self.relative_enabled_for_mode(lines.mode);
        let digits = self.digit_width(lines, relative_active) as u16;
        digits.saturating_add(1)
    }

    fn on_line(
        &self,
        ctx: Ctx<'_, Global>,
        _: DocumentView<'_>,
        lines: &GutterLines,
        line: &GutterLine,
        items: &mut Vec<GutterItem>,
    ) {
        let (show_on_virtual, show_on_wrapped) = match &self.config {
            LineNumberConfig::Absolute { show_on_virtual, show_on_wrapped }
            | LineNumberConfig::Relative { show_on_virtual, show_on_wrapped, .. }
            | LineNumberConfig::Hybrid { show_on_virtual, show_on_wrapped, .. } => {
                (*show_on_virtual, *show_on_wrapped)
            }
        };
        if (line.is_virtual && !show_on_virtual) || (line.is_soft_wrapped && !show_on_wrapped) {
            return;
        }
        let relative_active = self.relative_enabled_for_mode(lines.mode);
        let digits = self.digit_width(lines, relative_active);
        let offset = lines.line_number_offset;
        let number = match self.config {
            LineNumberConfig::Absolute { .. } => line.doc_line + 1 + offset,
            LineNumberConfig::Relative { .. } => {
                if relative_active {
                    self.relative_number(line, offset)
                } else {
                    line.doc_line + 1 + offset
                }
            }
            LineNumberConfig::Hybrid { .. } => {
                if line.has_cursor {
                    self.current_line_value(line, offset)
                } else if relative_active {
                    self.relative_number(line, offset)
                } else {
                    line.doc_line + 1 + offset
                }
            }
        };
        let text = format!("{number:>width$} ", width = digits);
        let style = if line.has_cursor {
            ctx.runtime().theme().get(ui::LINENR_SELECTED)
        } else {
            ctx.runtime().theme().get(ui::LINENR)
        };
        items.push(GutterItem { order: 0, span: Span::styled(text, style) });
    }
}

impl LineNumberGutter {
    fn current_line_value(&self, line: &GutterLine, offset: usize) -> usize {
        let current_line = match &self.config {
            LineNumberConfig::Relative { relative, .. }
            | LineNumberConfig::Hybrid { relative, .. } => relative.current_line,
            LineNumberConfig::Absolute { .. } => return line.doc_line + 1 + offset,
        };
        match current_line {
            RelativeCurrentLine::Absolute => line.doc_line + 1 + offset,
            RelativeCurrentLine::Zero => 0,
        }
    }

    fn relative_number(&self, line: &GutterLine, offset: usize) -> usize {
        if line.has_cursor {
            return self.current_line_value(line, offset);
        }
        line.doc_line.abs_diff(line.cursor_doc_line)
    }
}
