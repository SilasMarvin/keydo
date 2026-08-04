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
mod test {
    use super::*;

    #[test]
    fn a_yank_ending_on_a_line_break_is_linewise() {
        let mut register = YankRegister::default();

        register.set(vec!["one line\n".to_string()]);
        assert!(register.is_linewise());

        register.set(vec!["a fragment".to_string()]);
        assert!(!register.is_linewise());
    }

    #[test]
    fn a_mixed_yank_is_not_linewise() {
        // Pasting a partial line as if it were a whole one would glue it onto its neighbour.
        let mut register = YankRegister::default();
        register.set(vec!["one line\n".to_string(), "a fragment".to_string()]);

        assert!(!register.is_linewise());
    }

    #[test]
    fn an_empty_register_is_not_linewise() {
        assert!(!YankRegister::default().is_linewise());
        assert!(YankRegister::default().values().is_empty());
    }

    #[test]
    fn every_range_is_kept_apart() {
        let mut register = YankRegister::default();
        register.set(vec!["first".to_string(), "second".to_string()]);

        assert_eq!(register.values(), ["first", "second"]);
    }
}
