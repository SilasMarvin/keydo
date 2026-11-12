//! File-based preview implementation.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;

use keydo_core::buffer::core::Buffer as BufferCore;
use keydo_core::buffer::core::BufferBuilderError;
use keydo_core::buffer::disk::FileReadError;
use keydo_core::buffer::store::BufferHandle;
use keydo_core::buffer::tags;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::live_config::LiveConfig;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::selection::Selection;
use keydo_core::syntax::Loader;
use keydo_core::tui::widget::CurrentWidgetContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::Seat;
use keydo_core::tui::widget::ViewContext;
use keydo_core::tui::widget::document::Document;
use keydo_core::tui::widget::document::builder::DocumentBuilder;

use crate::PickerItem;
use crate::PickerRefresh;
use crate::PreviewWidget;

const PREVIEW_MAX_BYTES: usize = 256 * 1024;
const PREVIEW_MAX_LINES: usize = 400;

#[derive(Default)]
enum PreviewState {
    #[default]
    Idle,
    NoMatches,
    Loading(u64),
    Ready {
        document: Document,
        _handle: BufferHandle,
    },
    Binary,
    Error(String),
}

/// Result of loading a preview.
struct PreviewResult {
    generation: u64,
    buffer: Option<BufferCore>,
    center_line: Option<usize>,
    binary: bool,
    error: Option<String>,
}

impl PreviewResult {
    fn error(generation: u64, message: String) -> Self {
        Self { generation, buffer: None, center_line: None, binary: false, error: Some(message) }
    }
}

struct PreviewShared {
    current_generation: u64,
    latest: Option<PreviewResult>,
}

impl PreviewShared {
    fn new() -> Self {
        Self { current_generation: 0, latest: None }
    }
}

struct PreviewRequest {
    target: FileTarget,
    generation: u64,
}

fn preview_worker_loop(
    rx: Receiver<PreviewRequest>,
    dispatch: DispatchBus,
    generation: Arc<AtomicU64>,
    shared: Arc<parking_lot::Mutex<PreviewShared>>,
    settings: LiveConfig,
) {
    while let Ok(mut request) = rx.recv() {
        while let Ok(next) = rx.try_recv() {
            request = next;
        }

        if generation.load(Ordering::Relaxed) != request.generation {
            continue;
        }

        let configured = settings.load();
        let loader = configured.runtime.syntax_loader();
        let result = load_preview(request.target, request.generation, &generation, loader);
        let Some(result) = result else {
            continue;
        };

        if generation.load(Ordering::Relaxed) != result.generation {
            continue;
        }

        {
            let mut shared = shared.lock();
            if result.generation != shared.current_generation {
                continue;
            }
            shared.latest = Some(result);
        }
        dispatch.dispatch_event::<PickerRefresh>(());
    }
}

fn load_preview(
    target: FileTarget,
    generation: u64,
    generation_token: &AtomicU64,
    loader: &Loader,
) -> Option<PreviewResult> {
    if generation_token.load(Ordering::Relaxed) != generation {
        return None;
    }

    let line_range = if let Some(center_line) = target.center_line {
        let half_of_max = PREVIEW_MAX_LINES / 2;
        let start = center_line.saturating_sub(half_of_max);
        let end = start + PREVIEW_MAX_LINES;
        start..end
    } else {
        0..PREVIEW_MAX_LINES
    };
    let local_center_line = target.center_line.map(|src_line| src_line - line_range.start);

    let buffer = match BufferCore::builder()
        .with_loader(loader)
        .with_tag(tags::PREVIEW)
        .while_held()
        .from_file(target.path.clone())
        .with_line_range(line_range)
        .with_max_bytes(PREVIEW_MAX_BYTES)
        .build()
    {
        Ok(buffer) => buffer,
        Err(BufferBuilderError::ReadingFile { source: FileReadError::Binary { .. }, .. }) => {
            return Some(PreviewResult {
                generation,
                buffer: None,
                center_line: None,
                binary: true,
                error: None,
            });
        }
        Err(err) => {
            return Some(PreviewResult::error(generation, format!("Failed to read file: {err}")));
        }
    };

    Some(PreviewResult {
        generation,
        buffer: Some(buffer),
        center_line: local_center_line,
        binary: false,
        error: None,
    })
}

pub struct FileTarget {
    pub path: PathBuf,
    pub center_line: Option<usize>,
}

impl FileTarget {
    pub fn new(path: PathBuf, center_line: Option<usize>) -> Self {
        Self { path, center_line }
    }
}

pub struct FilePreviewWidget<T: PickerItem> {
    item_to_file_target: Box<dyn Fn(&T) -> FileTarget + Send + Sync + 'static>,
    tx: Sender<PreviewRequest>,
    generation: Arc<AtomicU64>,
    shared: Arc<parking_lot::Mutex<PreviewShared>>,
    preview_state: PreviewState,
}

impl<T: PickerItem> FilePreviewWidget<T> {
    pub fn new(
        item_to_file_target: Box<dyn Fn(&T) -> FileTarget + Send + Sync + 'static>,
        ctx: &dyn ExecutionContext,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let shared = Arc::new(parking_lot::Mutex::new(PreviewShared::new()));
        let generation_for_worker = Arc::clone(&generation);
        let shared_for_worker = Arc::clone(&shared);
        let settings = ctx.live_config().clone();

        let dispatch_bus = ctx.dispatch().clone();
        std::thread::Builder::new()
            .name("keydo.picker-preview".into())
            .spawn(move || {
                preview_worker_loop(
                    rx,
                    dispatch_bus,
                    generation_for_worker,
                    shared_for_worker,
                    settings,
                );
            })
            .expect("failed to spawn preview worker");

        Self { tx, item_to_file_target, generation, shared, preview_state: PreviewState::Idle }
    }
}

impl<T: PickerItem> PreviewWidget<T> for FilePreviewWidget<T> {
    fn settle_in(&mut self, seat: &Seat) {
        if let PreviewState::Ready { document, .. } = &mut self.preview_state {
            document.settle_view(&seat.at(frame().inner(seat.area)));
        }
    }

    fn update_selected_item(&mut self, item: Option<T>, query: &str) {
        match item {
            Some(item) => {
                let next = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);

                {
                    let mut shared = self.shared.lock();
                    shared.current_generation = next;
                    shared.latest = None;
                }

                let target = (self.item_to_file_target)(&item);
                self.tx.send(PreviewRequest { target, generation: next }).ok();

                self.preview_state = PreviewState::Loading(next);
            }
            None => {
                if query.is_empty() {
                    self.preview_state = PreviewState::Idle;
                } else {
                    self.preview_state = PreviewState::NoMatches;
                }
            }
        }
    }

    fn apply_update(&mut self, ctx: &mut dyn ExecutionContext) {
        let generation = match self.preview_state {
            PreviewState::Loading(generation) => generation,
            _ => return,
        };

        if let Some(result) = self.shared.lock().latest.take()
            && result.generation == generation
        {
            if result.binary {
                self.preview_state = PreviewState::Binary;
            } else if let Some(error) = result.error {
                self.preview_state = PreviewState::Error(error);
            } else if let Some(buffer) = result.buffer {
                let handle = match keydo_core::context::insert_buffer(ctx, buffer, false) {
                    Ok(handle) => handle,
                    Err(e) => {
                        self.preview_state =
                            PreviewState::Error(format!("Failed to insert buffer: {e}"));
                        return;
                    }
                };
                let buffer_id = handle.id();
                let buffer_arc = ctx.buffers().get(buffer_id).expect("preview buffer inserted");

                let center_line_char = result
                    .center_line
                    .and_then(|line| buffer_arc.read().rope.try_line_to_char(line).ok());

                let mut builder = DocumentBuilder::new(buffer_arc, Arc::clone(ctx.layouts()));
                if let Some(center_line_char) = center_line_char {
                    builder =
                        builder.selection(Selection::point(center_line_char)).center_on_selection();
                }
                let document = builder.build();
                self.preview_state = PreviewState::Ready { document, _handle: handle };
            }
        }
    }
}

/// The border the preview is drawn in.
fn frame() -> Block<'static> {
    Block::default().borders(Borders::ALL).title("Preview")
}

impl<T: PickerItem> Renderable for FilePreviewWidget<T> {
    fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        ctx: &ViewContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        let preview_area = frame().inner(area);
        frame().render(area, buf);

        match &self.preview_state {
            PreviewState::Idle => {
                Paragraph::new("No selection.").render(preview_area, buf);
            }
            PreviewState::NoMatches => {
                Paragraph::new("No matches.").render(preview_area, buf);
            }
            PreviewState::Loading(_) => {
                // Intentionally render nothing: showing placeholder text here flashes between
                // the selection change and the content arriving, which looks jerky.
            }
            PreviewState::Error(message) => {
                Paragraph::new(message.as_str()).render(preview_area, buf);
            }
            PreviewState::Binary => {
                Paragraph::new("Binary file").render(preview_area, buf);
            }
            PreviewState::Ready { document, .. } => {
                document.laid(&ctx.seat(preview_area)).paint(buf, ctx, None);
            }
        }
    }

    fn settle(
        &mut self,
        _ctx: &mut dyn ExecutionContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
        if let PreviewState::Ready { document, .. } = &mut self.preview_state {
            document.clamp_selection();
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use keydo_core::buffer::core::BufferLifetime;

    use super::*;

    #[test]
    fn a_preview_buffer_is_built_while_held() {
        let path = std::env::temp_dir().join(format!("keydo-preview-{}.rs", std::process::id()));
        std::fs::write(&path, "fn main() {}\n").expect("write");
        let target = FileTarget::new(path.clone(), None);

        let result = load_preview(target, 0, &AtomicU64::new(0), &Loader::default());
        std::fs::remove_file(&path).ok();

        let buffer = result.and_then(|result| result.buffer).expect("a preview");
        assert_eq!(buffer.lifetime(), BufferLifetime::WhileHeld);
    }
}
