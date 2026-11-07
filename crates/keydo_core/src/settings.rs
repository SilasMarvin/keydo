//! The parts of [`GlobalConfig`] that can change while keydo runs, for the rest of the session.
//! [`crate::dispatch::DispatchBus::configure`] changes one between handlers.

use std::fmt;

use snafu::OptionExt;
use snafu::Snafu;

use crate::config::GlobalConfig;
use crate::event::KeydoEvent;

/// A part of [`GlobalConfig`] that can change while keydo runs, named by its path in the config.
pub struct Setting {
    name: &'static str,
    description: &'static str,
    access: Access,
}

enum Access {
    Flag { get: fn(&GlobalConfig) -> bool, set: fn(&mut GlobalConfig, bool) },
    Number { get: fn(&GlobalConfig) -> u16, set: fn(&mut GlobalConfig, u16) },
    Text { get: fn(&GlobalConfig) -> String, set: fn(&mut GlobalConfig, String) },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingValue {
    Flag(bool),
    Number(u16),
    Text(String),
}

impl fmt::Display for SettingValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flag(flag) => flag.fmt(f),
            Self::Number(number) => number.fmt(f),
            Self::Text(text) => text.fmt(f),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingEdit {
    Set(SettingValue),
    /// Flips a flag; resolved when the change is applied, so two queued toggles cancel out.
    Toggle,
}

#[derive(Debug, Snafu)]
pub enum SettingError {
    #[snafu(display("No setting is named `{name}`"))]
    Unknown { name: String },

    #[snafu(display("`{setting}` takes {expected}, and `{input}` is not that"))]
    Unparsable { setting: &'static str, expected: &'static str, input: String },

    #[snafu(display("`{setting}` takes {expected}, and was given {value:?}"))]
    Mismatched { setting: &'static str, expected: &'static str, value: SettingValue },

    #[snafu(display("`{setting}` is not on or off, so it cannot be toggled"))]
    Untoggleable { setting: &'static str },
}

impl Setting {
    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn description(&self) -> &'static str {
        self.description
    }

    /// Whether the setting is on or off, and so can be toggled.
    pub fn is_flag(&self) -> bool {
        matches!(self.access, Access::Flag { .. })
    }

    pub fn value(&self, config: &GlobalConfig) -> SettingValue {
        match &self.access {
            Access::Flag { get, .. } => SettingValue::Flag(get(config)),
            Access::Number { get, .. } => SettingValue::Number(get(config)),
            Access::Text { get, .. } => SettingValue::Text(get(config)),
        }
    }

    /// Reads `input` as a value of this setting, as a user would type it.
    pub fn parse(&self, input: &str) -> Result<SettingValue, SettingError> {
        let unparsable = || UnparsableSnafu {
            setting: self.name,
            expected: self.expected(),
            input: input.to_string(),
        };
        match self.access {
            Access::Flag { .. } => match input {
                "true" | "on" => Ok(SettingValue::Flag(true)),
                "false" | "off" => Ok(SettingValue::Flag(false)),
                _ => unparsable().fail(),
            },
            Access::Number { .. } => match input.parse() {
                Ok(number) => Ok(SettingValue::Number(number)),
                Err(_) => unparsable().fail(),
            },
            Access::Text { .. } => Ok(SettingValue::Text(input.to_string())),
        }
    }

    /// Applies `edit` to `config`, returning whether that changed it.
    pub fn apply(
        &self,
        edit: &SettingEdit,
        config: &mut GlobalConfig,
    ) -> Result<bool, SettingError> {
        let before = self.value(config);
        match (&self.access, edit) {
            (Access::Flag { get, set }, SettingEdit::Toggle) => set(config, !get(config)),
            (_, SettingEdit::Toggle) => return UntoggleableSnafu { setting: self.name }.fail(),
            (Access::Flag { set, .. }, SettingEdit::Set(SettingValue::Flag(flag))) => {
                set(config, *flag)
            }
            (Access::Number { set, .. }, SettingEdit::Set(SettingValue::Number(number))) => {
                set(config, *number)
            }
            (Access::Text { set, .. }, SettingEdit::Set(SettingValue::Text(text))) => {
                set(config, text.clone())
            }
            (_, SettingEdit::Set(value)) => {
                return MismatchedSnafu {
                    setting: self.name,
                    expected: self.expected(),
                    value: value.clone(),
                }
                .fail();
            }
        }
        Ok(self.value(config) != before)
    }

    fn expected(&self) -> &'static str {
        match self.access {
            Access::Flag { .. } => "true or false",
            Access::Number { .. } => "a whole number from 0 to 65535",
            Access::Text { .. } => "text",
        }
    }
}

impl fmt::Debug for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Setting").field(&self.name).finish()
    }
}

impl PartialEq for Setting {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for Setting {}

/// A setting changed; the config every handler and frame reads already has the new value.
pub struct SettingChanged;

impl KeydoEvent for SettingChanged {
    type Payload = &'static Setting;
}

macro_rules! setting {
    (Text, $($field:ident).+, $description:literal) => {
        Setting {
            name: stringify!($($field).+),
            description: $description,
            access: Access::Text {
                get: |config| config.$($field).+.clone(),
                set: |config, value| config.$($field).+ = value,
            },
        }
    };
    ($kind:ident, $($field:ident).+, $description:literal) => {
        Setting {
            name: stringify!($($field).+),
            description: $description,
            access: Access::$kind {
                get: |config| config.$($field).+,
                set: |config, value| config.$($field).+ = value,
            },
        }
    };
}

pub static THEME: Setting = setting!(Text, theme.name, "The theme every window is drawn in.");

pub static SOFT_WRAP: Setting =
    setting!(Flag, editor.soft_wrap.enable, "Wrap lines too long for the view onto the next row.");

pub static SOFT_WRAP_AT_TEXT_WIDTH: Setting = setting!(
    Flag,
    editor.soft_wrap.wrap_at_text_width,
    "Wrap at `editor.text_width` when the view is wider than it."
);

pub static SOFT_WRAP_MAX_WRAP: Setting = setting!(
    Number,
    editor.soft_wrap.max_wrap,
    "The most space left at the end of a row before a word is split across rows."
);

pub static SOFT_WRAP_MAX_INDENT_RETAIN: Setting = setting!(
    Number,
    editor.soft_wrap.max_indent_retain,
    "The most indentation a wrapped row carries over from its line."
);

pub static SOFT_WRAP_INDICATOR: Setting =
    setting!(Text, editor.soft_wrap.wrap_indicator, "Drawn at the start of each wrapped row.");

pub static TEXT_WIDTH: Setting =
    setting!(Number, editor.text_width, "The preferred line width for wrapping and formatting.");

pub static SCROLLOFF: Setting =
    setting!(Number, editor.scrolloff, "The rows kept visible above and below the cursor.");

pub static INDENT_GUIDES: Setting =
    setting!(Flag, editor.indent_guides.render, "Draw a guide at each level of indentation.");

static ALL: [&Setting; 9] = [
    &THEME,
    &SOFT_WRAP,
    &SOFT_WRAP_AT_TEXT_WIDTH,
    &SOFT_WRAP_MAX_WRAP,
    &SOFT_WRAP_MAX_INDENT_RETAIN,
    &SOFT_WRAP_INDICATOR,
    &TEXT_WIDTH,
    &SCROLLOFF,
    &INDENT_GUIDES,
];

pub fn all() -> &'static [&'static Setting] {
    &ALL
}

pub fn find(name: &str) -> Result<&'static Setting, SettingError> {
    ALL.iter().copied().find(|setting| setting.name == name).context(UnknownSnafu { name })
}

#[cfg(test)]
mod tests;
