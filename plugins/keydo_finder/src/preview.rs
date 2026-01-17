use std::fs::File;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;

use keydo_core::event::KeydoEvent;
use memchr::memchr;
use memchr::memchr_iter;
use parking_lot::Mutex;

const PREVIEW_MAX_BYTES: usize = 256 * 1024;
const PREVIEW_MAX_LINES: usize = 400;
const PREVIEW_CHUNK_SIZE: usize = 8 * 1024;

pub struct FinderRefresh;

impl KeydoEvent for FinderRefresh {
    type Payload = ();
}

#[derive(Debug)]
pub struct PreviewResult {
    pub generation: u64,
    pub text: String,
    pub truncated: bool,
    pub binary: bool,
    pub error: Option<String>,
}

impl PreviewResult {
    fn error(generation: u64, message: String) -> Self {
        Self {
            generation,
            text: String::new(),
            truncated: false,
            binary: false,
            error: Some(message),
        }
    }
}

#[derive(Debug)]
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
    pub fn new(dispatch: keydo_core::dispatch::DispatchBus) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let shared = Arc::new(Mutex::new(PreviewShared::new()));
        let generation_for_worker = Arc::clone(&generation);
        let shared_for_worker = Arc::clone(&shared);
        std::thread::spawn(move || {
            preview_worker_loop(rx, dispatch, generation_for_worker, shared_for_worker);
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

        let result = load_preview(&request.path, request.generation, &generation);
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
) -> Option<PreviewResult> {
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) => {
            return Some(PreviewResult::error(generation, format!("Failed to open file: {err}")));
        }
    };

    let mut reader = std::io::BufReader::new(file);
    let mut buffer = Vec::with_capacity(PREVIEW_MAX_BYTES.min(64 * 1024));
    let mut chunk = [0u8; PREVIEW_CHUNK_SIZE];
    let mut lines = 0usize;
    let mut truncated = false;
    let mut binary = false;

    loop {
        if generation_token.load(Ordering::Relaxed) != generation {
            return None;
        }
        let remaining = PREVIEW_MAX_BYTES.saturating_sub(buffer.len());
        if remaining == 0 {
            let mut probe = [0u8; 1];
            match reader.read(&mut probe) {
                Ok(0) => {}
                Ok(_) | Err(_) => truncated = true,
            }
            break;
        }

        let to_read = PREVIEW_CHUNK_SIZE.min(remaining);
        let read = match reader.read(&mut chunk[..to_read]) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) => {
                return Some(PreviewResult::error(
                    generation,
                    format!("Failed to read file: {err}"),
                ));
            }
        };

        if memchr(0, &chunk[..read]).is_some() {
            binary = true;
            break;
        }

        let mut cut = read;
        for idx in memchr_iter(b'\n', &chunk[..read]) {
            lines += 1;
            if lines >= PREVIEW_MAX_LINES {
                cut = idx + 1;
                truncated = true;
                break;
            }
        }
        buffer.extend_from_slice(&chunk[..cut]);

        if truncated {
            break;
        }

        if read < to_read {
            break;
        }
    }

    let text = String::from_utf8_lossy(&buffer).to_string();
    Some(PreviewResult { generation, text, truncated, binary, error: None })
}
