use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::mode::ModeId;
use crate::mode::register_mode;
use crate::tui::widget::FocusEntry;
use crate::tui::widget::Focusable;
use crate::tui::widget::RenderContext;
use crate::tui::widget::Renderable;

pub const SPLASH_MODE_ID: &str = "core.splash";

pub struct SplashMode;

register_mode! {
    SplashMode {
        const ID: &'static str = SPLASH_MODE_ID;
        const TITLE: &'static str = "Splash";
        const DESCRIPTION: &'static str = "Initial splash screen.";
        type Widget = SplashWidget;
    }
}

pub struct SplashWidget {
    text: String,
}

impl SplashWidget {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }
}

impl Renderable for SplashWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, _ctx: &RenderContext) {
        if area.width == 0 || area.height == 0 {
            return;
        }

        let text = self.text.as_str();
        if text.is_empty() {
            return;
        }

        let width = text.len() as u16;
        let x = area.x + area.width.saturating_sub(width) / 2;
        let y = area.y + area.height / 2;
        buf.set_string(x, y, text, ratatui::style::Style::default());
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for SplashWidget {}

#[derive(Clone, Debug)]
pub struct SplashBuilder {
    text: String,
    mode: ModeId,
}

impl Default for SplashBuilder {
    fn default() -> Self {
        Self { text: "Keydo".to_string(), mode: ModeId::new(SPLASH_MODE_ID) }
    }
}

impl SplashBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    pub fn with_mode(mut self, mode: ModeId) -> Self {
        self.mode = mode;
        self
    }

    pub fn build_entry(&self) -> FocusEntry {
        let widget = SplashWidget::new(self.text.clone());
        FocusEntry::new(Box::new(widget), self.mode)
    }
}
