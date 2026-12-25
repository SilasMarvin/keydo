//! What a recording is made of.

use std::fmt;
use std::sync::Arc;

use crate::Tendril;
use crate::config::EditorConfig;
use crate::runtime::GlobalRuntime;
use crate::selection::Selection;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::movement::EditorView;
use crate::tui::widget::editor::movement::PreparedEdit;

type Change = dyn Fn(&mut Editor, &EditorConfig, &GlobalRuntime) + Send + Sync;

/// What typing does to what is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Over {
    /// It goes in at the cursor.
    Keeps,
    /// It replaces it as over a placeholder, for which deleting does nothing where nothing is
    /// selected.
    Placeholder,
    /// It replaces it, and works at the cursor where nothing is selected.
    Replaces,
}

impl Over {
    /// For a view that is `armed` to replace a placeholder, or not.
    pub(crate) fn of(armed: bool) -> Self {
        if armed { Self::Placeholder } else { Self::Keeps }
    }
}

pub(crate) fn has_selected(selection: &Selection) -> bool {
    selection.iter().any(|range| !range.is_empty())
}

/// A change made again by running it again.
#[derive(Clone)]
pub(crate) struct Rule {
    pub(super) change: Arc<Change>,
    pub(super) effect: Effect,
    /// The user typed it, so that it counts as typing even where it only moves the cursor.
    pub(super) is_typed: bool,
}

/// What is known of a [`Rule`] wherever it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Nothing: it has to run again.
    Varies,
    /// It puts in the same text, if any.
    SameText,
    /// It only deletes to or from the cursor. When that was only typed text, a repeat deletes as
    /// much, so that it takes nothing that was there before.
    Deletes,
}

impl Rule {
    pub(super) fn new(
        change: impl Fn(&mut Editor, &EditorConfig, &GlobalRuntime) + Send + Sync + 'static,
    ) -> Self {
        Self { change: Arc::new(change), effect: Effect::Varies, is_typed: false }
    }

    pub(crate) fn with_effect(self, effect: Effect) -> Self {
        Self { effect, ..self }
    }

    /// Makes the edit `rule` gives for what was typed, with `over` for what is selected.
    pub(crate) fn editing(
        over: Over,
        rule: impl Fn(&EditorView<'_>) -> Option<PreparedEdit> + Send + Sync + 'static,
    ) -> Self {
        let rule = Self::new(
            move |editor: &mut Editor, config: &EditorConfig, runtime: &GlobalRuntime| {
                let edit = {
                    let buffer = editor.document.buffer.read();
                    let selection = editor.document.selection();
                    rule(&EditorView::new(
                        &buffer,
                        selection,
                        config,
                        runtime.languages(),
                        None,
                        over,
                    ))
                };
                if let Some(edit) = edit {
                    editor.apply_prepared_edit(&edit, runtime);
                }
            },
        );
        Self { is_typed: true, ..rule }
    }
}

impl fmt::Debug for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Rule")
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Step {
    /// Text at each cursor, or in place of what is selected.
    Type {
        text: Tendril,
        over_selection: bool,
    },
    Run(Rule),
    Replace(Replacement),
}

/// Text in place of what is around each cursor.
#[derive(Debug, Clone, Default)]
pub(crate) struct Replacement {
    /// How many characters before and after the cursor go.
    pub(super) before: usize,
    pub(super) after: usize,
    /// What is selected goes instead, if anything is.
    pub(super) over_selection: bool,
    pub(super) text: Tendril,
    /// How many characters before the end of the text the cursor is left.
    pub(super) cursor_back: usize,
}
