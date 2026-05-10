//! File-based preview implementation.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;

use keydo_core::buffer::core::Buffer as BufferCore;
use keydo_core::buffer::core::BufferBuilderError;
use keydo_core::buffer::store::BufferHandle;
use keydo_core::buffer::tags;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::widgets::Block;
use keydo_core::plugin::deps::ratatui::widgets::Borders;
use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::document::Document;

use crate::PickerItem;
use crate::PickerRefresh;
use crate::PreviewWidget;

const PREVIEW_MAX_BYTES: usize = 256 * 1024;
const PREVIEW_MAX_LINES: usize = 400;

#[derive(Default)]
enum PreviewState {
    #[default]
    Idle,
    Loading,
    Ready {
        document: Document,
        _handle: BufferHandle,
        truncated: bool,
    },
    Binary,
    Error(String),
}

/// Result of loading a preview.
struct PreviewResult {
    generation: u64,
    buffer: Option<BufferCore>,
    truncated: bool,
    binary: bool,
    error: Option<String>,
}

impl PreviewResult {
    fn error(generation: u64, message: String) -> Self {
        Self { generation, buffer: None, truncated: false, binary: false, error: Some(message) }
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
    path: PathBuf,
    generation: u64,
}

fn preview_worker_loop(
    rx: Receiver<PreviewRequest>,
    dispatch: DispatchBus,
    generation: Arc<AtomicU64>,
    shared: Arc<parking_lot::Mutex<PreviewShared>>,
    runtime: Arc<GlobalRuntime>,
) {
    loop {
        let mut request = match rx.recv() {
            Ok(request) => request,
            Err(_) => {
                break;
            }
        };

        while let Ok(next) = rx.try_recv() {
            request = next;
        }

        if generation.load(Ordering::Relaxed) != request.generation {
            continue;
        }

        let result = load_preview(&request.path, request.generation, &generation, runtime.as_ref());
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
        let _ = dispatch.dispatch_event::<PickerRefresh>(());
    }
}

fn load_preview(
    path: &PathBuf,
    generation: u64,
    generation_token: &AtomicU64,
    runtime: &GlobalRuntime,
) -> Option<PreviewResult> {
    if generation_token.load(Ordering::Relaxed) != generation {
        return None;
    }

    let line_range = 0..PREVIEW_MAX_LINES;
    let buffer = match BufferCore::builder()
        .with_loader(runtime.syntax_loader())
        .with_tag(tags::PREVIEW)
        .from_file(path.clone())
        .with_line_range(line_range)
        .with_max_bytes(PREVIEW_MAX_BYTES)
        .build()
    {
        Ok(buffer) => buffer,
        Err(BufferBuilderError::BinaryFile { .. }) => {
            return Some(PreviewResult {
                generation,
                buffer: None,
                truncated: false,
                binary: true,
                error: None,
            });
        }
        Err(err) => {
            return Some(PreviewResult::error(generation, format!("Failed to read file: {err}")));
        }
    };

    let truncated: bool = match &buffer.source {
        keydo_core::buffer::core::BufferSource::File {
            load: keydo_core::buffer::core::FileLoad::Partial { truncated, .. },
            ..
        } => *truncated,
        _ => false,
    };

    Some(PreviewResult { generation, buffer: Some(buffer), truncated, binary: false, error: None })
}

pub struct FilePreviewWidget<T: PickerItem> {
    item_to_path: Box<dyn Fn(&T) -> PathBuf + Send + Sync + 'static>,
    tx: Sender<PreviewRequest>,
    generation: Arc<AtomicU64>,
    shared: Arc<parking_lot::Mutex<PreviewShared>>,
    preview_state: PreviewState,
}

impl<T: PickerItem> FilePreviewWidget<T> {
    pub fn new(
        item_to_path: Box<dyn Fn(&T) -> PathBuf + Send + Sync + 'static>,
        ctx: &PluginExecutionContext,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let shared = Arc::new(parking_lot::Mutex::new(PreviewShared::new()));
        let generation_for_worker = Arc::clone(&generation);
        let shared_for_worker = Arc::clone(&shared);
        let runtime_for_worker = Arc::clone(&ctx.runtime());

        let dispatch_bus = ctx.dispatch().clone();
        std::thread::Builder::new()
            .name("keydo.picker-preview".into())
            .spawn(move || {
                preview_worker_loop(
                    rx,
                    dispatch_bus,
                    generation_for_worker,
                    shared_for_worker,
                    runtime_for_worker,
                );
            })
            .expect("failed to spawn preview worker");

        Self { tx, item_to_path, generation, shared, preview_state: PreviewState::Idle }
    }
}

impl<T: PickerItem> PreviewWidget<T> for FilePreviewWidget<T> {
    fn update_selected_item(&mut self, item: T) {
        let next = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);

        {
            let mut shared = self.shared.lock();
            shared.current_generation = next;
            shared.latest = None;
        }

        let path = (self.item_to_path)(&item);
        self.tx.send(PreviewRequest { path, generation: next }).ok();

        self.preview_state = PreviewState::Loading;
    }

    fn apply_update(&mut self, ctx: &mut keydo_core::tui::widget::InputContext) {
        if let Some(result) = self.shared.lock().latest.take() {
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
                let document = Document::new(buffer_arc);
                self.preview_state =
                    PreviewState::Ready { document, _handle: handle, truncated: result.truncated };
            }
        }
    }
}

impl<T: PickerItem> Renderable for FilePreviewWidget<T> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        let preview_block = Block::default().borders(Borders::ALL).title("Preview");
        let preview_area = preview_block.inner(area);
        preview_block.render(area, buf);

        match &mut self.preview_state {
            PreviewState::Idle => {
                Paragraph::new("No selection.").render(preview_area, buf);
            }
            PreviewState::Loading => {
                Paragraph::new("Loading preview…").render(preview_area, buf);
            }
            PreviewState::Error(message) => {
                Paragraph::new(message.as_str()).render(preview_area, buf);
            }
            PreviewState::Binary => {
                Paragraph::new("Binary file").render(preview_area, buf);
            }
            PreviewState::Ready { document, truncated, .. } => {
                let mut title = "Preview".to_string();
                if *truncated {
                    title.push_str(" (truncated)");
                }
                let title_block = Block::default().title(title).borders(Borders::BOTTOM);
                let title_area = Rect::new(area.x, area.y, area.width, 1);
                title_block.render(title_area, buf);
                document.render_with_context(preview_area, buf, ctx);
            }
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
