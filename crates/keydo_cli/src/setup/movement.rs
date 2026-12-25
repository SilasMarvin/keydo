use std::borrow::Cow;

use clap::ValueEnum;

/// How a new editor moves and edits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum Movement {
    #[default]
    Helix,
    Vim,
    Simple,
    None,
}

pub(super) const STARTER_CARGO_TOML: &str = include_str!("../../starter/Cargo.toml.in");

/// The starter's dependencies that only some movements use.
const MOVEMENT_DEPENDENCIES: [&str; 5] = [
    "keydo_flash",
    "keydo_helix_movement",
    "keydo_simple_movement",
    "keydo_types",
    "keydo_vim_movement",
];

impl Movement {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Helix => "Helix",
            Self::Vim => "Vim",
            Self::Simple => "Simple",
            Self::None => "None",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Helix => "Select, then act",
            Self::Vim => "Like Neovim",
            Self::Simple => "Arrows, Shift to select, Ctrl+c to copy",
            Self::None => "Build your own in src/movement.rs",
        }
    }

    /// The movement `answer` picks from the menu, by number or name. Empty picks the default.
    pub(super) fn from_answer(answer: &str) -> Option<Self> {
        if answer.is_empty() {
            return Some(Self::default());
        }
        if let Ok(number) = answer.parse::<usize>() {
            return Self::value_variants().get(number.checked_sub(1)?).copied();
        }
        Self::from_str(answer, true).ok()
    }

    /// The files of an editor with this movement, relative to its directory.
    pub(super) fn files(self) -> Vec<(&'static str, Cow<'static, str>)> {
        let mut files = vec![
            ("Cargo.toml", Cow::Owned(self.manifest())),
            ("README.md", Cow::Borrowed(include_str!("../../starter/README.md"))),
            ("AGENTS.md", Cow::Borrowed(include_str!("../../starter/AGENTS.md"))),
            ("src/main.rs", Cow::Borrowed(self.main())),
            ("src/status_line.rs", Cow::Borrowed(include_str!("../../starter/src/status_line.rs"))),
        ];
        if self == Self::None {
            let movement = include_str!("../../starter/src/movement.rs");
            files.push(("src/movement.rs", Cow::Borrowed(movement)));
        }
        files
    }

    fn main(self) -> &'static str {
        match self {
            Self::Helix => include_str!("../../starter/src/main/helix.rs"),
            Self::Vim => include_str!("../../starter/src/main/vim.rs"),
            Self::Simple => include_str!("../../starter/src/main/simple.rs"),
            Self::None => include_str!("../../starter/src/main/none.rs"),
        }
    }

    fn dependencies(self) -> &'static [&'static str] {
        match self {
            Self::Helix => &["keydo_flash", "keydo_helix_movement"],
            Self::Vim => &["keydo_vim_movement"],
            Self::Simple => &["keydo_simple_movement"],
            Self::None => &["keydo_types"],
        }
    }

    /// The starter's manifest without the dependencies of other movements.
    fn manifest(self) -> String {
        STARTER_CARGO_TOML
            .split_inclusive('\n')
            .filter(|line| {
                let name = line.split_once(" =").map_or("", |(name, _)| name);
                !MOVEMENT_DEPENDENCIES.contains(&name) || self.dependencies().contains(&name)
            })
            .collect()
    }
}
