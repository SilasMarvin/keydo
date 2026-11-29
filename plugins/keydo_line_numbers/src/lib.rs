use keydo_core::context::Ctx;
use keydo_core::context::InWindow;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::tui::widget::document::gutter::GutterContext;
use keydo_core::tui::widget::document::gutter::GutterItem;
use keydo_core::tui::widget::document::gutter::GutterLineContext;
use keydo_core::tui::widget::document::gutter::GutterRenderer;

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
    fn setup(
        &mut self,
        registrar: &mut PluginRegistrar<'_, Self>,
    ) -> keydo_core::plugin::PluginResult {
        registrar.register_gutter(LineNumberGutter::new(self.config.clone()));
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

    fn digit_width(&self, ctx: &GutterContext<'_>, relative_active: bool) -> usize {
        if matches!(
            self.config,
            LineNumberConfig::Absolute { .. } | LineNumberConfig::Hybrid { .. }
        ) || !relative_active
        {
            return (ctx.doc_line_count + ctx.line_number_offset).max(1).to_string().len();
        }

        let view_lines = ctx.area.height as usize;
        let max_relative = view_lines.saturating_sub(1);
        let max_relative = max_relative.min(ctx.doc_line_count.saturating_sub(1));
        max_relative.max(1).to_string().len()
    }
}

impl GutterRenderer for LineNumberGutter {
    fn width(&self, ctx: &GutterContext<'_>) -> u16 {
        let relative_active = self.relative_enabled_for_mode(ctx.mode);
        let digits = self.digit_width(ctx, relative_active) as u16;
        digits.saturating_add(1)
    }

    fn on_line(
        &self,
        render_ctx: Ctx<'_, InWindow>,
        gutter_ctx: &GutterContext<'_>,
        line_ctx: &GutterLineContext,
        items: &mut Vec<GutterItem>,
    ) {
        let (show_on_virtual, show_on_wrapped) = match &self.config {
            LineNumberConfig::Absolute { show_on_virtual, show_on_wrapped }
            | LineNumberConfig::Relative { show_on_virtual, show_on_wrapped, .. }
            | LineNumberConfig::Hybrid { show_on_virtual, show_on_wrapped, .. } => {
                (*show_on_virtual, *show_on_wrapped)
            }
        };
        if (line_ctx.is_virtual && !show_on_virtual)
            || (line_ctx.is_soft_wrapped && !show_on_wrapped)
        {
            return;
        }
        let relative_active = self.relative_enabled_for_mode(gutter_ctx.mode);
        let digits = self.digit_width(gutter_ctx, relative_active);
        let offset = gutter_ctx.line_number_offset;
        let number = match self.config {
            LineNumberConfig::Absolute { .. } => line_ctx.doc_line + 1 + offset,
            LineNumberConfig::Relative { .. } => {
                if relative_active {
                    self.relative_number(line_ctx, offset)
                } else {
                    line_ctx.doc_line + 1 + offset
                }
            }
            LineNumberConfig::Hybrid { .. } => {
                if line_ctx.has_cursor {
                    self.current_line_value(line_ctx, offset)
                } else if relative_active {
                    self.relative_number(line_ctx, offset)
                } else {
                    line_ctx.doc_line + 1 + offset
                }
            }
        };
        let text = format!("{number:>width$} ", width = digits);
        let style = if line_ctx.has_cursor {
            render_ctx.runtime().theme().get("ui.linenr.selected")
        } else {
            render_ctx.runtime().theme().get("ui.linenr")
        };
        items.push(GutterItem { order: 0, span: Span::styled(text, style) });
    }
}

impl LineNumberGutter {
    fn current_line_value(&self, line_ctx: &GutterLineContext, offset: usize) -> usize {
        let current_line = match &self.config {
            LineNumberConfig::Relative { relative, .. }
            | LineNumberConfig::Hybrid { relative, .. } => relative.current_line,
            LineNumberConfig::Absolute { .. } => return line_ctx.doc_line + 1 + offset,
        };
        match current_line {
            RelativeCurrentLine::Absolute => line_ctx.doc_line + 1 + offset,
            RelativeCurrentLine::Zero => 0,
        }
    }

    fn relative_number(&self, line_ctx: &GutterLineContext, offset: usize) -> usize {
        if line_ctx.has_cursor {
            return self.current_line_value(line_ctx, offset);
        }
        line_ctx.doc_line.abs_diff(line_ctx.cursor_doc_line)
    }
}
