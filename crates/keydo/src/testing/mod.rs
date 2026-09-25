//! In-process driver for tests.
//!
//! [`Headless`] runs a fully built [`Keydo`] — its plugins, actions and keymaps — on the same
//! [`ServerRunner`] a client connection would use, minus the socket. Keys go in through the
//! runner's terminal-input path, every message that input queues is processed before the call
//! returns, and each touched window is rendered, so movement that reads the viewport sees a real
//! one. Renders go to an in-memory client that discards them.
//!
//! Guarantees: one [`Headless`] is one window on one buffer; nothing it does is observable to any
//! other instance. Work a handler defers past the queue it was handed (a spawned task, a timer) is
//! not waited for.

pub mod keys;
pub mod parity;

use std::collections::VecDeque;

use crossterm::event::Event as CrosstermEvent;
use crossterm::event::KeyEvent;
use futures::StreamExt;
use keydo_core::buffer::core::BufferBuilder;
use keydo_core::buffer::core::BufferBuilderError;
use keydo_core::mode::ModeId;
use keydo_core::tui::widget::FocusEntryRef;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::Window;
use keydo_core::window::WindowId;
use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoClient;
use keydo_server_common::KeydoClientClient;
use keydo_server_common::RenderResult;
use ropey::Rope;
use snafu::ResultExt;
use snafu::Snafu;
use tarpc::client;
use tarpc::server::Channel;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::Keydo;
use crate::server::runner::ServerMsg;
use crate::server::runner::ServerRunner;
use crate::testing::keys::KeyParseError;
use crate::testing::keys::parse_vim_keys;

#[derive(Debug, Snafu)]
pub enum HeadlessError {
    #[snafu(display("Could not start the test runtime"))]
    Runtime { source: std::io::Error },

    #[snafu(display("Could not build the editor"))]
    Build { source: crate::Error },

    #[snafu(display("Could not build the buffer"))]
    Buffer { source: BufferBuilderError },

    #[snafu(display("Could not parse keys"))]
    Keys { source: KeyParseError },

    #[snafu(display("The window's main widget is not an editor"))]
    NoEditor,
}

/// A [`Keydo`] driven in-process through one window.
pub struct Headless {
    // Declared first so it drops first: the runner holds client handles bound to this runtime.
    runner: ServerRunner,
    rx: UnboundedReceiver<ServerMsg>,
    window_id: WindowId,
    runtime: tokio::runtime::Runtime,
}

impl Headless {
    /// Opens a `width`×`height` window on a buffer holding `text`, and renders it once.
    pub fn open(keydo: Keydo, text: &str, width: u16, height: u16) -> Result<Self, HeadlessError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context(RuntimeSnafu)?;
        let (mut runner, _tx, rx) = keydo.into_runner(0).context(BuildSnafu)?;

        let buffer = BufferBuilder::new()
            .from_rope("headless", Rope::from_str(text))
            .build()
            .context(BufferSnafu)?;
        let client = {
            let _guard = runtime.enter();
            discarding_client()
        };
        let window_id = runner.open_window_on_buffer(width, height, client, buffer);

        let mut headless = Self { runner, rx, window_id, runtime };
        headless.settle();
        Ok(headless)
    }

    /// Types `keys`, written in vim's key notation (`3w`, `d<C-End>`, `f<Space>`), one at a time.
    pub fn press(&mut self, keys: &str) -> Result<(), HeadlessError> {
        for key in parse_vim_keys(keys).context(KeysSnafu)? {
            self.press_event(key);
        }
        Ok(())
    }

    /// Delivers one key event and processes everything it queues.
    pub fn press_event(&mut self, key: KeyEvent) {
        let msg = ServerMsg::ClientEvent {
            window_id: self.window_id,
            event: ClientEvent::Term(CrosstermEvent::Key(key)),
        };
        self.process(VecDeque::from([msg]));
    }

    pub fn window(&self) -> &Window {
        self.runner.window(self.window_id).expect("the headless window is never closed")
    }

    /// The window's main editor, or `None` if the main widget is something else.
    pub fn editor(&self) -> Option<&Editor> {
        let window = self.window();
        match window.get_focus_entry(window.main_focus_id())? {
            FocusEntryRef::Standard(entry) => entry.widget.as_any().downcast_ref::<Editor>(),
            FocusEntryRef::Floating(_) => None,
        }
    }

    /// Mutates the main editor directly (to stage a starting state), then settles and re-renders
    /// as any other change would.
    pub fn with_editor_mut<R>(
        &mut self,
        f: impl FnOnce(&mut Editor) -> R,
    ) -> Result<R, HeadlessError> {
        let window = self.runner.window_mut(self.window_id).expect("the headless window is open");
        let focus_id = window.main_focus_id();
        let mut entry = window.get_focus_entry_mut(focus_id).ok_or(HeadlessError::NoEditor)?;
        let editor = entry
            .widget_mut()
            .as_any_mut()
            .downcast_mut::<Editor>()
            .ok_or(HeadlessError::NoEditor)?;
        let result = f(editor);
        self.settle();
        Ok(result)
    }

    /// The mode of the focused widget: the editor's, unless an overlay such as a prompt has focus.
    pub fn mode(&self) -> ModeId {
        self.window().focused_widget().mode
    }

    /// Settles and renders the window, then drains whatever that queued.
    pub fn settle(&mut self) {
        let Self { runner, runtime, window_id, .. } = self;
        runtime.block_on(runner.settle_and_render(*window_id));
        self.drain();
    }

    fn process(&mut self, batch: VecDeque<ServerMsg>) {
        self.runtime.block_on(self.runner.process_batch(batch));
        self.drain();
    }

    /// Processes queued messages until the queue stays empty. Each batch can queue more.
    fn drain(&mut self) {
        loop {
            let mut batch = VecDeque::new();
            while let Ok(msg) = self.rx.try_recv() {
                batch.push_back(msg);
            }
            if batch.is_empty() {
                return;
            }
            self.runtime.block_on(self.runner.process_batch(batch));
        }
    }
}

/// A client that accepts every render and terminal write and does nothing with them.
#[derive(Clone)]
struct DiscardingClient;

impl KeydoClient for DiscardingClient {
    async fn render(self, _: tarpc::context::Context, _: RenderResult) {}

    async fn exit(self, _: tarpc::context::Context) {}

    async fn write_terminal(self, _: tarpc::context::Context, _: Vec<u8>) {}
}

/// Must be called inside the runtime that will poll it.
fn discarding_client() -> KeydoClientClient {
    let (client_transport, server_transport) = tarpc::transport::channel::unbounded();
    let server = tarpc::server::BaseChannel::with_defaults(server_transport);
    tokio::spawn(server.execute(DiscardingClient.serve()).for_each(|response| async move {
        tokio::spawn(response);
    }));
    KeydoClientClient::new(client::Config::default(), client_transport).spawn()
}
