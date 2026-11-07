use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

use keydo_core::notification::Notification;
use keydo_core::notification::NotificationLevel;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Direction;
use keydo_core::plugin::deps::ratatui::layout::Layout;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::BorderType;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::plugin::deps::ratatui::widgets::Wrap;
use keydo_core::tui::popup::NOTIFICATION_Z;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::FloatPlacement;
use keydo_core::tui::widget::FloatSpace;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::ViewContext;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOpened;

const TOAST_WIDTH: u16 = 64;

#[derive(Debug, Clone)]
struct ToastEntry {
    level: NotificationLevel,
    message: String,
    expires_at: Instant,
}

struct ToastWidget {
    notifications: VecDeque<ToastEntry>,
    /// The heights of the newest toasts its placement fit, which it draws.
    shown: Vec<u16>,
    duration: Duration,
    max_visible: usize,
    refresh_generation: Arc<AtomicU64>,
}

impl ToastWidget {
    fn new(duration: Duration, max_visible: usize) -> Self {
        Self {
            notifications: VecDeque::new(),
            shown: Vec::new(),
            duration,
            max_visible,
            refresh_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    fn on_notification(
        &mut self,
        notification: &Notification,
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginResult {
        self.prune_expired();
        let entry = ToastEntry {
            level: notification.level,
            message: notification.message.clone(),
            expires_at: Instant::now() + self.duration,
        };
        self.notifications.push_front(entry);
        while self.notifications.len() > self.max_visible {
            self.notifications.pop_back();
        }
        self.schedule_refresh(ctx);
        Ok(())
    }

    fn prune_expired(&mut self) {
        let now = Instant::now();
        self.notifications.retain(|entry| entry.expires_at > now);
    }

    /// Wakes the screen at each deadline so an expired toast stops being drawn.
    fn schedule_refresh(&mut self, ctx: &mut dyn keydo_core::context::ExecutionContext) {
        let mut deadlines: Vec<Instant> =
            self.notifications.iter().map(|entry| entry.expires_at).collect();
        if deadlines.is_empty() {
            return;
        }
        deadlines.sort_unstable();

        // Supersedes any timer already running.
        let generation = self.refresh_generation.fetch_add(1, Ordering::Relaxed) + 1;
        let generation_guard = Arc::clone(&self.refresh_generation);
        let dispatch = ctx.dispatch().clone();

        std::thread::spawn(move || {
            for deadline in deadlines {
                let delay = deadline.saturating_duration_since(Instant::now());
                std::thread::sleep(delay);
                if generation_guard.load(Ordering::Relaxed) != generation {
                    return;
                }
                dispatch.redraw();
            }
        });
    }
}

impl Renderable for ToastWidget {
    fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let shown = std::mem::take(&mut self.shown);
        let constraints = shown.iter().copied().map(Constraint::Length);
        let rects =
            Layout::default().direction(Direction::Vertical).constraints(constraints).split(area);

        for (entry, rect) in self.notifications.iter().zip(rects.iter()) {
            let level = entry.level;
            let paragraph = Paragraph::new(entry.message.as_str()).wrap(Wrap { trim: false });
            let title = match level {
                NotificationLevel::Info => "Info",
                NotificationLevel::Warning => "Warning",
                NotificationLevel::Error => "Error",
            };
            let level_style = match level {
                NotificationLevel::Info => ctx.runtime().theme().get("ui.notification.info"),
                NotificationLevel::Warning => ctx.runtime().theme().get("ui.notification.warning"),
                NotificationLevel::Error => ctx.runtime().theme().get("ui.notification.error"),
            };
            let text_style = ctx.runtime().theme().get("ui.notification.text");
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Double)
                .title(title)
                .border_style(level_style)
                .title_style(level_style);
            let inner = block.inner(*rect);
            block.render(*rect, buf);
            paragraph.style(text_style).render(inner, buf);
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Floatable for ToastWidget {
    /// Top right, as tall as the toasts still up that fit.
    fn place(&mut self, space: FloatSpace<'_>, _ctx: &ViewContext) -> FloatPlacement {
        self.prune_expired();
        let full = space.full;
        let width = full.width.min(TOAST_WIDTH);
        let inner_width = width.saturating_sub(2);
        let mut total_height = 0u16;
        self.shown.clear();
        let fitting = if inner_width == 0 { 0 } else { self.max_visible };
        for entry in self.notifications.iter().take(fitting) {
            let paragraph = Paragraph::new(entry.message.as_str()).wrap(Wrap { trim: false });
            let lines = paragraph.line_count(inner_width).max(1);
            let height = (lines as u16).saturating_add(2);
            if total_height.saturating_add(height) > full.height {
                break;
            }
            self.shown.push(height);
            total_height = total_height.saturating_add(height);
        }
        let x = full.x + full.width.saturating_sub(width);
        FloatPlacement::whole(Rect { x, y: full.y, width, height: total_height })
    }
}

pub struct NotificationToastPlugin {
    duration: Duration,
    max_visible: usize,
}

impl NotificationToastPlugin {
    pub fn new(duration: Duration, max_visible: usize) -> Self {
        Self { duration, max_visible: max_visible.max(1) }
    }
}

impl Default for NotificationToastPlugin {
    fn default() -> Self {
        Self { duration: Duration::from_secs(3), max_visible: 3 }
    }
}

impl Plugin for NotificationToastPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        Ok(())
    }
}

impl NotificationToastPlugin {
    fn on_window_opened(
        &mut self,
        window_id: &WindowId,
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginResult {
        let max_visible = self.max_visible;
        let widget = ToastWidget::new(self.duration, max_visible);
        let Some(mut window) = ctx.window(*window_id) else { return Ok(()) };
        let handle = window.add_floating_render_only(widget, NOTIFICATION_Z);
        window.on::<UserNotification>().target_render(handle).call(ToastWidget::on_notification);

        Ok(())
    }
}
