//! Jumping to a word on screen by typing the two-letter label drawn over it.
//!
//! [`JumpToWord`](actions::JumpToWord) and [`ExtendToWord`](actions::ExtendToWord) label every
//! word the editor is showing and claim the next two keys. The labels are a `Session` the key
//! claim owns, so they are drawn exactly as long as the keys are claimed. The editor's view holds
//! only a weak handle to it, as `Labels`.

pub mod actions;
mod labels;

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::Weak;

use keydo_core::context::Ctx;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::extensions::Extensible;
use keydo_core::mode::ModeId;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::style::Modifier;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::theme::Theme;
use keydo_core::theme::scope;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::Visible;
use keydo_core::tui::widget::document::provider::DocumentView;
use keydo_core::tui::widget::editor::Editor;

use crate::labels::Target;

/// The theme key a label is drawn in.
pub const LABEL_STYLE: &str = scope::UI_VIRTUAL_JUMP_LABEL;

/// Above any other plugin's overlay on the same grapheme.
const LABEL_PRIORITY: i32 = 1000;

/// The labels of one jump, from the action that drew them to the key that ends it.
pub(crate) struct Session {
    /// The buffer's mutation epoch when the words were found.
    epoch: u64,
    targets: Vec<Target>,
    /// The first key of the label, once typed.
    first: OnceLock<char>,
}

impl Session {
    /// Labels the words `editor` shows in `area` in `mode`, and has its view draw them, or `None`
    /// with no word on screen.
    pub(crate) fn begin(
        editor: &mut Editor,
        area: Rect,
        mode: ModeId,
        ctx: Ctx<'_, InWindow>,
    ) -> Option<Arc<Self>> {
        let session = {
            let laid = editor.document().laid(area, Some(mode), ctx);
            let text = laid.text();
            let cursor = editor.document().selection().primary().cursor(text);
            let targets = labels::targets(text, &laid.shown(), cursor);
            if targets.is_empty() {
                return None;
            }
            let epoch = laid.buffer().history().mutation_epoch();
            Arc::new(Self { epoch, targets, first: OnceLock::new() })
        };
        editor.document_mut().extensions_mut().insert(Labels(Arc::downgrade(&session)));
        Some(session)
    }

    /// The targets a label typed from here can still name.
    fn live(&self) -> impl Iterator<Item = &Target> {
        let first = self.first.get().copied();
        self.targets.iter().filter(move |target| first.is_none_or(|key| target.label[0] == key))
    }
}

/// The session whose labels a view draws, held in the view's extensions.
struct Labels(Weak<Session>);

struct LabelProvider;

impl DecorationProvider for LabelProvider {
    fn enabled(&self, _: Ctx<'_, Global>, doc: DocumentView<'_>) -> bool {
        doc.view_ext.contains::<Labels>()
    }

    fn decorate(
        &self,
        ctx: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _: &Visible,
        sink: &mut DecorationSink,
    ) {
        let Some(session) = doc.view_ext.get::<Labels>().and_then(|labels| labels.0.upgrade())
        else {
            return;
        };
        // An edit from elsewhere moved the words out from under the labels.
        if session.epoch != doc.epoch {
            return;
        }
        let style = label_style(ctx.runtime().theme());
        for target in session.live() {
            for (char_idx, key) in target.cells() {
                sink.overlay(char_idx, key.encode_utf8(&mut [0; 4]), style, LABEL_PRIORITY);
            }
        }
    }
}

/// [`LABEL_STYLE`], or bold reversed text in a theme that does not name it.
fn label_style(theme: &Theme) -> Style {
    theme
        .try_get_exact(LABEL_STYLE)
        .unwrap_or_else(|| Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED))
}

pub struct FlashPlugin;

impl Plugin for FlashPlugin {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_decoration(LabelProvider);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
