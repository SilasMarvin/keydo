//! The log format and file the server and `kdc` share.

use std::fmt;
use std::fs;
use std::path::Path;

use tracing_subscriber::fmt::format::Format;
use tracing_subscriber::fmt::format::FormatEvent;
use tracing_subscriber::fmt::format::FormatFields;
use tracing_subscriber::registry::LookupSpan;

/// Formats each event as `tracing`'s default does, prefixed with `[component]`, so the server
/// and client lines in a shared log can be told apart.
pub struct ComponentFormatter {
    component: &'static str,
    inner: Format,
}

impl ComponentFormatter {
    /// A formatter prefixing each line with `[component]`.
    #[must_use]
    pub fn new(component: &'static str) -> Self {
        Self { component, inner: Format::default() }
    }
}

impl<S, N> FormatEvent<S, N> for ComponentFormatter
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &tracing_subscriber::fmt::FmtContext<'_, S, N>,
        mut writer: tracing_subscriber::fmt::format::Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> fmt::Result {
        write!(writer, "[{}] ", self.component)?;
        self.inner.format_event(ctx, writer, event)
    }
}

/// Opens `path` to append to, making its directory first.
pub fn open_log_file(path: &Path) -> Result<fs::File, std::io::Error> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::OpenOptions::new().create(true).append(true).open(path)
}
