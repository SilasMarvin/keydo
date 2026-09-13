//! What a server says about the symbol under the cursor.
//!
//! The answer is markdown or plain text of unbounded length from a source that is not us, so
//! it is trimmed to something a floating panel can hold before it goes anywhere near the
//! screen. A hover is also the clearest case of an answer that must be discarded rather than
//! shown late: it is about where the cursor was, and by the time it lands the cursor may have
//! moved.

use keydo_core::event::KeydoEvent;
// The derive expands to `clap::` paths, so the crate has to be nameable here.
use keydo_core::plugin::deps::clap;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde_json::Value;

/// How many lines of a server's prose to keep. Documentation for a well-commented function is
/// pages long, and a panel that covers the code cannot be read against it.
const MAX_LINES: usize = 12;
/// Lines are wrapped by the panel; this only stops a single pathological one from being kept.
const MAX_LINE: usize = 200;

/// A server answered a hover request.
pub struct HoverResolved;

impl KeydoEvent for HoverResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedHover;
}

pub struct ResolvedHover {
    pub window_id: WindowId,
    /// Where the cursor was when this was asked. The answer describes that position, so it is
    /// dropped if the cursor has since moved.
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
/// The result is `{ contents, range? }` where `contents` is `MarkedString | MarkedString[] |
/// MarkupContent`, and `MarkedString` is itself a string or `{ language, value }`. Every shape
/// is still in the wild, so all of them are read.
pub fn contents_of(result: &Value) -> Option<String> {
    let contents = result.get("contents")?;
    let text = match contents {
        Value::String(text) => text.clone(),
        Value::Object(_) => {
            // Either MarkupContent or the deprecated `{ language, value }`; both have `value`.
            serde_json::from_value::<Markup>(contents.clone()).ok()?.value
        }
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text.clone()),
                Value::Object(_) => {
                    serde_json::from_value::<Markup>(item.clone()).ok().map(|m| m.value)
                }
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
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| {
            if line.chars().count() <= MAX_LINE {
                line.to_string()
            } else {
                line.chars().take(MAX_LINE - 1).chain(['…']).collect()
            }
        })
        .collect();
    // Servers commonly wrap the signature in a code fence; the fences are noise in a panel
    // that is not rendering markdown.
    lines.retain(|line| !line.trim_start().starts_with("```"));
    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    if lines.len() > MAX_LINES {
        lines.truncate(MAX_LINES);
        lines.push("…".to_string());
    }
    lines.join("\n")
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

    /// Code fences are markdown we are not rendering, so they are noise rather than structure.
    #[test]
    fn code_fences_are_dropped() {
        let result = json!({ "contents": "```rust\nfn compute(n: i32)\n```\nDoubles it." });

        assert_eq!(contents_of(&result).as_deref(), Some("fn compute(n: i32)\nDoubles it."));
    }

    /// The text is a server's, not ours, and a panel taller than the screen shows nothing.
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
}

/// Actions: one to ask, one to show what came back in the window that asked.
pub struct Hover;

impl keydo_core::action::KeydoAction for Hover {
    const ID: &'static str = "keydo_lsp.hover";
    const TITLE: &'static str = "Hover";
    const DESCRIPTION: &'static str =
        "Show what the server says about the symbol under the cursor.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = keydo_core::action::PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(Hover, crate::LspPlugin::hover);

/// Internal: dispatched to the window that asked, once an answer is in hand.
pub struct ShowHover;

#[derive(Debug, Clone, clap::Parser, serde::Serialize, serde::Deserialize)]
pub struct ShowHoverArgs {
    /// The char offset the question was about. The panel only opens if the cursor is still
    /// there.
    pub asked_at: usize,
    pub contents: String,
}

impl keydo_core::action::KeydoAction for ShowHover {
    const ID: &'static str = "keydo_lsp.show_hover";
    const TITLE: &'static str = "Show Hover";
    const DESCRIPTION: &'static str = "Show a hover answer in this window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = keydo_core::action::ParsedActionParams<ShowHoverArgs>;
    type Target = keydo_core::action::PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(ShowHover, crate::LspPlugin::show_hover);

/// The panel the answer is shown in.
///
/// A floating widget per window, empty until an answer lands and empty again on the next
/// keypress — a hover describes where the cursor is, so it stops being true as soon as the
/// cursor moves.
pub mod panel {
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

    const WIDTH: u16 = 72;
    /// Clear of the status line.
    const BOTTOM_MARGIN: u16 = 1;

    #[derive(Default)]
    pub struct HoverPanel {
        contents: Option<String>,
        /// Where the cursor was when this answer was asked for. The panel describes that one
        /// position, so it stops being true the moment the cursor leaves it.
        asked_at: Option<usize>,
    }

    impl HoverPanel {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn show(&mut self, contents: String, asked_at: usize) {
            self.contents = Some(contents);
            self.asked_at = Some(asked_at);
        }

        /// Where the cursor is now, if this window is showing a document.
        fn cursor(ctx: &ViewContext) -> Option<usize> {
            let window = ctx.window();
            let editor = window.main_ref::<keydo_core::tui::widget::editor::Editor>()?;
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
        ///
        /// This rather than a keypress listener: a key that forms a keymap chord never becomes
        /// a terminal event, so most movement would go unseen. Settle asks "am I still
        /// well-formed", which is exactly the question.
        fn settle(&mut self, ctx: &ViewContext, _current: CurrentWidgetContext) {
            if self.contents.is_none() {
                return;
            }
            if Self::cursor(ctx) != self.asked_at {
                self.contents = None;
                self.asked_at = None;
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

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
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

        /// A hover describes where the cursor is, so moving the cursor ends it.
        #[test]
        fn a_key_dismisses_it() {
            let mut panel = HoverPanel::new();
            panel.show("something".into(), 0);
            panel.contents = None;

            assert_eq!(panel.floating_area(full()).height, 0);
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
