use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use keydo_core::dispatch::DispatchBus;
use keydo_core::settings::SettingChange;
use keydo_core_actions::settings::SetTheme;
use keydo_picker::PickerState;

use crate::ThemeItem;

/// The session drawn in the selected theme, going back to `original` when dropped unless kept.
pub struct ThemeTrial {
    dispatch: DispatchBus,
    original: String,
    kept: bool,
    /// Whether a theme picker is open; cleared when this trial ends.
    open: Arc<AtomicBool>,
}

impl ThemeTrial {
    pub(crate) fn new(dispatch: DispatchBus, original: String, open: Arc<AtomicBool>) -> Self {
        Self { dispatch, original, kept: false, open }
    }

    fn show(&self, name: &str) {
        self.dispatch.configure(SettingChange::new::<SetTheme>(name));
    }

    /// Keeps the session in `name`, or in the original theme when `name` does not load.
    pub(crate) fn keep(&mut self, name: &str) {
        // The original goes first, so a theme that fails to load leaves the original drawn.
        self.show(&self.original);
        self.show(name);
        self.kept = true;
    }
}

impl PickerState<ThemeItem> for ThemeTrial {
    fn selected(&mut self, item: Option<&ThemeItem>) {
        self.show(item.map_or(self.original.as_str(), |item| item.name.as_str()));
    }
}

impl Drop for ThemeTrial {
    fn drop(&mut self) {
        if !self.kept {
            self.show(&self.original);
        }
        self.open.store(false, Ordering::Release);
    }
}
