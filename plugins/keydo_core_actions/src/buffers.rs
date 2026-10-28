use std::convert::Infallible;
use std::path::PathBuf;
use std::str::FromStr;

use clap::Args;
use clap::Parser;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::open_buffer_from_url_at;
use keydo_core::plugin::deps::anyhow;
use keydo_core::plugin::deps::anyhow::Context as _;
use keydo_core::register_action;
use serde::Deserialize;
use serde::Serialize;
use url::Url;

use crate::CoreActionsPlugin;

pub struct OpenFile;

/// A 1-based file position. `column` defaults to 1 (start of line) when omitted.
#[derive(Debug, Clone, Copy, Args, Serialize, Deserialize)]
#[group(requires = "line", multiple = true)]
pub struct FilePosition {
    #[arg(long, default_value_t = 0)]
    pub line: usize,
    #[arg(long)]
    pub column: Option<usize>,
}

#[derive(Debug, Clone, Parser, Serialize, Deserialize)]
pub struct OpenFileArgs {
    pub path: PathBuf,
    #[command(flatten)]
    pub position: Option<FilePosition>,
}

impl FromStr for OpenFileArgs {
    type Err = Infallible;

    /// Parses `path[:LINE[:COLUMN]]`. LINE and COLUMN are 1-based; `0` is clamped to `1`
    /// (the start of the line / column), matching Helix, so `foo:42:0` opens line 42, column 1
    /// of `foo`. A non-numeric trailing segment is treated as literal path text, so `foo:bar:42`
    /// opens line 42 of `foo:bar`. Always succeeds — the entire input is at worst a path with no
    /// position.
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut remaining = input;
        let mut nums: Vec<usize> = Vec::new();
        while nums.len() < 2 {
            let Some(idx) = remaining.rfind(':') else { break };
            let suffix = &remaining[idx + 1..];
            let Ok(n) = suffix.parse::<usize>() else { break };
            nums.push(n.max(1));
            remaining = &remaining[..idx];
        }
        let (path_text, position) = match nums.as_slice() {
            [] => (input, None),
            [line] => (remaining, Some(FilePosition { line: *line, column: None })),
            [col, line] => (remaining, Some(FilePosition { line: *line, column: Some(*col) })),
            _ => unreachable!(),
        };
        Ok(Self { path: PathBuf::from(path_text), position })
    }
}

impl KeydoAction for OpenFile {
    const ID: &'static str = "keydo_core_actions.open_file";
    const TITLE: &'static str = "Open File";
    const DESCRIPTION: &'static str = "Open a file path or file:// URL in the current window.";
    const CATEGORY: &'static str = "Core";
    type Params = ParsedActionParams<OpenFileArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(OpenFile, open_file);

fn open_file(
    params: &ParsedActionParams<OpenFileArgs>,
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> PluginActionResult {
    let url = parse_open_url(&params.params)?;
    let (line, column) = match params.params.position {
        Some(pos) => (Some(pos.line), pos.column),
        None => (None, None),
    };
    open_buffer_from_url_at(ctx, url, line, column)?;
    Ok(PluginActionOutcome::Done)
}

fn parse_open_url(params: &OpenFileArgs) -> anyhow::Result<Url> {
    let absolute = std::path::absolute(&params.path)
        .context("Failed to create absolute path for open file")?;
    Url::from_file_path(absolute).map_err(|_| anyhow::anyhow!("Invalid file path for URL"))
}

pub struct ShowBuffer;

#[derive(Debug, Clone, Parser, Serialize, Deserialize)]
pub struct ShowBufferArgs {
    pub buffer_id: BufferId,
}

impl KeydoAction for ShowBuffer {
    const ID: &'static str = "keydo_core_actions.show_buffer";
    const TITLE: &'static str = "Show Buffer";
    const DESCRIPTION: &'static str = "Show an open buffer in the current window.";
    const CATEGORY: &'static str = "Core";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<ShowBufferArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(ShowBuffer, show_buffer);

fn show_buffer(
    params: &ParsedActionParams<ShowBufferArgs>,
    ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> PluginActionResult {
    let buffer_id = params.params.buffer_id;
    let handle = ctx
        .buffers()
        .lease(buffer_id)
        .with_context(|| format!("Buffer {buffer_id} is not open"))?;
    let mut window = ctx.current_window().context("No window to show the buffer in")?;
    window.set_active_buffer(handle);
    Ok(PluginActionOutcome::Done)
}
