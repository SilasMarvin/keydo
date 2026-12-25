use serde::Deserialize;
use serde::Serialize;

use super::ActionParams;
use super::ActionParamsHelp;

/// The params of an action for something that is on or off. Without an argument it toggles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Switch {
    On,
    Off,
    #[default]
    Toggle,
}

impl Switch {
    /// Sets or flips `flag`, returning whether that changed it.
    pub fn apply(self, flag: &mut bool) -> bool {
        let next = match self {
            Self::On => true,
            Self::Off => false,
            Self::Toggle => !*flag,
        };
        let changed = *flag != next;
        *flag = next;
        changed
    }
}

impl ActionParams for Switch {
    fn parse(argv: &[String]) -> anyhow::Result<Self> {
        match argv {
            [] => Ok(Self::Toggle),
            [word] => match word.as_str() {
                "on" | "true" => Ok(Self::On),
                "off" | "false" => Ok(Self::Off),
                "toggle" => Ok(Self::Toggle),
                _ => anyhow::bail!("The switch takes on, off or toggle, not `{word}`"),
            },
            _ => anyhow::bail!("The switch takes one word: on, off or toggle"),
        }
    }

    fn help() -> ActionParamsHelp {
        let full = "Usage: [on|off|toggle]\n\n  on, true     Turn it on.\n  off, false   Turn it off.\n  toggle       Flip it (the default).";
        ActionParamsHelp { usage: "[on|off|toggle]".into(), full: Some(full.into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(argv: &[&str]) -> anyhow::Result<Switch> {
        Switch::parse(&argv.iter().map(|word| word.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_switch_reads_on_off_and_toggle_and_toggles_without_a_word() {
        assert_eq!(parse(&["on"]).ok(), Some(Switch::On));
        assert_eq!(parse(&["true"]).ok(), Some(Switch::On));
        assert_eq!(parse(&["off"]).ok(), Some(Switch::Off));
        assert_eq!(parse(&["false"]).ok(), Some(Switch::Off));
        assert_eq!(parse(&["toggle"]).ok(), Some(Switch::Toggle));
        assert_eq!(parse(&[]).ok(), Some(Switch::Toggle));
        assert!(parse(&["yes"]).is_err());
        assert!(parse(&["on", "off"]).is_err());
    }
}
