//! Text yanked inside keydo, held in memory and never handed to the system.

use keydo_core::line_ending::get_line_ending_of_str;

/// What the last in-editor yank captured: one value per selection range.
#[derive(Debug, Default)]
pub struct YankRegister {
    values: Vec<String>,
    linewise: bool,
}

impl YankRegister {
    /// Replace the register's contents with one value per selection range.
    pub fn set(&mut self, values: Vec<String>) {
        // Whole lines paste above or below rather than inline, and a yank is only whole lines
        // when every range ran to a line break.
        self.linewise = !values.is_empty()
            && values.iter().all(|value| get_line_ending_of_str(value).is_some());
        self.values = values;
    }

    /// The yanked text, one entry per range the yank covered.
    pub fn values(&self) -> &[String] {
        &self.values
    }

    /// Whether the yank covered whole lines.
    pub fn is_linewise(&self) -> bool {
        self.linewise
    }
}

#[cfg(test)]
mod tests;
