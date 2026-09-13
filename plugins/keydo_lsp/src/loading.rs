//! A small floating panel that says a language server is still getting ready.
//!
//! It reads the same server states the statusline does, and shows only the servers that are
//! not ready yet — so it is empty, and therefore invisible, the moment they all are. The
//! spinner animates on a tick the widget schedules for itself and stops scheduling once
//! nothing is loading.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::BorderType;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::ViewContext;

use crate::status::State;
use crate::status::shared as status;

const WIDTH: u16 = 38;
/// The floating area is the whole window, statusline included, so leave the bottom row alone.
const BOTTOM_MARGIN: u16 = 1;
const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const TICK: Duration = Duration::from_millis(110);

/// Advances the spinner. Carries nothing: what is drawn comes from the shared server states.
pub struct LoadingTick;

impl KeydoEvent for LoadingTick {
    type Payload = ();
}

/// One line of the panel.
struct Row {
    name: String,
    detail: Option<String>,
}

pub struct LoadingWidget {
    frame: usize,
    /// Whether a ticker thread is already running for this widget. One is enough, and one is
    /// all there should ever be: two would animate at twice the rate and redraw twice as often.
    ticking: Arc<AtomicBool>,
}

impl LoadingWidget {
    pub fn new() -> Self {
        Self { frame: 0, ticking: Arc::new(AtomicBool::new(false)) }
    }

    /// The servers still getting ready, in the order the statusline lists them.
    fn rows() -> Vec<Row> {
        status()
            .worst_by_name()
            .into_iter()
            .filter(|(_, state)| state.is_loading())
            .map(|(name, state)| Row { name, detail: detail(&state) })
            .collect()
    }

    pub fn on_status_changed(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        self.start_ticking(ctx);
        Ok(())
    }

    pub fn on_tick(&mut self, _payload: &(), _ctx: &mut dyn ExecutionContext) -> PluginResult {
        self.frame = self.frame.wrapping_add(1);
        Ok(())
    }

    /// Runs the spinner while something is loading, and not a frame longer.
    ///
    /// A tick is what makes the main loop redraw, so one that kept arriving after the servers
    /// settled would have the editor redrawing an idle screen ten times a second forever.
    fn start_ticking(&mut self, ctx: &mut dyn ExecutionContext) {
        if Self::rows().is_empty() {
            return;
        }
        if self.ticking.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err()
        {
            return;
        }
        let ticking = Arc::clone(&self.ticking);
        let dispatch = ctx.dispatch().clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(TICK);
                if Self::rows().is_empty() {
                    // Give the flag up before the last look, so a server that starts loading
                    // in the gap either finds it clear and starts its own ticker or is caught
                    // by this one below. Clearing it afterwards could lose both.
                    ticking.store(false, Ordering::Release);
                    if Self::rows().is_empty() {
                        return;
                    }
                    if ticking
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        return;
                    }
                }
                dispatch.dispatch_event::<LoadingTick>(());
            }
        });
    }
}

impl Default for LoadingWidget {
    fn default() -> Self {
        Self::new()
    }
}

/// What a loading server is doing, when it says.
fn detail(state: &State) -> Option<String> {
    match state {
        State::Loading { activity: Some(activity) } => Some(match activity.percentage {
            Some(percentage) => format!("{} {percentage}%", activity.title),
            None => activity.title.clone(),
        }),
        _ => None,
    }
}

impl Renderable for LoadingWidget {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let rows = Self::rows();
        if rows.is_empty() || area.height == 0 {
            return;
        }

        let theme = ctx.runtime().theme();
        let spinner_style = theme.get("ui.notification.info");
        let text_style = theme.get("ui.notification.text");
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(spinner_style);
        let inner = block.inner(area);
        block.render(area, buf);

        let spinner = FRAMES[self.frame % FRAMES.len()];
        let lines: Vec<Line> = rows
            .into_iter()
            .map(|row| {
                let mut spans =
                    vec![Span::styled(format!("{spinner} "), spinner_style), Span::raw(row.name)];
                if let Some(detail) = row.detail {
                    spans.push(Span::raw(format!("  {detail}")));
                }
                Line::from(spans)
            })
            .collect();
        Paragraph::new(lines).style(text_style).render(inner, buf);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Floatable for LoadingWidget {
    /// Bottom right, sized to whatever is loading. Zero height when nothing is, which is how
    /// the panel goes away.
    fn floating_area(&self, full: Rect) -> Rect {
        let rows = Self::rows().len() as u16;
        if rows == 0 {
            return Rect { x: full.x, y: full.y, width: 0, height: 0 };
        }
        let width = full.width.min(WIDTH);
        let height = rows.saturating_add(2).min(full.height.saturating_sub(BOTTOM_MARGIN));
        let x = full.x + full.width.saturating_sub(width);
        let y = full.y + full.height.saturating_sub(height + BOTTOM_MARGIN);
        Rect { x, y, width, height }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::status::Activity;
    use crate::status::ServerKey;

    fn key(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/work") }
    }

    fn full() -> Rect {
        Rect { x: 0, y: 0, width: 120, height: 40 }
    }

    /// The panel is only there while something is loading; a ready server leaves nothing.
    #[test]
    fn a_ready_server_gives_the_panel_no_area() {
        status().remove(&key("rust-analyzer"));
        status().set(key("rust-analyzer"), State::Ready);

        let area = LoadingWidget::new().floating_area(full());

        assert_eq!(area.height, 0);
        assert_eq!(area.width, 0);
        status().remove(&key("rust-analyzer"));
    }

    #[test]
    fn a_loading_server_sits_above_the_status_line_on_the_right() {
        status().set(key("rust-analyzer"), State::Loading { activity: None });

        let area = LoadingWidget::new().floating_area(full());

        assert_eq!(area.height, 3, "one row, plus a border top and bottom");
        assert_eq!(area.y + area.height, full().height - BOTTOM_MARGIN, "clear of the status line");
        assert_eq!(area.x + area.width, full().width, "flush right");
        status().remove(&key("rust-analyzer"));
    }

    #[test]
    fn what_the_server_is_doing_is_shown_when_it_says() {
        assert_eq!(detail(&State::Loading { activity: None }), None);
        assert_eq!(
            detail(&State::Loading {
                activity: Some(Activity { title: "Indexing".into(), percentage: Some(42) })
            })
            .as_deref(),
            Some("Indexing 42%")
        );
        assert_eq!(
            detail(&State::Loading {
                activity: Some(Activity { title: "Fetching".into(), percentage: None })
            })
            .as_deref(),
            Some("Fetching")
        );
    }
}
