//! Shows notifications as toasts in the top right of each window, newest first.
//!
//! Add [`NotificationToastPlugin`] with `add_plugin(NotificationToastPlugin::new(duration,
//! max_visible))`, or `NotificationToastPlugin::default()` for three seconds and three toasts.
//! Each `UserNotification` a window receives stays up for `duration`, and one past
//! `max_visible` drops the oldest. The plugin has no actions.

use std::collections::VecDeque;
use std::time::Duration;
use std::time::Instant;

use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::Timer;
use keydo_core::event::Event;
use keydo_core::notification::Notification;
use keydo_core::notification::NotificationLevel;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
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
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::theme::ui;
use keydo_core::tui::popup::NOTIFICATION_Z;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::RenderOnly;
use keydo_core::tui::widget::Renderable;
use keydo_core::window::WindowOpened;

const TOAST_WIDTH: u16 = 64;

#[derive(Debug, Clone)]
struct ToastEntry {
    level: NotificationLevel,
    message: String,
    expires_at: Instant,
}

/// A toast's time is up: the widgets drop the ones that are due.
struct ToastExpired;

impl Event for ToastExpired {
    type Payload = ();
    type Scope = InWindow;
}

struct ToastWidget {
    /// The toasts still up, newest first.
    notifications: VecDeque<ToastEntry>,
    duration: Duration,
    max_visible: usize,
    /// Says so when the soonest toast is due.
    expiry: Option<Timer>,
}

impl ToastWidget {
    fn new(duration: Duration, max_visible: usize) -> Self {
        Self { notifications: VecDeque::new(), duration, max_visible, expiry: None }
    }

    fn on_notification(
        &mut self,
        notification: &Notification,
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<()> {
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
        self.arm_expiry(ctx);
        Ok(())
    }

    fn on_expired(&mut self, _: &(), ctx: &mut CtxMut<'_, Of<Self>>) -> anyhow::Result<()> {
        self.prune_expired();
        self.arm_expiry(ctx);
        Ok(())
    }

    fn prune_expired(&mut self) {
        let now = Instant::now();
        self.notifications.retain(|entry| entry.expires_at > now);
    }

    /// Says so when the soonest toast is due, so it is dropped and the screen drawn without it.
    fn arm_expiry(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
        let soonest = self.notifications.iter().map(|entry| entry.expires_at).min();
        self.expiry = soonest.map(|due| {
            let delay = due.saturating_duration_since(Instant::now());
            ctx.dispatch().dispatch_event_in_after::<ToastExpired>(ctx.window_id(), delay, ())
        });
    }
}

impl Renderable for ToastWidget {
    type Mount = RenderOnly;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let heights = self.heights(area.width, area.height);
        let constraints = heights.iter().copied().map(Constraint::Length);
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
                NotificationLevel::Info => ctx.runtime().theme().get(ui::INFO),
                NotificationLevel::Warning => ctx.runtime().theme().get(ui::WARNING),
                NotificationLevel::Error => ctx.runtime().theme().get(ui::ERROR),
            };
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Double)
                .title(title)
                .border_style(level_style)
                .title_style(level_style.bold());
            let inner = block.inner(*rect);
            block.render(*rect, buf);
            paragraph.render(inner, buf);
        }
    }
}

impl Floatable for ToastWidget {
    /// Top right, as tall as the toasts still up that fit.
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        Some(self.area_in(ctx.window_area()))
    }
}

impl ToastWidget {
    /// Where it goes in a window covering `full`.
    fn area_in(&self, full: Rect) -> Rect {
        let width = full.width.min(TOAST_WIDTH);
        let height = self.heights(width, full.height).iter().sum();
        let x = full.x + full.width.saturating_sub(width);
        Rect { x, y: full.y, width, height }
    }

    /// How tall each of the newest toasts is at `width`, for as many as fit in `room` rows.
    fn heights(&self, width: u16, room: u16) -> Vec<u16> {
        let inner_width = width.saturating_sub(2);
        let mut total_height = 0u16;
        let mut heights = Vec::new();
        let fitting = if inner_width == 0 { 0 } else { self.max_visible };
        for entry in self.notifications.iter().take(fitting) {
            let paragraph = Paragraph::new(entry.message.as_str()).wrap(Wrap { trim: false });
            let lines = paragraph.line_count(inner_width).max(1);
            let height = (lines as u16).saturating_add(2);
            if total_height.saturating_add(height) > room {
                break;
            }
            heights.push(height);
            total_height = total_height.saturating_add(height);
        }
        heights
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
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        Ok(())
    }
}

impl NotificationToastPlugin {
    fn on_window_opened(&mut self, _: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        let max_visible = self.max_visible;
        let widget = ToastWidget::new(self.duration, max_visible);
        let handle = ctx.add_floating_render_only(widget, NOTIFICATION_Z);
        ctx.on::<UserNotification>().target(handle).call(ToastWidget::on_notification);
        ctx.on::<ToastExpired>().target(handle).call(ToastWidget::on_expired);

        Ok(())
    }
}

#[cfg(test)]
mod tests;
