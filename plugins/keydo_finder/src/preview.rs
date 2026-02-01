use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;

use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferBuilderError;
use keydo_core::buffer::tags;
use keydo_core::event::KeydoEvent;
use keydo_core::runtime::GlobalRuntime;
use parking_lot::Mutex;

const PREVIEW_MAX_BYTES: usize = 256 * 1024;
const PREVIEW_MAX_LINES: usize = 400;

pub struct FinderRefresh;

impl KeydoEvent for FinderRefresh {
    type Payload = ();
}

pub struct PreviewResult {
    pub generation: u64,
    pub buffer: Option<Buffer>,
    pub truncated: bool,
    pub binary: bool,
    pub error: Option<String>,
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
    path: std::path::PathBuf,
    generation: u64,
}

pub struct PreviewWorker {
    tx: Sender<PreviewRequest>,
    generation: Arc<AtomicU64>,
    shared: Arc<Mutex<PreviewShared>>,
}

impl PreviewWorker {
    pub fn new(dispatch: keydo_core::dispatch::DispatchBus, runtime: Arc<GlobalRuntime>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let shared = Arc::new(Mutex::new(PreviewShared::new()));
        let generation_for_worker = Arc::clone(&generation);
        let shared_for_worker = Arc::clone(&shared);
        let runtime_for_worker = Arc::clone(&runtime);
        std::thread::spawn(move || {
            preview_worker_loop(
                rx,
                dispatch,
                generation_for_worker,
                shared_for_worker,
                runtime_for_worker,
            );
        });

        Self { tx, generation, shared }
    }

    pub fn next_generation(&self) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let mut shared = self.shared.lock();
        shared.current_generation = next;
        shared.latest = None;
        next
    }

    pub fn request_preview(&self, path: std::path::PathBuf, generation: u64) {
        let _ = self.tx.send(PreviewRequest { path, generation });
    }

    pub fn take_latest(&self) -> Option<PreviewResult> {
        let mut shared = self.shared.lock();
        shared.latest.take()
    }
}

fn preview_worker_loop(
    rx: Receiver<PreviewRequest>,
    dispatch: keydo_core::dispatch::DispatchBus,
    generation: Arc<AtomicU64>,
    shared: Arc<Mutex<PreviewShared>>,
    runtime: Arc<GlobalRuntime>,
) {
    loop {
        let mut request = match rx.recv() {
            Ok(request) => request,
            Err(_) => break,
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

        let mut shared = shared.lock();
        if result.generation != shared.current_generation {
            continue;
        }
        shared.latest = Some(result);
        dispatch.dispatch_event::<FinderRefresh>(());
    }
}

fn load_preview(
    path: &std::path::PathBuf,
    generation: u64,
    generation_token: &AtomicU64,
    runtime: &GlobalRuntime,
) -> Option<PreviewResult> {
    if generation_token.load(Ordering::Relaxed) != generation {
        return None;
    }

    let line_range = 0..PREVIEW_MAX_LINES;
    let buffer = match Buffer::builder()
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

    let truncated = match &buffer.source {
        keydo_core::buffer::core::BufferSource::File {
            load: keydo_core::buffer::core::FileLoad::Partial { truncated, .. },
            ..
        } => *truncated,
        _ => false,
    };

    Some(PreviewResult { generation, buffer: Some(buffer), truncated, binary: false, error: None })
}
