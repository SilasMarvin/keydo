//! Renaming a symbol everywhere it appears.

use gen_lsp_types::Position;
use gen_lsp_types::RenameParams;
use gen_lsp_types::TextDocumentIdentifier;
use gen_lsp_types::TextDocumentPositionParams;
use gen_lsp_types::Uri;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::chars;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::deps::anyhow;
use keydo_core::plugin::deps::clap;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::term::TerminalInput;
use keydo_core::tui::popup::PROMPT_Z;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::FloatPlacement;
use keydo_core::tui::widget::FloatSpace;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::LspPlugin;
use crate::apply::Origin;
use crate::apply::ResolvedEdit;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::workspace;

const WIDTH: u16 = 48;
/// The input line in its frame.
const HEIGHT: u16 = 1 + PopupFrame::CHROME.height;

pub(crate) struct RenameMode;

register_mode! {
    RenameMode {
        const ID: &'static str = "keydo_lsp.rename";
        const TITLE: &'static str = "Rename";
        const DESCRIPTION: &'static str = "Type the new name for the symbol under the cursor.";
        type Widget = RenamePrompt;
    }
}

/// The prompt, holding what asking the server will need once a name is typed.
pub(crate) struct RenamePrompt {
    input: InputLine,
    buffer_id: BufferId,
    uri: String,
    /// Where the cursor was when the rename was asked for, in the server's coordinates.
    position: Position,
    /// The name the symbol has now.
    current: String,
}

impl RenamePrompt {
    fn new(buffer_id: BufferId, uri: String, position: Position, current: String) -> Self {
        let mut input = InputLine::new().with_mapper(TextInputMapper::new(TextInputConfig {
            allow_tab: false,
            allow_enter: false,
            ..Default::default()
        }));
        input.set_text(&current);
        Self { input, buffer_id, uri, position, current }
    }

    fn commit(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> WidgetActionResult<Self> {
        let new_name = self.input.text();
        if let Some(mut window) = ctx.current_window() {
            window.remove_widget(widget_id);
        }
        if new_name.is_empty() || new_name == self.current {
            return Ok(WidgetActionOutcome::Done);
        }
        let Some(window_id) = ctx.current_window_id() else {
            return Ok(WidgetActionOutcome::Done);
        };
        let request = ActionRequest::typed_plugin::<RequestRename, _>(RenameArgs {
            buffer_id: self.buffer_id,
            uri: self.uri.clone(),
            line: self.position.line,
            character: self.position.character,
            new_name,
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(window_id, invocation);
        }
        Ok(WidgetActionOutcome::Done)
    }

    fn cancel(
        &mut self,
        widget_id: WidgetId,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> WidgetActionResult<Self> {
        if let Some(mut window) = ctx.current_window() {
            window.remove_widget(widget_id);
        }
        Ok(WidgetActionOutcome::Done)
    }
}

impl Renderable for RenamePrompt {
    fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let theme = ctx.runtime().theme();
        PopupFrame::block(theme).title(" Rename to ").render(area, buf);
        let style = theme.get("ui.text");
        let text = self.input.text();
        let inner = PopupFrame::inner(area);
        self.input.render_with(inner, buf, ctx, |_| Line::from(Span::styled(text, style)));
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl Focusable for RenamePrompt {
    fn cursor(&self, area: Rect, ctx: &ViewContext) -> Option<Cursor> {
        self.input.cursor(PopupFrame::inner(area), ctx)
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut dyn ExecutionContext) {
        self.input.edit(input, ctx);
    }
}

impl Floatable for RenamePrompt {
    fn place(&self, space: FloatSpace<'_>, _ctx: &ViewContext) -> FloatPlacement {
        FloatPlacement::whole(centered(space.full))
    }
}

/// Middle of the window, and never wider than the window it is in.
fn centered(full: Rect) -> Rect {
    let width = WIDTH.min(full.width);
    let height = HEIGHT.min(full.height);
    Rect {
        x: full.x + (full.width.saturating_sub(width)) / 2,
        y: full.y + (full.height.saturating_sub(height)) / 2,
        width,
        height,
    }
}

/// The rename the prompt was closed on.
#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct RenameArgs {
    /// The buffer the symbol is in.
    pub(crate) buffer_id: BufferId,
    /// That buffer's document, as its servers name it.
    pub(crate) uri: String,
    /// The line the symbol is on, in the server's coordinates.
    pub(crate) line: u32,
    /// The symbol's column on that line, in the server's coordinates.
    pub(crate) character: u32,
    /// The name to give it.
    pub(crate) new_name: String,
}

/// Asks a server to work out a rename, once the prompt has a name.
pub(crate) struct RequestRename;

impl KeydoAction for RequestRename {
    const ID: &'static str = "keydo_lsp.request_rename";
    const TITLE: &'static str = "Request Rename";
    const DESCRIPTION: &'static str = "Ask the language server to rename a symbol to a given name.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<RenameArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(RequestRename, crate::LspPlugin::request_rename);

/// A server answered a rename request.
pub(crate) struct RenameResolved;

impl KeydoEvent for RenameResolved {
    type Payload = ResolvedEdit;
}

/// Opens the prompt. Nothing is sent until a name is typed.
pub struct Rename;

impl KeydoAction for Rename {
    const ID: &'static str = "keydo_lsp.rename";
    const TITLE: &'static str = "Rename Symbol";
    const DESCRIPTION: &'static str = "Rename the symbol under the cursor, everywhere it is used.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(Rename, crate::LspPlugin::rename);

pub(crate) fn open(
    ctx: &mut dyn ExecutionContext,
    buffer_id: BufferId,
    uri: String,
    position: Position,
    current: String,
) -> anyhow::Result<()> {
    let prompt = RenamePrompt::new(buffer_id, uri, position, current);
    let Some(mut window) = ctx.current_window() else { return Ok(()) };
    let handle = window.add_floating_focus::<RenameMode>(prompt, PROMPT_Z);
    window.set_focus(handle)?;
    Ok(())
}

pub(crate) struct CommitRename;

impl KeydoAction for CommitRename {
    const ID: &'static str = "keydo_lsp.commit_rename";
    const TITLE: &'static str = "Commit Rename";
    const DESCRIPTION: &'static str = "Send the typed name to the language server.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<RenamePrompt>;
}

register_widget_action_in!(CommitRename, RenameMode, RenamePrompt::commit);

pub(crate) struct CancelRename;

impl KeydoAction for CancelRename {
    const ID: &'static str = "keydo_lsp.cancel_rename";
    const TITLE: &'static str = "Cancel Rename";
    const DESCRIPTION: &'static str = "Close the rename prompt without renaming anything.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<RenamePrompt>;
}

register_widget_action_in!(CancelRename, RenameMode, RenamePrompt::cancel);

impl LspPlugin {
    /// Opens the rename prompt over the symbol under the cursor.
    pub(crate) fn rename(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else { return Ok(PluginActionOutcome::Done) };
        let Some(buffer_id) = ctx.window(window_id).and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(window_id, buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let uri = tracked.uri.clone();
        if !tracked
            .servers
            .iter()
            .any(|attached| self.server_offers(attached, gen_lsp_types::RenameRequest::FEATURE))
        {
            return Err(crate::nobody_offers(gen_lsp_types::RenameRequest::FEATURE));
        }

        let current = match ctx.buffers().get(buffer_id) {
            Some(buffer_arc) => {
                let buffer = buffer_arc.read();
                let text = buffer.rope.slice(..);
                text.slice(chars::word_at(text, at.offset)).to_string()
            }
            None => String::new(),
        };

        open(ctx, buffer_id, uri, at.position, current)?;
        Ok(PluginActionOutcome::Done)
    }

    /// Asks one server to work out the rename.
    pub(crate) fn request_rename(
        &mut self,
        payload: &ParsedActionParams<RenameArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let request = &payload.params;
        let Some(buffer_arc) = ctx.buffers().get(request.buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let origin = Origin {
            buffer_id: request.buffer_id,
            epoch: buffer_arc.read().history.mutation_epoch(),
        };
        let Some(tracked) = self.tracked.get(&request.buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(attached) = tracked
            .servers
            .iter()
            .find(|attached| self.server_offers(attached, gen_lsp_types::RenameRequest::FEATURE))
            .cloned()
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let dispatch = ctx.dispatch().clone();
        let params = RenameParams {
            new_name: request.new_name.clone(),
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: Uri(request.uri.clone()) },
                position: Position { line: request.line, character: request.character },
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request::<gen_lsp_types::RenameRequest>(
            &attached,
            id,
            &params,
            Box::new(move |answer| match answer {
                Ok(result) => deliver(&dispatch, origin, result),
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(PluginActionOutcome::Done)
    }
}

/// Sends a rename's edit on to be applied, or tells the user why it cannot be.
fn deliver(dispatch: &DispatchBus, origin: Origin, result: Value) {
    match workspace::WorkspaceEdit::from_wire(result) {
        Ok(edit) if edit.is_empty() => {
            dispatch
                .dispatch_event::<UserNotification>(Notification::error("Nothing to rename here"));
        }
        Ok(edit) => {
            dispatch.dispatch_event::<RenameResolved>(ResolvedEdit {
                edit,
                origin: Some(origin),
                reply: None,
            });
        }
        Err(refused) => {
            dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                "Rename failed: {refused}"
            )));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;

    use keydo_core::action::ActionId;
    use keydo_core::action::ActionRegistry;
    use keydo_core::action::ActionRegistryBuilder;
    use keydo_core::buffer::core::Buffer as TextBuffer;
    use keydo_core::buffer::store::BufferStore;
    use keydo_core::config::EditorConfig;
    use keydo_core::dispatch::DispatchBus;
    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use keydo_core::extensions::GlobalExtensions;
    use keydo_core::keymap::KeymapRegistry;
    use keydo_core::keymap::ParamsSource;
    use keydo_core::live_config::ConfigSnapshot;
    use keydo_core::live_config::LiveConfig;
    use keydo_core::server::ServerSnapshot;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::NoopDispatchSink;
    use keydo_core::test::runtime::Stage;
    use keydo_core::tui::widget::FloatPlacement;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Seat;
    use keydo_core::tui::widget::document::layout::GlobalLayoutRegistry;
    use keydo_core::watch::FileWatcher;
    use keydo_core::window::WindowContext;
    use keydo_core::window::WindowId;
    use keydo_core::workspace::WorkspaceSnapshot;
    use ropey::Rope;
    use serde_json::json;

    use super::*;

    const WIDGET: WidgetId = 1;
    const WINDOW: WindowId = 1;

    /// Keeps every message a handler put on the bus.
    #[derive(Default)]
    struct Recorder {
        messages: Mutex<Vec<DispatchMessage>>,
    }

    impl DispatchSink for Recorder {
        fn dispatch(&self, message: DispatchMessage) {
            self.messages.lock().expect("an unpoisoned recorder").push(message);
        }
    }

    /// A context with a bus and the rename action: everything else the prompt does not reach
    /// panics.
    struct Bus {
        dispatch: DispatchBus,
        recorder: Arc<Recorder>,
        actions: ActionRegistry,
    }

    impl Bus {
        fn new() -> Self {
            let recorder = Arc::new(Recorder::default());
            let mut actions = ActionRegistryBuilder::new();
            actions.register_plugin_action::<RequestRename>().expect("the rename registers");
            Self {
                dispatch: DispatchBus::new(Arc::clone(&recorder) as Arc<dyn DispatchSink>),
                recorder,
                actions: actions.finish().expect("an action registry"),
            }
        }

        /// Every rename asked of the window, in order.
        fn renames(&self) -> Vec<RenameArgs> {
            self.recorder
                .messages
                .lock()
                .expect("an unpoisoned recorder")
                .iter()
                .filter_map(|message| match message {
                    DispatchMessage::Action { window_id: WINDOW, invocation }
                        if invocation.action == ActionId::new(RequestRename::ID) =>
                    {
                        let ParamsSource::Static(params) = &invocation.params else { return None };
                        params.downcast_ref::<ParsedActionParams<RenameArgs>>()
                    }
                    _ => None,
                })
                .map(|asked| asked.params.clone())
                .collect()
        }
    }

    impl ExecutionContext for Bus {
        fn buffers(&self) -> &Arc<BufferStore> {
            unimplemented!("the prompt reads no buffers")
        }

        fn config_snapshot(&self) -> &ConfigSnapshot {
            unimplemented!("the prompt reads no config")
        }

        fn live_config(&self) -> &LiveConfig {
            unimplemented!("the prompt reads no config")
        }

        fn keymaps(&self) -> &Arc<KeymapRegistry> {
            unimplemented!("the prompt reads no keymaps")
        }

        fn server(&self) -> &ServerSnapshot {
            unimplemented!("the prompt reads no server")
        }

        fn workspace(&self) -> &WorkspaceSnapshot<'_> {
            unimplemented!("the prompt reads no workspace")
        }

        fn globals(&self) -> &GlobalExtensions {
            unimplemented!("the prompt reads no globals")
        }

        fn layouts(&self) -> &Arc<GlobalLayoutRegistry> {
            unimplemented!("the prompt reads no layouts")
        }

        fn seat_of(&self, _widget: WidgetId) -> Option<Seat> {
            unimplemented!("the prompt asks where nothing is")
        }

        fn seat(&self) -> Option<Seat> {
            unimplemented!("the prompt asks where nothing is")
        }

        fn seat_or_place(&self, _float: &dyn Floatable) -> Option<Seat> {
            unimplemented!("the prompt asks where nothing is")
        }

        fn place(&self, _float: &dyn Floatable) -> Option<FloatPlacement> {
            unimplemented!("the prompt asks where nothing is")
        }

        fn seated(&mut self, _seat: Option<Seat>, _run: &mut dyn FnMut(&mut dyn ExecutionContext)) {
            unimplemented!("the prompt draws nothing inside itself")
        }

        fn watcher(&self) -> &FileWatcher {
            unimplemented!("the prompt watches no files")
        }

        fn current_window_id(&self) -> Option<WindowId> {
            Some(WINDOW)
        }

        fn window(&mut self, _window_id: WindowId) -> Option<WindowContext<'_>> {
            None
        }

        fn dispatch(&self) -> &DispatchBus {
            &self.dispatch
        }

        fn action_registry(&self) -> &ActionRegistry {
            &self.actions
        }
    }

    fn prompt(current: &str) -> RenamePrompt {
        RenamePrompt::new(
            7,
            "file:///w/a.rs".to_string(),
            Position { line: 3, character: 5 },
            current.to_string(),
        )
    }

    #[test]
    fn a_rename_with_one_unreadable_edit_applies_none_and_says_why() {
        let bus = Bus::new();
        let good = json!({
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 1 },
            },
            "newText": "calculate",
        });
        let result = json!({
            "changes": { "file:///w/a.rs": [good.clone(), { "range": 7, "newText": "x" }, good] }
        });

        deliver(&bus.dispatch, Origin { buffer_id: 1, epoch: 0 }, result);

        let messages = bus.recorder.messages.lock().expect("an unpoisoned recorder");
        let [DispatchMessage::Event(event)] = messages.as_slice() else {
            panic!("expected one message, got {messages:?}");
        };
        let notification = event.payload.downcast_ref::<Notification>().expect("a notification");
        assert_eq!(
            notification.message,
            "Rename failed: the server sent a workspace edit keydo could not read"
        );
    }

    #[test]
    fn a_typed_name_is_sent_to_the_server() {
        let mut prompt = prompt("compute");
        prompt.input.set_text("calculate");
        let mut ctx = Bus::new();

        prompt.commit(WIDGET, &(), &mut ctx).expect("the prompt closed");

        let [asked] = ctx.renames().try_into().expect("one rename");
        assert_eq!(asked.new_name, "calculate");
        assert_eq!((asked.buffer_id, asked.uri.as_str()), (7, "file:///w/a.rs"));
        assert_eq!((asked.line, asked.character), (3, 5), "where the prompt was opened");
    }

    #[test]
    fn the_name_the_symbol_already_has_is_not_a_rename() {
        let mut prompt = prompt("compute");
        let mut ctx = Bus::new();

        prompt.commit(WIDGET, &(), &mut ctx).expect("the prompt closed");

        assert!(ctx.renames().is_empty(), "the prompt opens on the current name");
    }

    #[test]
    fn an_empty_name_is_not_a_rename() {
        let mut prompt = prompt("compute");
        prompt.input.set_text("");
        let mut ctx = Bus::new();

        prompt.commit(WIDGET, &(), &mut ctx).expect("the prompt closed");

        assert!(ctx.renames().is_empty(), "nothing typed is nothing to rename to");
    }

    #[test]
    fn the_prompt_is_drawn_in_the_popup_frame_with_its_text_inside_the_padding() {
        let text = TextBuffer::builder()
            .from_rope("rename", Rope::from_str("let compute = 1;\n"))
            .build()
            .expect("buffer");
        let env = runtime::env(EditorConfig::default());
        let mut stage = Stage::new(env, text, Arc::new(NoopDispatchSink));
        stage.handle(|ctx| {
            let mut window = ctx.current_window().expect("a window");
            window.add_floating_focus::<RenameMode>(prompt("compute"), PROMPT_Z);
        });

        let rows = stage.draw();

        let top = rows.iter().position(|row| row.contains("╭ Rename to ")).expect("the frame");
        assert!(
            rows[top + 1].contains("│ compute"),
            "padded inside the border: {:?}",
            rows[top + 1]
        );
        assert!(rows[top + 2].contains("╰"), "one row of text");
    }

    #[test]
    fn the_prompt_sits_in_the_middle_of_the_window() {
        let full = Rect { x: 0, y: 0, width: 120, height: 40 };

        let area = centered(full);

        assert_eq!(area.width, WIDTH);
        assert_eq!(area.height, HEIGHT);
        // Balanced margins, to within the cell an odd remainder cannot split.
        assert_eq!(area.x, full.width - (area.x + area.width), "centred across");
        assert!(
            (area.y as i32 - (full.height - (area.y + area.height)) as i32).abs() <= 1,
            "centred down: {} above, {} below",
            area.y,
            full.height - (area.y + area.height)
        );
    }

    #[test]
    fn a_narrow_window_shrinks_the_prompt_rather_than_overflowing() {
        let cramped = Rect { x: 0, y: 0, width: 20, height: 2 };

        let area = centered(cramped);

        assert!(area.x + area.width <= cramped.width);
        assert!(area.y + area.height <= cramped.height);
    }
}
