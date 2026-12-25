//! The ids of windows, buffers and servers, and the error parsing one gives.

use std::error::Error;
use std::fmt;
use std::num::ParseIntError;
use std::str::FromStr;

use serde::Deserialize;
use serde::Serialize;

/// Which window this is among those its server has open.
///
/// It is shown and parsed as a decimal number, as in `kdc --window`, and serialized as one.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WindowId(u64);

impl WindowId {
    /// The window numbered `id`. The engine allocates window ids, so outside tests this names one
    /// it gave out.
    pub const fn new(id: u64) -> Self {
        Self(id)
    }
}

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for WindowId {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_id(s).map(Self)
    }
}

/// Which buffer this is among those its server has open.
///
/// It is shown and parsed as a decimal number, as in an action's arguments, and serialized as one.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BufferId(u64);

impl BufferId {
    /// The buffer numbered `id`. The engine allocates buffer ids, so outside tests this names one
    /// it gave out.
    pub const fn new(id: u64) -> Self {
        Self(id)
    }
}

impl fmt::Display for BufferId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for BufferId {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_id(s).map(Self)
    }
}

/// Which workspace server this is. `kdc` picks it, from the workspace's path unless `--server`
/// names one.
///
/// It is shown and parsed as a decimal number, as in `kdc --server`, and serialized as one.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ServerId(u64);

impl ServerId {
    /// The server numbered `id`.
    pub const fn new(id: u64) -> Self {
        Self(id)
    }
}

impl fmt::Display for ServerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for ServerId {
    type Err = ParseIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_id(s).map(Self)
    }
}

/// Text that is not a window, buffer or server id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseIdError {
    source: ParseIntError,
}

impl fmt::Display for ParseIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("The id is not a 64-bit unsigned number")
    }
}

impl Error for ParseIdError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.source)
    }
}

fn parse_id(s: &str) -> Result<u64, ParseIdError> {
    s.parse().map_err(|source| ParseIdError { source })
}

#[cfg(test)]
mod tests;
