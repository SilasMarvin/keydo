use std::fs;
use std::io;
use std::sync::Arc;
use std::time::SystemTime;

use ahash::AHashMap;
use parking_lot::RwLock;
use ropey::Rope;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;
use tree_house::Language;
use url::Url;

use crate::event::KeydoEvent;
use crate::line_ending::LineEnding;
use crate::line_ending::NATIVE_LINE_ENDING;
use crate::line_ending::auto_detect_line_ending;
use crate::syntax::Loader;
use crate::syntax::Syntax;
use crate::syntax::config::LanguageConfiguration;

pub type BufferId = u64;

/// A map of open buffers, keyed by their unique ID.
pub type BufferMap = AHashMap<BufferId, Arc<RwLock<Buffer>>>;

pub struct OpenedBuffer;

impl KeydoEvent for OpenedBuffer {
    type Payload = BufferId;
}

pub struct ChangedActiveBuffer;

impl KeydoEvent for ChangedActiveBuffer {
    type Payload = BufferId;
}

pub struct SavedBuffer;

impl KeydoEvent for SavedBuffer {
    type Payload = BufferId;
}

#[derive(Debug, Snafu)]
pub enum BufferBuilderError {
    #[snafu(display("Error reading file: {url:?} - {source:?}"))]
    ReadingFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        url: Url,
    },

    #[snafu(display("Error converting url: {url:?} to a local file path"))]
    ConvertingURLToFilePath {
        #[snafu(implicit)]
        location: snafu::Location,
        url: Url,
    },
}

pub struct Buffer {
    pub id: u64,
    pub url: Url,
    pub rope: Rope,
    pub line_ending: LineEnding,
    pub exists: bool,
    pub last_saved_time: Option<SystemTime>,
    pub language: Option<LanguageState>,
}

pub struct LanguageState {
    pub language: Language,
    pub config: Arc<LanguageConfiguration>,
    pub syntax: Option<Syntax>,
}

pub struct BufferBuilder<'a> {
    url: Url,
    loader: Option<&'a Loader>,
}

impl<'a> BufferBuilder<'a> {
    pub fn with_loader(mut self, loader: &'a Loader) -> Self {
        self.loader = Some(loader);
        self
    }

    pub fn build(self) -> Result<Buffer, BufferBuilderError> {
        let id: u64 = rand::random();

        let path =
            self.url.to_file_path().map_err(|_| BufferBuilderError::ConvertingURLToFilePath {
                location: location!(),
                url: self.url.clone(),
            })?;
        let (exists, rope) = match fs::read_to_string(path.clone()) {
            Ok(res) => (true, Rope::from_str(&res)),
            Err(e) => {
                if matches!(e.kind(), io::ErrorKind::NotFound) {
                    (false, Rope::new())
                } else {
                    return Err(e).with_context(|_| ReadingFileSnafu { url: self.url.clone() });
                }
            }
        };

        let line_ending = auto_detect_line_ending(&rope).unwrap_or(NATIVE_LINE_ENDING);

        let last_saved_time = if exists {
            fs::metadata(&path).ok().and_then(|meta| meta.modified().ok())
        } else {
            None
        };

        let language = self.loader.and_then(|loader| {
            let language = loader
                .language_for_filename(&path)
                .or_else(|| loader.language_for_shebang(rope.slice(..)))?;

            let syntax = match Syntax::new(rope.slice(..), language, loader) {
                Ok(syntax) => Some(syntax),
                Err(err) => {
                    tracing::error!("{err:?}");
                    None
                }
            };

            Some(LanguageState {
                language,
                config: Arc::clone(loader.language(language).config()),
                syntax,
            })
        });

        Ok(Buffer { id, url: self.url, rope, line_ending, exists, last_saved_time, language })
    }
}

impl Buffer {
    pub fn builder<'a>(url: Url) -> BufferBuilder<'a> {
        BufferBuilder { url, loader: None }
    }
}
