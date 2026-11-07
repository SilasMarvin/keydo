//! A picker over the themes, in the top right of the window, that draws the session in each one
//! as it is selected, keeping the one picked and going back to the one it opened with otherwise.

mod trial;

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::LayerId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::theme;
use keydo_core::tui::popup::PROMPT_Z;
use keydo_core::tui::widget::FloatSpace;
use keydo_core::tui::widget::WidgetId;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;

use crate::trial::ThemeTrial;

pub type ThemePicker = PickerWidget<NucleoMatcher<ThemeItem>, ThemeItem, ThemeTrial>;

const WIDTH: u16 = 36;
/// The most rows the picker takes, frame included; a longer list scrolls.
const MAX_HEIGHT: u16 = 15;

pub struct ThemePickerMode;

register_mode! {
    ThemePickerMode {
        const ID: &'static str = "keydo_theme_picker.theme_picker";
        const TITLE: &'static str = "Theme Picker";
        const DESCRIPTION: &'static str = "Theme picker modal context.";
        type Widget = ThemePicker;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeItem {
    pub name: String,
    /// Whether the session was drawn in this theme when the picker opened.
    pub current: bool,
}

impl PickerItem for ThemeItem {
    fn filter_text(&self) -> String {
        self.name.clone()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(if self.current { "•" } else { "" }).cell(&self.name)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) fn items(names: Vec<String>, current: &str) -> Vec<ThemeItem> {
    names.into_iter().map(|name| ThemeItem { current: name == current, name }).collect()
}

/// Where the picker goes: the top right of the window, as tall as its matches.
pub(crate) fn place(space: &FloatSpace<'_>, rows: u16) -> Rect {
    space.top_right(Size { width: WIDTH, height: rows.min(MAX_HEIGHT) })
}

#[derive(Default)]
pub struct ThemePickerPlugin {
    /// Whether a theme picker is open, so a second one cannot restore the first one's preview.
    open: Arc<AtomicBool>,
}

impl ThemePickerPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// Floats the theme list in the top right of the current window.
    pub fn open(&mut self, _payload: &(), ctx: &mut dyn ExecutionContext) -> PluginActionResult {
        if self.open.swap(true, Ordering::AcqRel) {
            let notice = Notification::info("A theme picker is already open");
            ctx.dispatch().dispatch_event::<UserNotification>(notice);
            return Ok(PluginActionOutcome::Done);
        }
        let current = ctx.config().theme.name.clone();
        let trial =
            ThemeTrial::new(ctx.dispatch().clone(), current.clone(), Arc::clone(&self.open));
        let config = PickerConfig {
            title: "Themes".into(),
            placeholder: "Filter themes…".into(),
            columns: vec![
                ColumnSpec::new("", Constraint::Length(2)),
                ColumnSpec::new("Theme", Constraint::Fill(1)),
            ],
            preview: None,
            debounce_ms: 0,
            recreate_injector_on_query_change: false,
        };

        let (mut widget, _injector) =
            ThemePicker::with_state(config, None, None, ctx.dispatch().clone(), trial);
        widget.replace_items(items(theme::names(), &current), |item| item.name.clone());
        widget.select(|item| item.current);
        widget.set_placement(Box::new(place));

        let Some(mut window) = ctx.current_window() else { return Ok(PluginActionOutcome::Done) };
        let handle = window.add_floating_focus::<ThemePickerMode>(widget, PROMPT_Z);
        window.set_focus(handle)?;
        window.on::<PickerRefresh>().target_focus(handle).call(ThemePicker::on_refresh);
        Ok(PluginActionOutcome::Done)
    }
}

/// Keeps the session in the selected theme, and closes the picker.
fn pick(
    picker: &mut ThemePicker,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<ThemePicker> {
    if let Some(item) = picker.selected_item() {
        picker.state_mut().keep(&item.name);
    }
    picker.close();
    if let Some(mut window) = ctx.current_window() {
        window.remove_widget(widget_id);
    }
    Ok(WidgetActionOutcome::Done)
}

impl Plugin for ThemePickerPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        let layer =
            registrar.keymaps_mut().push_layer(LayerId::new("keydo_theme_picker.defaults"), 10);
        layer.bind::<ThemePickerMode>().action::<PickTheme>().keys("Enter");
        layer.bind::<ThemePickerMode>().action::<NextThemePickerMatch>().keys("Down");
        layer.bind::<ThemePickerMode>().action::<PrevThemePickerMatch>().keys("Up");
        layer.bind::<ThemePickerMode>().action::<CancelThemePicker>().keys("Esc");
        Ok(())
    }
}

pub struct OpenThemePicker;

impl KeydoAction for OpenThemePicker {
    const ID: &'static str = "keydo_theme_picker.open";
    const TITLE: &'static str = "Open Theme Picker";
    const DESCRIPTION: &'static str =
        "Pick a theme for the session, seeing each as it is selected.";
    const CATEGORY: &'static str = "Theme Picker";
    type Params = ();
    type Target = PluginTarget<ThemePickerPlugin>;
}

register_action!(OpenThemePicker, ThemePickerPlugin::open);

pub struct PickTheme;

impl KeydoAction for PickTheme {
    const ID: &'static str = "keydo_theme_picker.pick";
    const TITLE: &'static str = "Pick Theme";
    const DESCRIPTION: &'static str = "Keep the selected theme for the session.";
    const CATEGORY: &'static str = "Theme Picker";
    type Params = ();
    type Target = WidgetTarget<ThemePicker>;
}

register_widget_action_in!(PickTheme, ThemePickerMode, pick);

pub struct NextThemePickerMatch;

impl KeydoAction for NextThemePickerMatch {
    const ID: &'static str = "keydo_theme_picker.next_match";
    const TITLE: &'static str = "Next Theme Picker Match";
    const DESCRIPTION: &'static str = "Move selection to the next theme.";
    const CATEGORY: &'static str = "Theme Picker";
    type Params = ();
    type Target = WidgetTarget<ThemePicker>;
}

register_widget_action_in!(NextThemePickerMatch, ThemePickerMode, ThemePicker::select_next);

pub struct PrevThemePickerMatch;

impl KeydoAction for PrevThemePickerMatch {
    const ID: &'static str = "keydo_theme_picker.prev_match";
    const TITLE: &'static str = "Previous Theme Picker Match";
    const DESCRIPTION: &'static str = "Move selection to the previous theme.";
    const CATEGORY: &'static str = "Theme Picker";
    type Params = ();
    type Target = WidgetTarget<ThemePicker>;
}

register_widget_action_in!(PrevThemePickerMatch, ThemePickerMode, ThemePicker::select_prev);

pub struct CancelThemePicker;

impl KeydoAction for CancelThemePicker {
    const ID: &'static str = "keydo_theme_picker.cancel";
    const TITLE: &'static str = "Cancel Theme Picker";
    const DESCRIPTION: &'static str =
        "Close the theme picker and go back to the theme it opened with.";
    const CATEGORY: &'static str = "Theme Picker";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ThemePicker>;
}

register_widget_action_in!(CancelThemePicker, ThemePickerMode, ThemePicker::cancel);

#[cfg(test)]
mod tests;
