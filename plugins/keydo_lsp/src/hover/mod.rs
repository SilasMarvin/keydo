//! What a server says about the symbol under the cursor.

use gen_lsp_types::HoverParams;
use gen_lsp_types::HoverRequest;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::Action;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::attachment::Lifetime;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::event::Event;
use keydo_core::mode::Mode;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::handle::ActiveHandle;
use keydo_types::BufferId;
use serde_json::Value;

use crate::Gathered;
use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::ui::panel::HOVER_Z;
use crate::wire::capabilities::Feature;
use crate::wire::decode;
use crate::wire::markup::hover_text;

/// Every server asked has answered a hover request.
pub(crate) struct HoverResolved;

impl Event for HoverResolved {
    type Payload = ResolvedHover;
    type Scope = InWindow;
}

pub(crate) struct ResolvedHover {
    /// The editor that asked, in the mode it asked in.
    pub anchor: ActiveHandle<Editor>,
    pub buffer_id: BufferId,
    /// Where the cursor was when this was asked.
    pub asked_at: usize,
    /// Each server's prose, `None` where it had nothing to say.
    pub gathered: Gathered<Option<String>>,
}

/// The prose out of a `textDocument/hover` answer, as markdown, kept whole: the panel scrolls.
pub(crate) fn contents_of(result: Value) -> Option<String> {
    let hover: gen_lsp_types::Hover = decode::read(result)?;
    let text = hover_text(&hover.contents);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The first server's prose, in configured order, passing over any that had nothing to say.
pub(crate) fn first_with_content(answers: &[(ServerKey, Option<String>)]) -> Option<&str> {
    answers.iter().find_map(|(_, contents)| contents.as_deref())
}

pub struct Hover;

impl Action for Hover {
    const ID: &'static str = "keydo_lsp.hover";
    const TITLE: &'static str = "Hover";
    const DESCRIPTION: &'static str =
        "Show what the server says about the symbol under the cursor.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(Hover, crate::LspPlugin::hover);

/// The hover panel's own mode, whose bindings lie over the editor's while the panel is up.
pub struct HoverPopup;

impl Mode for HoverPopup {
    const ID: &'static str = "keydo_lsp.hover_popup";
    const TITLE: &'static str = "Hover";
    const DESCRIPTION: &'static str = "Reading what a server says about a symbol.";
    type Widget = panel::HoverPanel;
}

register_mode!(HoverPopup);

pub struct ScrollHoverDown;

impl Action for ScrollHoverDown {
    const ID: &'static str = "keydo_lsp.scroll_hover_down";
    const TITLE: &'static str = "Scroll Hover Down";
    const DESCRIPTION: &'static str = "Scroll the hover panel down half its height.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::HoverPanel>;
}

register_action!(ScrollHoverDown, in HoverPopup, panel::HoverPanel::scroll_down);

pub struct ScrollHoverUp;

impl Action for ScrollHoverUp {
    const ID: &'static str = "keydo_lsp.scroll_hover_up";
    const TITLE: &'static str = "Scroll Hover Up";
    const DESCRIPTION: &'static str = "Scroll the hover panel up half its height.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::HoverPanel>;
}

register_action!(ScrollHoverUp, in HoverPopup, panel::HoverPanel::scroll_up);

/// The panel the answer is shown in.
pub mod panel;

impl LspPlugin {
    /// Asks every attached server that hovers what the symbol under the cursor is.
    pub(crate) fn hover(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        // Even when there turns out to be nothing to ask, the last question's answer is not wanted.
        self.supersede(Feature::Hover, window_id);
        let Some(anchor) = ctx.focused_widget().typed::<Editor>() else {
            return Ok(());
        };
        let Some(editor) = ctx.read(anchor.handle()) else {
            return Ok(());
        };
        let (buffer_id, at) = Self::selected_in(editor);
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            self.say_unwatched(buffer_id, ctx.dispatch());
            return Ok(());
        };
        let params = HoverParams {
            text_document_position_params: tracked.at(at.position),
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let dispatch = ctx.dispatch().clone();
        self.ask_all::<HoverRequest, _>(
            window_id,
            buffer_id,
            params,
            |_, result| contents_of(result),
            move |gathered| {
                dispatch.dispatch_event_in::<HoverResolved>(
                    window_id,
                    ResolvedHover { anchor, buffer_id, asked_at: at.offset, gathered },
                );
            },
        )
    }

    /// Puts the first server's hover answer in the panel of the window that asked. With nothing
    /// to show it stays quiet, unless a server was still starting or failed.
    pub(crate) fn on_hover_resolved(
        &mut self,
        resolved: &ResolvedHover,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let gathered = &resolved.gathered;
        if !self.take_gathered(Feature::Hover, ctx.window_id(), gathered.id) {
            return Ok(());
        }
        gathered.log_failures();
        let Some(contents) = first_with_content(&gathered.answers) else {
            if let Some(notification) = gathered.why_unanswered() {
                ctx.dispatch().dispatch_event::<UserNotification>(notification);
            }
            return Ok(());
        };
        let asked_at = (resolved.buffer_id, resolved.asked_at);
        self.show_hover(resolved.anchor, contents.to_string(), asked_at, ctx);
        Ok(())
    }

    /// Puts `contents` in this window's hover panel, mounting one over `anchor` if none is up.
    pub(crate) fn show_hover(
        &mut self,
        anchor: ActiveHandle<Editor>,
        contents: String,
        asked_at: (BufferId, usize),
        ctx: &mut CtxMut<'_, InWindow>,
    ) {
        let open = ctx.read_all::<panel::HoverPanel>().next().map(|(open, _)| open);
        if let Some(open) = open {
            ctx.reach(open, move |panel| panel.show(contents, asked_at));
            return;
        }
        // Core drops the mount if the editor has left the mode it was asked in.
        let hover = panel::HoverPanel::new(contents, asked_at);
        ctx.attach_floating_focus::<HoverPopup, _>(
            anchor,
            hover,
            HOVER_Z,
            Lifetime::WhileFocusedInMode,
        );
    }
}

#[cfg(test)]
mod tests;
