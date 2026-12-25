//! A picker over the themes, in the top right of the window, that draws the session in each one
//! as it is selected, keeping the one picked and going back to the one it opened with otherwise.

mod trial;

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::mode::Mode;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::layout::Size;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::theme::Theme;
use keydo_core::tui::popup;
use keydo_core::tui::popup::PROMPT_Z;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;

use crate::trial::ThemeTrial;

pub type ThemePicker = PickerWidget<NucleoMatcher<ThemeItem>, ThemeItem, ThemeTrial>;

const WIDTH: u16 = 36;
/// The most rows the picker takes, frame included; a longer list scrolls.
const MAX_HEIGHT: u16 = 15;

pub struct ThemePickerMode;

impl Mode for ThemePickerMode {
    const ID: &'static str = "keydo_theme_picker.theme_picker";
    const TITLE: &'static str = "Theme Picker";
    const DESCRIPTION: &'static str = "Theme picker modal context.";
    type Widget = ThemePicker;
}

register_mode!(ThemePickerMode);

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
fn place(ctx: Ctx<'_, InWindow>, rows: u16) -> Rect {
    corner(ctx.main_area(), rows)
}

/// The top right of `main`, `rows` tall up to [`MAX_HEIGHT`].
pub(crate) fn corner(main: Rect, rows: u16) -> Rect {
    popup::top_right(main, Size { width: WIDTH, height: rows.min(MAX_HEIGHT) })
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
    pub fn open(&mut self, _payload: &(), ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
        if self.open.swap(true, Ordering::AcqRel) {
            let notice = Notification::info("A theme picker is already open");
            ctx.dispatch().dispatch_event::<UserNotification>(notice);
            return Ok(());
        }
        let current = ctx.config().theme.name.clone();
        let mut names: Vec<_> = ctx
            .runtime()
            .catalog::<Theme>()
            .into_iter()
            .flat_map(|themes| themes.iter())
            .map(|theme| theme.name().to_owned())
            .collect();
        names.sort();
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
        widget.replace_items(items(names, &current), |item| item.name.clone());
        widget.select(|item| item.current);
        widget.set_placement(Box::new(place));

        widget.open_floating::<ThemePickerMode>(ctx, PROMPT_Z);
        Ok(())
    }
}

/// Keeps the session in the selected theme, and closes the picker.
fn pick(
    picker: &mut ThemePicker,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<ThemePicker>>,
) -> anyhow::Result<WidgetActionOutcome<ThemePicker>> {
    if let Some(item) = picker.selected_item() {
        picker.state_mut().keep(&item.name);
    }
    picker.close();
    ctx.remove();
    Ok(WidgetActionOutcome::done())
}

impl Plugin for ThemePickerPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        let layer = registrar.default_keys();
        layer.bind::<ThemePickerMode>().action::<ApplySelectedTheme>().keys("Enter");
        layer.bind::<ThemePickerMode>().action::<NextThemeItem>().keys("Down");
        layer.bind::<ThemePickerMode>().action::<PrevThemeItem>().keys("Up");
        layer.bind::<ThemePickerMode>().action::<CancelThemePicker>().keys("Esc");
        Ok(())
    }
}

pub struct OpenThemePicker;

impl Action for OpenThemePicker {
    const ID: &'static str = "keydo_theme_picker.open_theme_picker";
    const TITLE: &'static str = "Open Theme Picker";
    const DESCRIPTION: &'static str =
        "Pick a theme for the session, seeing each as it is selected.";
    const CATEGORY: &'static str = "Theme Picker";
    type Params = ();
    type Target = PluginTarget<ThemePickerPlugin>;
}

register_action!(OpenThemePicker, ThemePickerPlugin::open);

pub struct ApplySelectedTheme;

impl Action for ApplySelectedTheme {
    const ID: &'static str = "keydo_theme_picker.apply_selected_theme";
    const TITLE: &'static str = "Apply Selected Theme";
    const DESCRIPTION: &'static str = "Keep the selected theme for the session.";
    const CATEGORY: &'static str = "Theme Picker";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ThemePicker>;
}

register_action!(ApplySelectedTheme, in ThemePickerMode, pick);

pub struct NextThemeItem;

impl Action for NextThemeItem {
    const ID: &'static str = "keydo_theme_picker.next_theme_item";
    const TITLE: &'static str = "Next Theme Item";
    const DESCRIPTION: &'static str = "Move to the next theme in the list.";
    const CATEGORY: &'static str = "Theme Picker";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ThemePicker>;
}

register_action!(NextThemeItem, in ThemePickerMode, ThemePicker::select_next);

pub struct PrevThemeItem;

impl Action for PrevThemeItem {
    const ID: &'static str = "keydo_theme_picker.prev_theme_item";
    const TITLE: &'static str = "Previous Theme Item";
    const DESCRIPTION: &'static str = "Move to the previous theme in the list.";
    const CATEGORY: &'static str = "Theme Picker";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ThemePicker>;
}

register_action!(PrevThemeItem, in ThemePickerMode, ThemePicker::select_prev);

pub struct CancelThemePicker;

impl Action for CancelThemePicker {
    const ID: &'static str = "keydo_theme_picker.cancel_theme_picker";
    const TITLE: &'static str = "Cancel Theme Picker";
    const DESCRIPTION: &'static str =
        "Close the theme picker and go back to the theme it opened with.";
    const CATEGORY: &'static str = "Theme Picker";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ThemePicker>;
}

register_action!(CancelThemePicker, in ThemePickerMode, ThemePicker::cancel);

#[cfg(test)]
mod tests;
