//! What a server says about the symbol under the cursor.

use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::mode::register_mode;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::register_action;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::ActiveHandle;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

use crate::Gathered;
use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::ui::panel::HOVER_Z;
use crate::wire::capabilities::Feature;

const MAX_LINE: usize = 200;

/// Every server asked has answered a hover request.
pub(crate) struct HoverResolved;

impl KeydoEvent for HoverResolved {
    type Payload = ResolvedHover;
}

pub(crate) struct ResolvedHover {
    pub window_id: WindowId,
    /// The editor that asked, in the mode it asked in.
    pub anchor: ActiveHandle<Editor>,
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
    // Kept whole: the panel scrolls.
    let text = trim(&text, None);
    (!text.is_empty()).then_some(text)
}

/// The first server's prose, in configured order, passing over any that had nothing to say.
pub(crate) fn first_with_content(answers: &[(ServerKey, Option<String>)]) -> Option<&str> {
    answers.iter().find_map(|(_, contents)| contents.as_deref())
}

/// Server prose as plain lines a panel can show, cut to `max_lines` when given.
pub(crate) fn trim(text: &str, max_lines: Option<usize>) -> String {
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
        if max_lines.is_some_and(|max| kept.len() + blanks >= max) {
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

/// The hover panel's own mode, whose bindings lie over the editor's while the panel is up.
pub struct HoverPopup;

register_mode! {
    HoverPopup {
        const ID: &'static str = "keydo_lsp.hover_popup";
        const TITLE: &'static str = "Hover";
        const DESCRIPTION: &'static str = "Reading what a server says about a symbol.";
        type Widget = panel::HoverPanel;
    }
}

pub struct ScrollHoverDown;

impl KeydoAction for ScrollHoverDown {
    const ID: &'static str = "keydo_lsp.scroll_hover_down";
    const TITLE: &'static str = "Scroll Hover Down";
    const DESCRIPTION: &'static str = "Scroll the hover panel down half its height.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::HoverPanel>;
}

register_widget_action_in!(ScrollHoverDown, HoverPopup, panel::HoverPanel::scroll_down);

pub struct ScrollHoverUp;

impl KeydoAction for ScrollHoverUp {
    const ID: &'static str = "keydo_lsp.scroll_hover_up";
    const TITLE: &'static str = "Scroll Hover Up";
    const DESCRIPTION: &'static str = "Scroll the hover panel up half its height.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::HoverPanel>;
}

register_widget_action_in!(ScrollHoverUp, HoverPopup, panel::HoverPanel::scroll_up);

/// The panel the answer is shown in.
pub mod panel {
    use std::any::Any;

    use keydo_core::action::WidgetActionOutcome;
    use keydo_core::action::WidgetActionResult;
    use keydo_core::buffer::BufferId;
    use keydo_core::context::ExecutionContext;
    use keydo_core::plugin::deps::ratatui::buffer::Buffer;
    use keydo_core::plugin::deps::ratatui::layout::Rect;
    use keydo_core::plugin::deps::ratatui::text::Line;
    use keydo_core::plugin::deps::ratatui::widgets::Block;
    use keydo_core::plugin::deps::ratatui::widgets::BorderType;
    use keydo_core::plugin::deps::ratatui::widgets::Borders;
    use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
    use keydo_core::plugin::deps::ratatui::widgets::Widget;
    use keydo_core::plugin::deps::ratatui::widgets::Wrap;
    use keydo_core::tui::widget::CurrentWidget;
    use keydo_core::tui::widget::CurrentWidgetContext;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Focusable;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::ViewContext;
    use keydo_core::tui::widget::WidgetId;
    use keydo_core::tui::widget::editor::Editor;

    use crate::ui::panel;

    const WIDTH: u16 = 72;

    /// What a server said about a symbol, over the editor until the cursor moves off it.
    pub struct HoverPanel {
        contents: String,
        /// The buffer and cursor offset this answer was asked for at.
        asked_at: (BufferId, usize),
        /// The first wrapped line drawn.
        top: u16,
        /// How many lines the last draw had room for.
        drawn: u16,
        /// The width the text was last wrapped at, and how many lines it wrapped to.
        wrapped: (u16, u16),
    }

    impl HoverPanel {
        pub(crate) fn new(contents: String, asked_at: (BufferId, usize)) -> Self {
            Self { contents, asked_at, top: 0, drawn: 0, wrapped: (0, 0) }
        }

        /// Shows another answer from its first line.
        pub(crate) fn show(&mut self, contents: String, asked_at: (BufferId, usize)) {
            *self = Self::new(contents, asked_at);
        }

        pub(crate) fn scroll_down(
            &mut self,
            _: WidgetId,
            _: &(),
            _: &mut dyn ExecutionContext,
        ) -> WidgetActionResult<Self> {
            self.scroll_by_half(true);
            Ok(WidgetActionOutcome::Done)
        }

        pub(crate) fn scroll_up(
            &mut self,
            _: WidgetId,
            _: &(),
            _: &mut dyn ExecutionContext,
        ) -> WidgetActionResult<Self> {
            self.scroll_by_half(false);
            Ok(WidgetActionOutcome::Done)
        }

        /// Moves half the height drawn, no further than the last line reaching the bottom.
        pub(crate) fn scroll_by_half(&mut self, down: bool) {
            let half = (self.drawn / 2).max(1);
            let (_, lines) = self.wrapped;
            self.top = if down {
                self.top.saturating_add(half).min(lines.saturating_sub(self.drawn))
            } else {
                self.top.saturating_sub(half)
            };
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

        /// How many lines the text wraps to at `width`, from the last draw when it was as wide.
        fn wrapped(&self, width: u16) -> u16 {
            if self.wrapped.0 == width {
                return self.wrapped.1;
            }
            let lines = Paragraph::new(self.contents.as_str())
                .wrap(Wrap { trim: false })
                .line_count(width)
                .max(1);
            u16::try_from(lines).unwrap_or(u16::MAX)
        }

        fn height(&self, full: Rect) -> u16 {
            let inner = panel::inner_width(full, WIDTH);
            if inner == 0 {
                return 0;
            }
            panel::bordered_height(full, self.wrapped(inner))
        }
    }

    impl Renderable for HoverPanel {
        /// Closes itself once the cursor has moved off what it describes.
        fn settle(&mut self, ctx: &mut dyn ExecutionContext, current: CurrentWidgetContext) {
            if still_describes(self.asked_at, Self::cursor(ctx)) {
                return;
            }
            if let CurrentWidget::Focus(this) = current.widget
                && let Some(mut window) = ctx.current_window()
            {
                window.remove_widget(this.id.widget_id());
            }
        }

        fn render(
            &mut self,
            area: Rect,
            buf: &mut Buffer,
            ctx: &ViewContext,
            _current: CurrentWidgetContext,
        ) {
            let theme = ctx.runtime().theme();
            let mut block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(theme.get("ui.notification.info"));
            let inner = block.inner(area);
            let lines = self.wrapped(inner.width);
            self.wrapped = (inner.width, lines);
            self.drawn = inner.height;
            self.top = self.top.min(lines.saturating_sub(self.drawn));
            if lines > self.drawn {
                let last = (self.top + self.drawn).min(lines);
                block = block.title_bottom(Line::from(format!(" {last}/{lines} ")).right_aligned());
            }
            block.render(area, buf);
            Paragraph::new(self.contents.as_str())
                .wrap(Wrap { trim: false })
                .scroll((self.top, 0))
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

    fn still_describes(asked_at: (BufferId, usize), cursor: Option<(BufferId, usize)>) -> bool {
        cursor == Some(asked_at)
    }

    impl Focusable for HoverPanel {}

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
        use crate::LspPlugin;

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
        }

        #[test]
        fn a_panel_with_text_sits_above_the_status_line_on_the_left() {
            let panel = HoverPanel::new("fn compute(n: i32) -> i32".into(), (1, 0));

            let area = panel.floating_area(full());

            assert_eq!(area.x, 0, "flush left");
            assert_eq!(area.y + area.height, full().height - panel::BOTTOM_MARGIN);
            assert_eq!(area.height, 3, "one line, plus the border");
        }

        #[test]
        fn an_answer_still_describes_only_the_buffer_and_offset_it_was_asked_at() {
            assert!(still_describes((1, 42), Some((1, 42))));
            assert!(!still_describes((1, 42), Some((1, 43))), "the cursor moved");
            assert!(!still_describes((1, 42), Some((2, 42))), "the window shows another buffer");
            assert!(!still_describes((1, 42), None), "this window stopped showing a document");
        }

        #[test]
        fn a_panel_never_grows_past_the_screen() {
            let lines = (0..200).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
            let panel = HoverPanel::new(lines, (1, 0));

            let cramped = Rect { x: 0, y: 0, width: 40, height: 8 };
            let area = panel.floating_area(cramped);

            assert!(area.y + area.height <= cramped.height - panel::BOTTOM_MARGIN);
        }

        fn stage() -> Stage {
            let text = TextBuffer::builder()
                .from_rope("hover", Rope::from_str("hello world\n"))
                .build()
                .expect("buffer");
            Stage::new(runtime::env(EditorConfig::default()), text, Arc::new(NoopDispatchSink))
        }

        fn hover(stage: &mut Stage, plugin: &mut LspPlugin, contents: &str) {
            let asked_at = (stage.buffer().id(), 0);
            let window_id = stage.window().id;
            stage.handle(|ctx| {
                let anchor =
                    ctx.current_window().and_then(|window| window.focused_widget().typed());
                let anchor = anchor.expect("the editor");
                plugin.show_hover(window_id, anchor, contents.into(), asked_at, ctx);
            });
        }

        fn showing(stage: &mut Stage, text: &str) -> bool {
            stage.draw().iter().any(|row| row.contains(text))
        }

        fn open_panels(stage: &mut Stage) -> usize {
            stage.handle(|ctx| {
                ctx.current_window().expect("a window").iter_focus::<HoverPanel>().count()
            })
        }

        fn scroll(stage: &mut Stage, down: bool) {
            stage.handle(|ctx| {
                let mut window = ctx.current_window().expect("a window");
                let (open, _) = window.iter_focus::<HoverPanel>().next().expect("an open panel");
                window.with_focus(open, move |panel| panel.scroll_by_half(down));
            });
        }

        #[test]
        fn the_panel_closes_once_the_cursor_moves_off_what_it_describes() {
            let (mut stage, mut plugin) = (stage(), LspPlugin::default());
            let buffer = stage.buffer().clone();
            hover(&mut stage, &mut plugin, "fn hello()");
            assert!(showing(&mut stage, "fn hello()"), "still on what it describes");

            stage.handle(|ctx| {
                let mut window = ctx.current_window().expect("a window");
                window.set_active_buffer_with_selection(buffer.clone(), Selection::point(6));
            });

            assert!(!showing(&mut stage, "fn hello()"));
            assert_eq!(open_panels(&mut stage), 0, "unmounted");
        }

        #[test]
        fn a_second_answer_replaces_the_first_in_the_open_panel() {
            let (mut stage, mut plugin) = (stage(), LspPlugin::default());
            hover(&mut stage, &mut plugin, "fn first()");

            hover(&mut stage, &mut plugin, "fn second()");

            assert_eq!(open_panels(&mut stage), 1);
            assert!(showing(&mut stage, "fn second()"));
            assert!(!showing(&mut stage, "fn first()"));
        }

        #[test]
        fn a_long_answer_scrolls_half_a_panel_at_a_time_and_stops_at_its_end() {
            let (mut stage, mut plugin) = (stage(), LspPlugin::default());
            let lines = (0..60).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\n");
            hover(&mut stage, &mut plugin, &lines);
            assert!(showing(&mut stage, "line 00"));

            scroll(&mut stage, true);
            assert!(!showing(&mut stage, "line 00"), "scrolled down");
            for _ in 0..20 {
                scroll(&mut stage, true);
            }
            assert!(showing(&mut stage, "line 59"), "the last line is reached");
            assert!(showing(&mut stage, "60/60"), "and said to be the last");

            for _ in 0..20 {
                scroll(&mut stage, false);
            }
            assert!(showing(&mut stage, "line 00"), "back at the top");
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
        let Some(anchor) =
            ctx.current_window().and_then(|window| window.focused_widget().typed::<Editor>())
        else {
            return Ok(PluginActionOutcome::Done);
        };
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
                    anchor,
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
        let asked_at = (resolved.buffer_id, resolved.asked_at);
        self.show_hover(resolved.window_id, resolved.anchor, contents.to_string(), asked_at, ctx);
        Ok(())
    }

    /// Puts `contents` in `window_id`'s hover panel, mounting one over `anchor` if none is up.
    pub(crate) fn show_hover(
        &mut self,
        window_id: WindowId,
        anchor: ActiveHandle<Editor>,
        contents: String,
        asked_at: (BufferId, usize),
        ctx: &mut dyn ExecutionContext,
    ) {
        let Some(mut window) = ctx.window(window_id) else { return };
        let open = window.iter_focus::<panel::HoverPanel>().next().map(|(open, _)| open);
        if let Some(open) = open {
            window.with_focus(open, move |panel| panel.show(contents, asked_at));
            return;
        }
        // Core drops the mount if the editor has left the mode it was asked in.
        let hover = panel::HoverPanel::new(contents, asked_at);
        window.add_floating_overlay::<HoverPopup, _>(anchor, hover, HOVER_Z);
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
    fn a_long_answer_is_kept_whole() {
        let long = (0..100).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");

        let shown = contents_of(&json!({ "contents": long.clone() })).expect("some text");

        assert_eq!(shown, long);
    }

    #[test]
    fn prose_trimmed_to_fewer_lines_says_it_was_cut() {
        let long = (0..100).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");

        let lines: Vec<String> = trim(&long, Some(3)).lines().map(str::to_string).collect();

        assert_eq!(lines, ["line 0", "line 1", "line 2", "…"]);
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
        let lines = (0..3).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let padded = format!("{lines}{}", "\n".repeat(20));

        let shown = trim(&padded, Some(3));

        assert_eq!(shown.lines().count(), 3);
        assert!(!shown.ends_with('…'));
    }
}
