use std::collections::VecDeque;
use std::time::Duration;
use std::time::Instant;

use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::Timer;
use keydo_core::event::KeydoEvent;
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

/// A toast's time is up: the widgets drop the ones that are due.
struct ToastExpired;

impl KeydoEvent for ToastExpired {
    type Payload = ();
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
        ctx: &mut dyn ExecutionContext,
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
        self.arm_expiry(ctx);
        Ok(())
    }

    fn on_expired(&mut self, _: &(), ctx: &mut dyn ExecutionContext) -> PluginResult {
        self.prune_expired();
        self.arm_expiry(ctx);
        Ok(())
    }

    fn prune_expired(&mut self) {
        let now = Instant::now();
        self.notifications.retain(|entry| entry.expires_at > now);
    }

    /// Says so when the soonest toast is due, so it is dropped and the screen drawn without it.
    fn arm_expiry(&mut self, ctx: &mut dyn ExecutionContext) {
        let soonest = self.notifications.iter().map(|entry| entry.expires_at).min();
        self.expiry = soonest.map(|due| {
            let delay = due.saturating_duration_since(Instant::now());
            ctx.dispatch().dispatch_event_after::<ToastExpired>(delay, ())
        });
    }
}

impl Renderable for ToastWidget {
    fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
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
    fn place(
        &self,
        space: FloatSpace<'_>,
        _ctx: &ViewContext,
        _: CurrentWidgetContext,
    ) -> Option<Rect> {
        let full = space.full;
        let width = full.width.min(TOAST_WIDTH);
        let height = self.heights(width, full.height).iter().sum();
        let x = full.x + full.width.saturating_sub(width);
        Some(Rect { x, y: full.y, width, height })
    }
}

impl ToastWidget {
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
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<WindowOpened>().call(Self::on_window_opened);
        Ok(())
    }
}

impl NotificationToastPlugin {
    fn on_window_opened(
        &mut self,
        window_id: &WindowId,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let max_visible = self.max_visible;
        let widget = ToastWidget::new(self.duration, max_visible);
        let Some(mut window) = ctx.window(*window_id) else { return Ok(()) };
        let handle = window.add_floating_render_only(widget, NOTIFICATION_Z);
        window.on::<UserNotification>().target_render(handle).call(ToastWidget::on_notification);
        window.on::<ToastExpired>().target_render(handle).call(ToastWidget::on_expired);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Arc;

    use keydo_core::buffer::core::Buffer as TextBuffer;
    use keydo_core::config::EditorConfig;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::NoopDispatchSink;
    use keydo_core::test::runtime::Stage;
    use keydo_core::tui::widget::CurrentWidget;
    use keydo_core::tui::widget::WidgetInfo;

    use super::*;

    fn stage() -> Stage {
        let buffer = TextBuffer::builder().scratch("toasts").build().expect("buffer");
        Stage::new(runtime::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink))
    }

    /// The toasts as the window holds them.
    fn current() -> CurrentWidgetContext {
        let info = WidgetInfo::new(0, TypeId::of::<ToastWidget>());
        CurrentWidgetContext::new(CurrentWidget::RenderOnly(info))
    }

    fn is_up(stage: &mut Stage, toasts: &ToastWidget) -> bool {
        let full = stage.window().full();
        let placed = stage.view(|ctx| toasts.place(FloatSpace::bare(full), ctx, current()));
        placed.is_some_and(|area| !area.is_empty())
    }

    #[test]
    fn a_toast_is_up_until_it_is_told_its_time_has_passed() {
        let mut stage = stage();
        let mut toasts = ToastWidget::new(Duration::ZERO, 3);
        let saved = Notification::info("saved");

        stage.handle(|ctx| toasts.on_notification(&saved, ctx)).expect("it takes the toast");
        assert!(is_up(&mut stage, &toasts), "its time has passed, and placing it reads no clock");

        stage.handle(|ctx| toasts.on_expired(&(), ctx)).expect("it hears its time is up");
        assert!(!is_up(&mut stage, &toasts));
    }

    /// A stage whose window shows toasts that are up for `duration`, as the plugin mounts them.
    fn toasting(duration: Duration) -> Stage {
        let mut stage = stage();
        let window = stage.window().id;
        let mut plugin = NotificationToastPlugin::new(duration, 3);
        stage.handle(|ctx| plugin.on_window_opened(&window, ctx)).expect("the toasts mount");
        stage
    }

    fn shows(stage: &mut Stage, text: &str) -> bool {
        stage.draw().iter().any(|row| row.contains(text))
    }

    #[test]
    fn a_toast_is_taken_down_once_its_timer_fires() {
        let mut stage = toasting(Duration::ZERO);
        stage.tell::<UserNotification>(Notification::info("saved"));
        assert!(shows(&mut stage, "saved"));

        assert_eq!(stage.fire_timers(), 1, "one timer, for the soonest toast");

        assert!(!shows(&mut stage, "saved"));
    }

    #[test]
    fn a_toast_told_early_that_its_time_is_up_stays_up_and_waits_again() {
        let mut stage = toasting(Duration::from_secs(60));
        stage.tell::<UserNotification>(Notification::info("saved"));

        assert_eq!(stage.fire_timers(), 1);

        assert!(shows(&mut stage, "saved"), "its time has not passed");
        assert_eq!(stage.fire_timers(), 1, "so it waits for it again");
    }

    #[test]
    fn once_every_toast_is_down_nothing_is_waited_for() {
        let mut stage = toasting(Duration::ZERO);
        stage.tell::<UserNotification>(Notification::info("saved"));

        stage.fire_timers();

        assert_eq!(stage.fire_timers(), 0, "the last toast down leaves no timer");
    }

    #[test]
    fn it_is_as_tall_as_the_toasts_there_is_room_for_and_draws_those() {
        let mut stage = stage();
        let mut toasts = ToastWidget::new(Duration::from_secs(60), 3);
        for message in ["one", "two", "three", "four"] {
            let toast = Notification::info(message);
            stage.handle(|ctx| toasts.on_notification(&toast, ctx)).expect("it takes the toast");
        }

        let full = stage.window().full();
        let placed =
            stage.view(|ctx| toasts.place(FloatSpace::bare(full), ctx, current())).expect("shown");

        assert_eq!(placed.height, 9, "the three newest, a line and its border each");
        let drawn = toasts.heights(placed.width, placed.height);
        assert_eq!(drawn, [3, 3, 3], "a draw in that area works out the same three");
    }
}
