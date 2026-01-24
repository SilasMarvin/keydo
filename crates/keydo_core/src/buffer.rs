use std::fs;
use std::io;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use ahash::AHashMap;
use encoding_rs as encoding;
use parking_lot::RwLock;
use ropey::Rope;
use ropey::RopeBuilder;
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
    #[snafu(display("Path must be a regular file: {path:?}"))]
    IrregularFile {
        #[snafu(implicit)]
        location: snafu::Location,
        path: PathBuf,
    },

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
    pub encoding: &'static encoding::Encoding,
    pub has_bom: bool,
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
        if let Ok(metadata) = fs::metadata(&path) {
            if !metadata.is_file() {
                return IrregularFileSnafu { path }.fail();
            }
        }

        let (exists, rope, encoding, has_bom) = match fs::File::open(&path) {
            Ok(mut file) => {
                let (rope, info) = from_reader(&mut file, None)
                    .with_context(|_| ReadingFileSnafu { url: self.url.clone() })?;
                (true, rope, info.encoding, info.has_bom)
            }
            Err(e) => {
                if matches!(e.kind(), io::ErrorKind::NotFound) {
                    (false, Rope::new(), encoding::UTF_8, false)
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

        Ok(Buffer {
            id,
            url: self.url,
            rope,
            line_ending,
            exists,
            last_saved_time,
            encoding,
            has_bom,
            language,
        })
    }
}

impl Buffer {
    pub fn builder<'a>(url: Url) -> BufferBuilder<'a> {
        BufferBuilder { url, loader: None }
    }
}

const BUF_SIZE: usize = 8192;

struct EncodingInfo {
    encoding: &'static encoding::Encoding,
    has_bom: bool,
}

/// Reads the first chunk from a Reader into the given buffer
/// and detects the encoding.
///
/// By default, the encoding of the text is auto-detected by
/// `encoding_rs` for_bom, and if it fails, from `chardetng`
/// crate which requires sample data from the reader.
/// As a manual override to this auto-detection is possible, the
/// same data is read into `buf` to ensure symmetry in the upcoming
/// loop.
fn read_and_detect_encoding<R: Read + ?Sized>(
    reader: &mut R,
    encoding_override: Option<&'static encoding::Encoding>,
    buf: &mut [u8],
) -> Result<(EncodingInfo, encoding::Decoder, usize), io::Error> {
    let read = reader.read(buf)?;
    let is_empty = read == 0;
    let (encoding, has_bom) = encoding_override
        .map(|enc| (enc, false))
        .or_else(|| encoding::Encoding::for_bom(buf).map(|(enc, _)| (enc, true)))
        .unwrap_or_else(|| {
            let mut detector = chardetng::EncodingDetector::new();
            detector.feed(buf, is_empty);
            (detector.guess(None, true), false)
        });
    Ok((EncodingInfo { encoding, has_bom }, encoding.new_decoder(), read))
}

/// Decodes a stream of bytes into UTF-8, returning a `Rope` and the
/// encoding it was decoded as with BOM information. The optional `encoding`
/// parameter can be used to override encoding auto-detection.
fn from_reader<R: Read + ?Sized>(
    reader: &mut R,
    encoding_override: Option<&'static encoding::Encoding>,
) -> Result<(Rope, EncodingInfo), io::Error> {
    let mut buf = [0u8; BUF_SIZE];
    let mut buf_out = [0u8; BUF_SIZE];
    let mut builder = RopeBuilder::new();

    let (info, mut decoder, read) = read_and_detect_encoding(reader, encoding_override, &mut buf)?;
    let mut slice = &buf[..read];
    let mut is_empty = read == 0;

    let buf_str = unsafe { std::str::from_utf8_unchecked_mut(&mut buf_out[..]) };
    let mut total_written = 0usize;
    loop {
        let mut total_read = 0usize;

        loop {
            let (result, read, written, ..) = decoder.decode_to_str(
                &slice[total_read..],
                &mut buf_str[total_written..],
                is_empty,
            );

            total_read += read;
            total_written += written;
            match result {
                encoding::CoderResult::InputEmpty => {
                    break;
                }
                encoding::CoderResult::OutputFull => {
                    builder.append(&buf_str[..total_written]);
                    total_written = 0;
                }
            }
        }

        if is_empty {
            reader.read(&mut buf)?;
            builder.append(&buf_str[..total_written]);
            break;
        }

        let read = reader.read(&mut buf)?;
        slice = &buf[..read];
        is_empty = read == 0;
    }

    Ok((builder.finish(), info))
}
