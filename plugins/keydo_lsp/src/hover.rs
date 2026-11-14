//! What a server says about the symbol under the cursor.

use gen_lsp_types::HoverParams;
use gen_lsp_types::HoverRequest;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::attachment::Lifetime;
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
    use keydo_core::plugin::deps::ratatui::layout::Size;
    use keydo_core::tui::markdown::FenceHighlighter;
    use keydo_core::tui::markdown::Header;
    use keydo_core::tui::popup::MarkdownPanel;
    use keydo_core::tui::popup::Scroll;
    use keydo_core::tui::popup::ScrollDirection;
    use keydo_core::tui::popup::Side;
    use keydo_core::tui::widget::CurrentWidget;
    use keydo_core::tui::widget::CurrentWidgetContext;
    use keydo_core::tui::widget::FloatPlacement;
    use keydo_core::tui::widget::FloatSpace;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Focusable;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::ViewContext;
    use keydo_core::tui::widget::WidgetId;
    use keydo_core::tui::widget::editor::Editor;

    const WIDTH: u16 = 72;

    /// What a server said about a symbol, over the editor until the cursor moves off it.
    pub struct HoverPanel {
        /// What it said, as markdown.
        contents: String,
        /// The buffer and cursor offset this answer was asked for at.
        asked_at: (BufferId, usize),
        scroll: Scroll,
    }

    impl HoverPanel {
        pub(crate) fn new(contents: String, asked_at: (BufferId, usize)) -> Self {
            Self { contents, asked_at, scroll: Scroll::default() }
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
            self.scroll_by_half(ScrollDirection::Down);
            Ok(WidgetActionOutcome::Done)
        }

        pub(crate) fn scroll_up(
            &mut self,
            _: WidgetId,
            _: &(),
            _: &mut dyn ExecutionContext,
        ) -> WidgetActionResult<Self> {
            self.scroll_by_half(ScrollDirection::Up);
            Ok(WidgetActionOutcome::Done)
        }

        /// Asks for the text to move half the height it is shown at.
        pub(crate) fn scroll_by_half(&mut self, direction: ScrollDirection) {
            self.scroll.ask(direction);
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

        /// Over the cursor's line, clear of the code it describes, its text from the cursor's
        /// column.
        fn area(&self, space: FloatSpace<'_>) -> Rect {
            let most = Size { width: WIDTH, height: space.main.height };
            self.panel().beside(&space, space.cursor.get(), most, Side::Above)
        }

        /// What it shows: a server's hover leads with the signature, fenced.
        fn panel(&self) -> MarkdownPanel<'_> {
            MarkdownPanel::new(Header::OpeningFences, &self.contents)
        }
    }

    impl Renderable for HoverPanel {
        /// Closes itself once the cursor has moved off what it describes.
        fn settle(&mut self, ctx: &mut dyn ExecutionContext, current: CurrentWidgetContext) {
            if still_describes(self.asked_at, Self::cursor(ctx)) {
                if self.scroll.is_asked() {
                    // Against where the panel now goes; hidden, nowhere.
                    let (shown, total) =
                        ctx.seat().map(|seat| self.panel().rows(seat.area)).unwrap_or_default();
                    self.scroll.settle(shown, total);
                }
                return;
            }
            if let CurrentWidget::Focus(this) = current.widget
                && let Some(mut window) = ctx.current_window()
            {
                window.remove_widget(this.id.widget_id());
            }
        }

        fn render(
            &self,
            area: Rect,
            buf: &mut Buffer,
            ctx: &ViewContext,
            _current: CurrentWidgetContext,
        ) {
            let theme = ctx.runtime().theme();
            let highlight = FenceHighlighter::new(ctx.runtime().syntax_loader(), theme);
            let panel = MarkdownPanel::new(Header::OpeningFences, &self.contents);
            panel.render(area, buf, theme, &highlight, Some(&self.scroll));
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
        fn place(&self, space: FloatSpace<'_>, _ctx: &ViewContext) -> FloatPlacement {
            FloatPlacement::whole(self.area(space))
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::Arc;

        use keydo_core::buffer::core::Buffer as TextBuffer;
        use keydo_core::config::EditorConfig;
        use keydo_core::plugin::deps::ratatui::layout::Position;
        use keydo_core::selection::Selection;
        use keydo_core::test::runtime;
        use keydo_core::test::runtime::NoopDispatchSink;
        use keydo_core::test::runtime::Stage;
        use keydo_core::tui::popup::PopupFrame;
        use keydo_core::tui::widget::FloatCursor;
        use ropey::Rope;

        use super::*;
        use crate::LspPlugin;

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
        }

        #[test]
        fn a_panel_sits_over_the_cursors_line() {
            let panel = HoverPanel::new("fn compute(n: i32) -> i32".into(), (1, 0));
            let space = FloatSpace {
                cursor: FloatCursor::at(Some(Position::new(8, 20))),
                ..FloatSpace::bare(full())
            };

            let area = panel.area(space);

            assert_eq!(
                (area.x, area.y + area.height),
                (8 - PopupFrame::BORDER - PopupFrame::PADDING, 20)
            );
        }

        #[test]
        fn a_panel_with_no_cursor_to_sit_by_takes_the_bottom_left() {
            let panel = HoverPanel::new("fn compute(n: i32) -> i32".into(), (1, 0));

            let area = panel.area(FloatSpace::bare(full()));

            assert_eq!(area.x, 0, "flush left");
            assert_eq!(area.y + area.height, full().height, "at the bottom of the main area");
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
            let area = panel.area(FloatSpace::bare(cramped));

            assert!(area.y + area.height <= cramped.height);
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
                let direction = if down { ScrollDirection::Down } else { ScrollDirection::Up };
                window.with_focus(open, move |panel| panel.scroll_by_half(direction));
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

        /// Whether the open panel has a scroll asked for and not settled.
        fn scroll_is_asked(stage: &mut Stage) -> bool {
            stage.handle(|ctx| {
                let window = ctx.current_window().expect("a window");
                let (_, panel) = window.iter_focus::<HoverPanel>().next().expect("an open panel");
                panel.scroll.is_asked()
            })
        }

        #[test]
        fn a_scroll_asked_for_is_settled_before_the_next_handler() {
            let (mut stage, mut plugin) = (stage(), LspPlugin::default());
            let lines = (0..60).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\n\n");
            hover(&mut stage, &mut plugin, &lines);

            scroll(&mut stage, true);

            assert!(!scroll_is_asked(&mut stage));
        }

        #[test]
        fn a_scroll_asked_for_while_the_panel_has_no_room_goes_nowhere() {
            let (mut stage, mut plugin) = (stage(), LspPlugin::default());
            let lines = (0..60).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\n\n");
            hover(&mut stage, &mut plugin, &lines);

            stage.resize(80, 0);
            scroll(&mut stage, true);
            assert!(!scroll_is_asked(&mut stage));
            stage.resize(80, 24);

            assert!(showing(&mut stage, "line 00"), "it opens from the top");
        }

        #[test]
        fn a_long_answer_scrolls_half_a_panel_at_a_time_and_stops_at_its_end() {
            let (mut stage, mut plugin) = (stage(), LspPlugin::default());
            let lines = (0..60).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\n\n");
            hover(&mut stage, &mut plugin, &lines);
            assert!(showing(&mut stage, "line 00"));

            scroll(&mut stage, true);
            assert!(!showing(&mut stage, "line 00"), "scrolled down");
            for _ in 0..20 {
                scroll(&mut stage, true);
            }
            assert!(showing(&mut stage, "line 59"), "the last line is reached");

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
        window.attach_floating::<HoverPopup, _>(
            anchor,
            hover,
            HOVER_Z,
            Lifetime::WhileFocusedInMode,
        );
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

        assert_eq!(contents_of(result).as_deref(), Some("fn compute(n: i32)"));
    }

    #[test]
    fn a_bare_string_is_read() {
        assert_eq!(contents_of(json!({ "contents": "i32" })).as_deref(), Some("i32"));
    }

    #[test]
    fn an_array_of_marked_strings_is_joined() {
        let result = json!({ "contents": [
            { "language": "rust", "value": "fn compute(n: i32) -> i32" },
            "Doubles its argument.",
        ]});

        assert_eq!(
            contents_of(result).as_deref(),
            Some("```rust\nfn compute(n: i32) -> i32\n```\n\nDoubles its argument.")
        );
    }

    #[test]
    fn a_server_with_nothing_to_say_produces_nothing() {
        assert_eq!(contents_of(Value::Null), None);
        assert_eq!(contents_of(json!({ "contents": "" })), None);
        assert_eq!(contents_of(json!({ "contents": "   \n  \n" })), None);
        assert_eq!(contents_of(json!({ "contents": [] })), None);
    }

    #[test]
    fn contents_that_are_not_prose_at_all_are_nothing_to_show() {
        assert_eq!(contents_of(json!({ "contents": null })), None);
        assert_eq!(contents_of(json!({ "contents": 42 })), None);
        assert_eq!(contents_of(json!({ "contents": true })), None);
    }

    #[test]
    fn markdown_is_kept_for_the_panel_to_draw() {
        let markdown = "```rust\nfn compute(n: i32)\n```\nDoubles it.";

        assert_eq!(contents_of(json!({ "contents": markdown })).as_deref(), Some(markdown));
    }

    #[test]
    fn a_long_answer_is_kept_whole() {
        let long = (0..100).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");

        let shown = contents_of(json!({ "contents": long.clone() })).expect("some text");

        assert_eq!(shown, long);
    }

    #[test]
    fn a_pathological_run_of_blank_lines_costs_nothing() {
        let padded = format!("{}fn compute(n: i32)", "\n".repeat(100_000));

        assert_eq!(
            contents_of(json!({ "contents": padded })).as_deref(),
            Some("fn compute(n: i32)")
        );
    }
}
