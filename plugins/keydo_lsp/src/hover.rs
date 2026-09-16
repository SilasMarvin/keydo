//! What a server says about the symbol under the cursor.
//!
//! The answer is unbounded markdown or text, trimmed to what a floating panel can hold.

use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::context::KeydoContext;
use keydo_core::event::Global;
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::PluginResult;
// The derive expands to `clap::` paths, so the crate has to be nameable here.
use keydo_core::plugin::deps::clap;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::LspPlugin;
use crate::wire::capabilities::Feature;

/// How many lines of a server's prose to keep.
const MAX_LINES: usize = 12;
/// Lines are wrapped by the panel; this only caps a single pathological one.
const MAX_LINE: usize = 200;

/// A server answered a hover request.
pub(crate) struct HoverResolved;

impl KeydoEvent for HoverResolved {
    type Scope = Global;
    type Payload = ResolvedHover;
}

pub(crate) struct ResolvedHover {
    pub window_id: WindowId,
    /// Where the cursor was when this was asked; the answer is dropped if it has moved.
    pub asked_at: usize,
    pub contents: String,
}

/// `MarkupContent`, the modern shape: `{ kind, value }`.
#[derive(Debug, Deserialize)]
struct Markup {
    value: String,
}

/// The prose out of a `textDocument/hover` answer, or `None` when the server had nothing.
///
/// `contents` is `MarkedString | MarkedString[] | MarkupContent`, and `MarkedString` is itself
/// a string or `{ language, value }`.
pub(crate) fn contents_of(result: &Value) -> Option<String> {
    let contents = result.get("contents")?;
    let text = match contents {
        Value::String(text) => text.clone(),
        Value::Object(_) => {
            // Either MarkupContent or the deprecated `{ language, value }`; both have `value`.
            Markup::deserialize(contents).ok()?.value
        }
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text.clone()),
                Value::Object(_) => Markup::deserialize(item).ok().map(|markup| markup.value),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let text = trim(&text);
    (!text.is_empty()).then_some(text)
}

/// Cuts server-controlled prose down to something a panel can show.
fn trim(text: &str) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut blanks = 0;
    let mut cut_short = false;
    // Servers wrap signatures in code fences; nothing here renders markdown.
    for line in text.lines().filter(|line| !line.trim_start().starts_with("```")) {
        if line.trim().is_empty() {
            // A blank run is padding at either end, and a paragraph break only in between.
            blanks += usize::from(!kept.is_empty());
            continue;
        }
        if kept.len() + blanks >= MAX_LINES {
            cut_short = true;
            break;
        }
        kept.resize(kept.len() + blanks, String::new());
        blanks = 0;
        kept.push(cut(line));
    }
    if cut_short {
        kept.push("…".to_string());
    }
    kept.join("\n")
}

/// One line, at most [`MAX_LINE`] characters of it.
fn cut(line: &str) -> String {
    if line.chars().count() <= MAX_LINE {
        line.to_string()
    } else {
        line.chars().take(MAX_LINE - 1).chain(['…']).collect()
    }
}

/// Actions: one to ask, one to show what came back in the window that asked.
pub struct Hover;

impl KeydoAction for Hover {
    const ID: &'static str = "keydo_lsp.hover";
    const TITLE: &'static str = "Hover";
    const DESCRIPTION: &'static str =
        "Show what the server says about the symbol under the cursor.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(Hover, crate::LspPlugin::hover);

/// Internal: dispatched to the window that asked, once an answer is in hand.
pub(crate) struct ShowHover;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct ShowHoverArgs {
    /// The char offset the question was about; the panel opens only if the cursor is there.
    pub asked_at: usize,
    pub contents: String,
}

impl KeydoAction for ShowHover {
    const ID: &'static str = "keydo_lsp.show_hover";
    const TITLE: &'static str = "Show Hover";
    const DESCRIPTION: &'static str = "Show a hover answer in this window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<ShowHoverArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowHover, crate::LspPlugin::show_hover);

/// The panel the answer is shown in: a floating widget per window, empty until an answer lands.
pub(crate) mod panel {
    use std::any::Any;

    use keydo_core::plugin::deps::ratatui::buffer::Buffer;
    use keydo_core::plugin::deps::ratatui::layout::Rect;
    use keydo_core::plugin::deps::ratatui::widgets::Block;
    use keydo_core::plugin::deps::ratatui::widgets::BorderType;
    use keydo_core::plugin::deps::ratatui::widgets::Borders;
    use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
    use keydo_core::plugin::deps::ratatui::widgets::Widget;
    use keydo_core::plugin::deps::ratatui::widgets::Wrap;
    use keydo_core::tui::widget::CurrentWidgetContext;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::ViewContext;
    use keydo_core::tui::widget::editor::Editor;

    const WIDTH: u16 = 72;
    /// Clear of the status line.
    const BOTTOM_MARGIN: u16 = 1;

    #[derive(Default)]
    pub(crate) struct HoverPanel {
        contents: Option<String>,
        /// Where the cursor was when this answer was asked for.
        asked_at: Option<usize>,
    }

    impl HoverPanel {
        pub(crate) fn new() -> Self {
            Self::default()
        }

        pub(crate) fn show(&mut self, contents: String, asked_at: usize) {
            self.contents = Some(contents);
            self.asked_at = Some(asked_at);
        }

        /// Drops the answer for good, position and all.
        fn dismiss(&mut self) {
            self.contents = None;
            self.asked_at = None;
        }

        /// Where the cursor is now, if this window is showing a document.
        fn cursor(ctx: &ViewContext) -> Option<usize> {
            let window = ctx.window();
            let editor = window.main_ref::<Editor>()?;
            let buffer = ctx.buffers().get(window.active_buffer_id()?)?;
            let selection = editor.document.selection().clone();
            let guard = buffer.read();
            Some(selection.primary().cursor(guard.rope.slice(..)))
        }

        fn height(&self, full: Rect) -> u16 {
            let Some(contents) = &self.contents else {
                return 0;
            };
            let inner = WIDTH.min(full.width).saturating_sub(2);
            if inner == 0 {
                return 0;
            }
            let lines = Paragraph::new(contents.as_str())
                .wrap(Wrap { trim: false })
                .line_count(inner)
                .max(1) as u16;
            lines.saturating_add(2).min(full.height.saturating_sub(BOTTOM_MARGIN))
        }
    }

    impl Renderable for HoverPanel {
        /// Closes itself once the cursor has moved off what it describes.
        fn settle(&mut self, ctx: &ViewContext, _current: CurrentWidgetContext) {
            if self.contents.is_none() {
                return;
            }
            if !still_describes(self.asked_at, Self::cursor(ctx)) {
                self.dismiss();
            }
        }

        fn render(
            &mut self,
            area: Rect,
            buf: &mut Buffer,
            ctx: &ViewContext,
            _current: CurrentWidgetContext,
        ) {
            let Some(contents) = &self.contents else {
                return;
            };
            let theme = ctx.runtime().theme();
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(theme.get("ui.notification.info"));
            let inner = block.inner(area);
            block.render(area, buf);
            Paragraph::new(contents.as_str())
                .wrap(Wrap { trim: false })
                .style(theme.get("ui.notification.text"))
                .render(inner, buf);
        }

        fn as_any(&self) -> &dyn Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
    }

    /// Whether an answer asked about `asked_at` still describes where the cursor is.
    fn still_describes(asked_at: Option<usize>, cursor: Option<usize>) -> bool {
        asked_at.is_some() && asked_at == cursor
    }

    impl Floatable for HoverPanel {
        /// Bottom left, opposite the loading panel so the two never cover each other.
        fn floating_area(&self, full: Rect) -> Rect {
            let height = self.height(full);
            if height == 0 {
                return Rect { x: full.x, y: full.y, width: 0, height: 0 };
            }
            let width = full.width.min(WIDTH);
            Rect {
                x: full.x,
                y: full.y + full.height.saturating_sub(height + BOTTOM_MARGIN),
                width,
                height,
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
        }

        #[test]
        fn an_empty_panel_takes_no_room() {
            assert_eq!(HoverPanel::new().floating_area(full()).height, 0);
        }

        #[test]
        fn a_panel_with_text_sits_above_the_status_line_on_the_left() {
            let mut panel = HoverPanel::new();
            panel.show("fn compute(n: i32) -> i32".into(), 0);

            let area = panel.floating_area(full());

            assert_eq!(area.x, 0, "flush left");
            assert_eq!(area.y + area.height, full().height - BOTTOM_MARGIN);
            assert_eq!(area.height, 3, "one line, plus the border");
        }

        #[test]
        fn an_answer_stands_only_where_it_was_asked() {
            assert!(still_describes(Some(42), Some(42)));
            assert!(!still_describes(Some(42), Some(43)), "the cursor moved");
            assert!(!still_describes(Some(42), None), "this window stopped showing a document");
            assert!(!still_describes(None, None), "nothing was asked");
        }

        #[test]
        fn a_dismissed_panel_keeps_nothing_to_come_back_to() {
            let mut panel = HoverPanel::new();
            panel.show("something".into(), 7);

            panel.dismiss();

            assert_eq!(panel.floating_area(full()).height, 0);
            assert_eq!(panel.asked_at, None);
        }

        #[test]
        fn a_panel_never_grows_past_the_screen() {
            let mut panel = HoverPanel::new();
            panel.show((0..200).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n"), 0);

            let cramped = Rect { x: 0, y: 0, width: 40, height: 8 };
            let area = panel.floating_area(cramped);

            assert!(area.y + area.height <= cramped.height - BOTTOM_MARGIN);
        }
    }
}

impl LspPlugin {
    /// Asks what the symbol under the cursor is.
    pub(crate) fn hover(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let window_id = ctx.window_dispatch().window_id();
        let Some(buffer_id) = ctx.window().active_buffer_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let params = json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
        });
        let dispatch = ctx.dispatch().clone();
        self.ask(ctx, buffer_id, Feature::Hover, "textDocument/hover", params, |_| {
            let dispatch = dispatch.clone();
            Box::new(move |result| {
                if let Some(contents) = contents_of(&result) {
                    dispatch.dispatch_event::<HoverResolved>(ResolvedHover {
                        window_id,
                        asked_at: at.offset,
                        contents,
                    });
                }
            })
        })
    }

    /// Hands a hover answer to the window that asked for it.
    pub(crate) fn on_hover_resolved(
        &mut self,
        resolved: &ResolvedHover,
        ctx: &mut dyn KeydoContext,
    ) -> PluginResult {
        let request = ActionRequest::typed_plugin::<ShowHover, _>(ShowHoverArgs {
            asked_at: resolved.asked_at,
            contents: resolved.contents.clone(),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Puts the answer in this window's panel, if the cursor is still where it was asked.
    pub(crate) fn show_hover(
        &mut self,
        payload: &ParsedActionParams<ShowHoverArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let still_there = ctx
            .window()
            .active_buffer_id()
            .and_then(|buffer_id| self.selected(buffer_id, ctx))
            .is_some_and(|at| at.offset == payload.params.asked_at);
        if !still_there {
            return Ok(PluginActionOutcome::Done);
        }
        let contents = payload.params.contents.clone();
        let asked_at = payload.params.asked_at;
        if let Some(handle) = self.hover_panels.get(&ctx.window_dispatch().window_id()).copied() {
            ctx.window().with_render(handle, move |panel| panel.show(contents, asked_at));
        }
        Ok(PluginActionOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn markup_content_is_read() {
        let result = json!({ "contents": { "kind": "markdown", "value": "fn compute(n: i32)" } });

        assert_eq!(contents_of(&result).as_deref(), Some("fn compute(n: i32)"));
    }

    #[test]
    fn a_bare_string_is_read() {
        assert_eq!(contents_of(&json!({ "contents": "i32" })).as_deref(), Some("i32"));
    }

    /// The deprecated shapes are still what some servers send.
    #[test]
    fn an_array_of_marked_strings_is_joined() {
        let result = json!({ "contents": [
            { "language": "rust", "value": "fn compute(n: i32) -> i32" },
            "Doubles its argument.",
        ]});

        assert_eq!(
            contents_of(&result).as_deref(),
            Some("fn compute(n: i32) -> i32\nDoubles its argument.")
        );
    }

    #[test]
    fn a_server_with_nothing_to_say_produces_nothing() {
        assert_eq!(contents_of(&Value::Null), None);
        assert_eq!(contents_of(&json!({ "contents": "" })), None);
        assert_eq!(contents_of(&json!({ "contents": "   \n  \n" })), None);
    }

    #[test]
    fn code_fences_are_dropped() {
        let result = json!({ "contents": "```rust\nfn compute(n: i32)\n```\nDoubles it." });

        assert_eq!(contents_of(&result).as_deref(), Some("fn compute(n: i32)\nDoubles it."));
    }

    #[test]
    fn a_very_long_answer_is_cut_and_says_so() {
        let long = (0..100).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");

        let shown = contents_of(&json!({ "contents": long })).expect("some text");

        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines.len(), MAX_LINES + 1);
        assert_eq!(*lines.last().expect("a last line"), "…");
    }

    #[test]
    fn a_single_enormous_line_is_cut_too() {
        let wide = "x".repeat(10_000);

        let shown = contents_of(&json!({ "contents": wide })).expect("some text");

        assert_eq!(shown.chars().count(), MAX_LINE);
        assert!(shown.ends_with('…'));
    }

    #[test]
    fn a_pathological_run_of_blank_lines_costs_nothing() {
        let padded = format!("{}fn compute(n: i32)", "\n".repeat(100_000));

        assert_eq!(
            contents_of(&json!({ "contents": padded })).as_deref(),
            Some("fn compute(n: i32)")
        );
    }

    /// The ellipsis says text was left out, so blank padding at the end must not earn one.
    #[test]
    fn trailing_blank_lines_are_not_text_left_out() {
        let lines = (0..MAX_LINES).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let padded = format!("{lines}{}", "\n".repeat(20));

        let shown = contents_of(&json!({ "contents": padded })).expect("some text");

        assert_eq!(shown.lines().count(), MAX_LINES);
        assert!(!shown.ends_with('…'));
    }
}
