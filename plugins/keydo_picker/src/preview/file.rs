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
use keydo_core::dispatch::DispatchBus;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::tui::widget::document::Document;

use crate::PickerRefresh;

// ── Constants ───────────────────────────────────────────────────────────────

pub(crate) const PREVIEW_MAX_BYTES: usize = 256 * 1024;
pub(crate) const PREVIEW_MAX_LINES: usize = 400;

/// Target for file preview rendering.
pub struct FilePreviewTarget {
    pub path: PathBuf,
    pub center_line: Option<u64>,
}

/// Type alias for extracting a file preview target from a picker item.
pub type PreviewPathExtractor<T> = Arc<dyn Fn(&T) -> Option<FilePreviewTarget> + Send + Sync>;

/// File-based preview configuration.
pub struct FilePreview<T> {
    pub extractor: PreviewPathExtractor<T>,
}

impl<T> FilePreview<T> {
    pub fn new(extractor: PreviewPathExtractor<T>) -> Self {
        Self { extractor }
    }
}

// ── Preview state ───────────────────────────────────────────────────────────

/// Current state of the preview panel.
#[derive(Default)]
pub enum PreviewState {
    #[default]
    Idle,
    Loading,
    Ready {
        document: Document,
        handle: BufferHandle,
        truncated: bool,
    },
    Binary,
    Error(String),
}

impl std::fmt::Debug for PreviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Idle => write!(f, "Idle"),
            Self::Loading => write!(f, "Loading"),
            Self::Ready { .. } => write!(f, "Ready"),
            Self::Binary => write!(f, "Binary"),
            Self::Error(msg) => write!(f, "Error({})", msg),
        }
    }
}

// ── Preview result ─────────────────────────────────────────────────────────

/// Result of loading a preview.
pub struct PreviewResult {
    pub generation: u64,
    pub buffer: Option<BufferCore>,
    pub truncated: bool,
    pub binary: bool,
    pub error: Option<String>,
}

impl PreviewResult {
    fn error(generation: u64, message: String) -> Self {
        Self { generation, buffer: None, truncated: false, binary: false, error: Some(message) }
    }
}

// ── Preview worker ─────────────────────────────────────────────────────────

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

/// Background worker for loading file previews.
pub struct PreviewWorker {
    tx: Sender<PreviewRequest>,
    generation: Arc<AtomicU64>,
    shared: Arc<parking_lot::Mutex<PreviewShared>>,
}

impl PreviewWorker {
    pub fn new(dispatch: DispatchBus, runtime: Arc<GlobalRuntime>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let shared = Arc::new(parking_lot::Mutex::new(PreviewShared::new()));
        let generation_for_worker = Arc::clone(&generation);
        let shared_for_worker = Arc::clone(&shared);
        let runtime_for_worker = Arc::clone(&runtime);

        std::thread::Builder::new()
            .name("keydo.picker-preview".into())
            .spawn(move || {
                preview_worker_loop(
                    rx,
                    dispatch,
                    generation_for_worker,
                    shared_for_worker,
                    runtime_for_worker,
                );
            })
            .expect("failed to spawn preview worker");

        Self { tx, generation, shared }
    }

    pub fn next_generation(&self) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let mut shared = self.shared.lock();
        shared.current_generation = next;
        shared.latest = None;
        next
    }

    pub fn request_preview(&self, path: PathBuf, generation: u64) {
        tracing::info!(
            "[PREVIEW] PreviewWorker::request_preview path={:?} gen={}",
            path,
            generation
        );
        let _ = self.tx.send(PreviewRequest { path, generation });
    }

    pub fn take_latest(&self) -> Option<PreviewResult> {
        let mut shared = self.shared.lock();
        shared.latest.take()
    }
}

fn preview_worker_loop(
    rx: Receiver<PreviewRequest>,
    dispatch: DispatchBus,
    generation: Arc<AtomicU64>,
    shared: Arc<parking_lot::Mutex<PreviewShared>>,
    runtime: Arc<GlobalRuntime>,
) {
    tracing::info!("[PREVIEW] preview_worker_loop: started");
    loop {
        let mut request = match rx.recv() {
            Ok(request) => {
                tracing::info!(
                    "[PREVIEW] preview_worker_loop: received request path={:?} gen={}",
                    request.path,
                    request.generation
                );
                request
            }
            Err(_) => {
                tracing::info!("[PREVIEW] preview_worker_loop: channel closed, exiting");
                break;
            }
        };

        while let Ok(next) = rx.try_recv() {
            tracing::info!(
                "[PREVIEW] preview_worker_loop: skipped stale request, now using {:?}",
                request.path
            );
            request = next;
        }

        if generation.load(Ordering::Relaxed) != request.generation {
            tracing::info!(
                "[PREVIEW] preview_worker_loop: stale gen {} != request.gen {}, skipping",
                generation.load(Ordering::Relaxed),
                request.generation
            );
            continue;
        }

        tracing::info!("[PREVIEW] preview_worker_loop: loading preview for {:?}", request.path);
        let result = load_preview(&request.path, request.generation, &generation, runtime.as_ref());
        let Some(result) = result else {
            tracing::info!("[PREVIEW] preview_worker_loop: load_preview returned None");
            continue;
        };

        if generation.load(Ordering::Relaxed) != result.generation {
            tracing::info!("[PREVIEW] preview_worker_loop: gen changed after load");
            continue;
        }

        {
            let mut shared = shared.lock();
            if result.generation != shared.current_generation {
                tracing::info!(
                    "[PREVIEW] preview_worker_loop: result.gen {} != shared.gen {}, skip",
                    result.generation,
                    shared.current_generation
                );
                continue;
            }
            tracing::info!(
                "[PREVIEW] preview_worker_loop: storing result, about to dispatch PickerRefresh"
            );
            shared.latest = Some(result);
        }
        tracing::info!("[PREVIEW] preview_worker_loop: dispatching PickerRefresh now");
        let _ = dispatch.dispatch_event::<PickerRefresh>(());
        tracing::info!("[PREVIEW] preview_worker_loop: PickerRefresh dispatched");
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
