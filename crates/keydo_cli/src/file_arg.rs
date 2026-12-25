use std::convert::Infallible;
use std::path::PathBuf;
use std::str::FromStr;

use shlex::QuoteError;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;

#[derive(Debug, Snafu)]
pub enum OpenCommandError {
    #[snafu(display("The path is not valid UTF-8"))]
    NotUtf8,

    #[snafu(display("Could not quote the path"))]
    Quote { source: QuoteError },
}

/// A file to open, given as `path[:LINE[:COLUMN]]`. LINE and COLUMN are 1-based.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileArg {
    pub path: PathBuf,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl FileArg {
    /// The command line of the action that opens this file, `OpenFile` in `keydo_core_actions`.
    pub fn open_command(&self) -> Result<String, OpenCommandError> {
        let path = self.path.to_str().context(NotUtf8Snafu)?;
        let mut command = "keydo_core_actions.open_file".to_string();
        if let Some(line) = self.line {
            command.push_str(&format!(" --line {line}"));
        }
        if let Some(column) = self.column {
            command.push_str(&format!(" --column {column}"));
        }
        command.push_str(" -- ");
        command.push_str(&shlex::try_quote(path).context(QuoteSnafu)?);
        Ok(command)
    }
}

impl FromStr for FileArg {
    type Err = Infallible;

    /// A LINE or COLUMN of `0` is clamped to `1`, matching Helix, so `foo:42:0` opens line 42,
    /// column 1 of `foo`. A non-numeric trailing segment is treated as literal path text, so
    /// `foo:bar:42` opens line 42 of `foo:bar`. Always succeeds: the entire input is at worst a
    /// path with no position.
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut path = input;
        let mut numbers = Vec::new();
        while numbers.len() < 2
            && let Some((rest, suffix)) = path.rsplit_once(':')
            && let Ok(number) = suffix.parse::<usize>()
        {
            numbers.push(number.max(1));
            path = rest;
        }
        // Read from the end, so the line is the last number found.
        let line = numbers.pop();
        let column = numbers.pop();
        Ok(Self { path: PathBuf::from(path), line, column })
    }
}

#[cfg(test)]
mod tests;
