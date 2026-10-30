//! What a server says about the symbol under the cursor.

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::Gathered;
use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::wire::capabilities::Feature;

/// How many lines of a server's prose to keep.
const MAX_LINES: usize = 12;
const MAX_LINE: usize = 200;

/// Every server asked has answered a hover request.
pub(crate) struct HoverResolved;

impl KeydoEvent for HoverResolved {
    type Payload = ResolvedHover;
}

pub(crate) struct ResolvedHover {
    pub window_id: WindowId,
    pub buffer_id: BufferId,
    /// Where the cursor was when this was asked.
    pub asked_at: usize,
    /// Each server's prose, `None` where it had nothing to say.
    pub gathered: Gathered<Option<String>>,
}

/// The `MarkupContent` wire shape.
#[derive(Debug, Deserialize)]
struct Markup {
    value: String,
}

/// The prose out of a `textDocument/hover` answer.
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
    let text = trim(&text, MAX_LINES);
    (!text.is_empty()).then_some(text)
}

/// The first server's prose, in configured order, passing over any that had nothing to say.
/// Only one is shown: a second stacked under it would mostly fall off a panel this short.
pub(crate) fn first_with_content(answers: &[(ServerKey, Option<String>)]) -> Option<&str> {
    answers.iter().find_map(|(_, contents)| contents.as_deref())
}

/// Cuts server-controlled prose down to something a panel can show, to at most `max_lines`.
pub(crate) fn trim(text: &str, max_lines: usize) -> String {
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
        if kept.len() + blanks >= max_lines {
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

/// The panel the answer is shown in.
pub(crate) mod panel {
    use std::any::Any;

    use keydo_core::buffer::BufferId;
    use keydo_core::context::ExecutionContext;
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

    use crate::ui::panel;

    const WIDTH: u16 = 72;

    #[derive(Default)]
    pub(crate) struct HoverPanel {
        contents: Option<String>,
        /// The buffer and cursor offset this answer was asked for at.
        asked_at: Option<(BufferId, usize)>,
    }

    impl HoverPanel {
        pub(crate) fn new() -> Self {
            Self::default()
        }

        pub(crate) fn show(&mut self, contents: String, asked_at: (BufferId, usize)) {
            self.contents = Some(contents);
            self.asked_at = Some(asked_at);
        }

        fn dismiss(&mut self) {
            self.contents = None;
            self.asked_at = None;
        }

        /// The buffer and cursor offset now, if this window is showing a document.
        fn cursor(ctx: &mut dyn ExecutionContext) -> Option<(BufferId, usize)> {
            let (buffer_id, selection) = {
                let window = ctx.current_window()?;
                let buffer_id = window.active_buffer_id()?;
                let editor = window.main_ref::<Editor>()?;
                (buffer_id, editor.document.selection().clone())
            };
            let buffer = ctx.buffers().get(buffer_id)?;
            let guard = buffer.read();
            Some((buffer_id, selection.primary().cursor(guard.rope.slice(..))))
        }

        fn height(&self, full: Rect) -> u16 {
            let Some(contents) = &self.contents else {
                return 0;
            };
            let inner = panel::inner_width(full, WIDTH);
            if inner == 0 {
                return 0;
            }
            let lines = Paragraph::new(contents.as_str())
                .wrap(Wrap { trim: false })
                .line_count(inner)
                .max(1) as u16;
            panel::bordered_height(full, lines)
        }
    }

    impl Renderable for HoverPanel {
        /// Closes itself once the cursor has moved off what it describes.
        fn settle(&mut self, ctx: &mut dyn ExecutionContext, _current: CurrentWidgetContext) {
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

    fn still_describes(
        asked_at: Option<(BufferId, usize)>,
        cursor: Option<(BufferId, usize)>,
    ) -> bool {
        asked_at.is_some() && asked_at == cursor
    }

    impl Floatable for HoverPanel {
        fn floating_area(&self, full: Rect) -> Rect {
            panel::bottom_left(full, WIDTH, self.height(full))
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::Arc;

        use keydo_core::buffer::core::Buffer as TextBuffer;
        use keydo_core::config::EditorConfig;
        use keydo_core::selection::Selection;
        use keydo_core::test::runtime;
        use keydo_core::test::runtime::NoopDispatchSink;
        use keydo_core::test::runtime::Stage;
        use ropey::Rope;

        use super::*;

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
        }

        #[test]
        fn a_panel_with_text_sits_above_the_status_line_on_the_left() {
            let mut panel = HoverPanel::new();
            panel.show("fn compute(n: i32) -> i32".into(), (1, 0));

            let area = panel.floating_area(full());

            assert_eq!(area.x, 0, "flush left");
            assert_eq!(area.y + area.height, full().height - panel::BOTTOM_MARGIN);
            assert_eq!(area.height, 3, "one line, plus the border");
        }

        #[test]
        fn an_answer_still_describes_only_the_buffer_and_offset_it_was_asked_at() {
            assert!(still_describes(Some((1, 42)), Some((1, 42))));
            assert!(!still_describes(Some((1, 42)), Some((1, 43))), "the cursor moved");
            assert!(
                !still_describes(Some((1, 42)), Some((2, 42))),
                "the window shows another buffer"
            );
            assert!(
                !still_describes(Some((1, 42)), None),
                "this window stopped showing a document"
            );
            assert!(!still_describes(None, None), "nothing was asked");
        }

        fn showing(stage: &mut Stage, text: &str) -> bool {
            stage.draw().iter().any(|row| row.contains(text))
        }

        #[test]
        fn the_panel_closes_once_the_cursor_moves_off_what_it_describes() {
            let text = TextBuffer::builder()
                .from_rope("hover", Rope::from_str("hello world\n"))
                .build()
                .expect("buffer");
            let env = runtime::env(EditorConfig::default());
            let mut stage = Stage::new(env, text, Arc::new(NoopDispatchSink));
            let buffer = stage.buffer().clone();
            let panel = stage.handle(|ctx| {
                ctx.current_window()
                    .expect("a window")
                    .add_floating_render_only(HoverPanel::new(), 245)
            });
            stage.handle(|ctx| {
                let asked_at = (buffer.id(), 0);
                let mut window = ctx.current_window().expect("a window");
                window.with_render(panel, move |panel| panel.show("fn hello()".into(), asked_at));
            });
            assert!(showing(&mut stage, "fn hello()"), "still on what it describes");

            stage.handle(|ctx| {
                let mut window = ctx.current_window().expect("a window");
                window.set_active_buffer_with_selection(buffer.clone(), Selection::point(6));
            });

            assert!(!showing(&mut stage, "fn hello()"));
        }

        #[test]
        fn a_dismissed_panel_keeps_nothing_to_come_back_to() {
            let mut panel = HoverPanel::new();
            panel.show("something".into(), (1, 7));

            panel.dismiss();

            assert_eq!(panel.floating_area(full()).height, 0);
            assert_eq!(panel.asked_at, None);
        }

        #[test]
        fn a_panel_never_grows_past_the_screen() {
            let mut panel = HoverPanel::new();
            panel
                .show((0..200).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n"), (1, 0));

            let cramped = Rect { x: 0, y: 0, width: 40, height: 8 };
            let area = panel.floating_area(cramped);

            assert!(area.y + area.height <= cramped.height - panel::BOTTOM_MARGIN);
        }
    }
}

impl LspPlugin {
    /// Asks every attached server that hovers what the symbol under the cursor is.
    pub(crate) fn hover(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else { return Ok(PluginActionOutcome::Done) };
        // Even when there turns out to be nothing to ask, the last question's answer is not wanted.
        self.supersede(Feature::Hover, window_id);
        let Some(buffer_id) = ctx.current_window().and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(window_id, buffer_id, ctx) else {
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
        self.ask_all(
            window_id,
            buffer_id,
            Feature::Hover,
            params,
            |_, result| contents_of(&result),
            move |gathered| {
                dispatch.dispatch_event::<HoverResolved>(ResolvedHover {
                    window_id,
                    buffer_id,
                    asked_at: at.offset,
                    gathered,
                });
            },
        )
    }

    /// Puts the first server's hover answer in the panel of the window that asked. With nothing
    /// to show it stays quiet, unless a server was still starting or failed.
    pub(crate) fn on_hover_resolved(
        &mut self,
        resolved: &ResolvedHover,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let gathered = &resolved.gathered;
        if !self.take_gathered(Feature::Hover, resolved.window_id, gathered.id) {
            return Ok(());
        }
        gathered.log_failures();
        let Some(contents) = first_with_content(&gathered.answers) else {
            if let Some(notification) = gathered.why_unanswered() {
                ctx.dispatch().dispatch_event::<UserNotification>(notification);
            }
            return Ok(());
        };
        let Some(handle) = self.hover_panels.get(&resolved.window_id).copied() else {
            return Ok(());
        };
        let Some(mut window) = ctx.window(resolved.window_id) else { return Ok(()) };
        let contents = contents.to_string();
        let asked_at = (resolved.buffer_id, resolved.asked_at);
        window.with_render(handle, move |panel| panel.show(contents, asked_at));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    fn server(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    #[test]
    fn the_first_server_in_configured_order_with_something_to_say_is_shown() {
        let answers = [
            (server("pyright"), Some("def compute(n: int)".to_string())),
            (server("ruff"), Some("compute".to_string())),
        ];

        assert_eq!(first_with_content(&answers), Some("def compute(n: int)"));
    }

    #[test]
    fn a_server_with_nothing_to_say_is_passed_over_for_the_next() {
        let answers =
            [(server("ruff"), None), (server("pyright"), Some("def compute(n: int)".to_string()))];

        assert_eq!(first_with_content(&answers), Some("def compute(n: int)"));
    }

    #[test]
    fn nothing_from_anyone_is_nothing_to_show() {
        assert_eq!(first_with_content(&[(server("ruff"), None), (server("pyright"), None)]), None);
        assert_eq!(first_with_content(&[]), None);
    }

    #[test]
    fn markup_content_is_read() {
        let result = json!({ "contents": { "kind": "markdown", "value": "fn compute(n: i32)" } });

        assert_eq!(contents_of(&result).as_deref(), Some("fn compute(n: i32)"));
    }

    #[test]
    fn a_bare_string_is_read() {
        assert_eq!(contents_of(&json!({ "contents": "i32" })).as_deref(), Some("i32"));
    }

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
        assert_eq!(contents_of(&json!({ "contents": [] })), None);
    }

    #[test]
    fn contents_that_are_not_prose_at_all_are_nothing_to_show() {
        assert_eq!(contents_of(&json!({ "contents": null })), None);
        assert_eq!(contents_of(&json!({ "contents": 42 })), None);
        assert_eq!(contents_of(&json!({ "contents": true })), None);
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

    #[test]
    fn trailing_blank_lines_are_not_text_left_out() {
        let lines = (0..MAX_LINES).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let padded = format!("{lines}{}", "\n".repeat(20));

        let shown = contents_of(&json!({ "contents": padded })).expect("some text");

        assert_eq!(shown.lines().count(), MAX_LINES);
        assert!(!shown.ends_with('…'));
    }
}
