use keydo_server_common::BufferId;
use ropey::Rope;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;
use tokio::fs::{self};
use tokio::io;
use url::Url;

#[derive(Debug, Snafu)]
pub enum BufferError {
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

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

pub struct Buffer {
    pub id: BufferId,
    pub url: Url,
    pub rope: Rope,
    pub exists: bool,
}

impl Buffer {
    pub async fn new_from_url(url: Url) -> Result<Self, BufferError> {
        let id: u64 = rand::random();

        let path = url.to_file_path().map_err(|_| BufferError::ConvertingURLToFilePath {
            location: location!(),
            url: url.clone(),
        })?;
        let (exists, rope) = match fs::read_to_string(path).await {
            Ok(res) => (true, Rope::from_str(&res)),
            Err(e) => {
                if matches!(e.kind(), io::ErrorKind::NotFound) {
                    (true, Rope::new())
                } else {
                    return Err(e).with_context(|_| ReadingFileSnafu { url: url.clone() });
                }
            }
        };

        Ok(Self { id, url, rope, exists })
    }
}
