use std::convert::Infallible;
use std::path::Path;
use std::path::PathBuf;
use std::str::FromStr;

use anyhow::Context as _;
use clap::Args;
use clap::Parser;
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferLifetime;
use keydo_core::buffer::shared::SharedBuffer;
use keydo_core::buffer::store::BufferHandle;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::buffers::open_buffer_from_url_at;
use keydo_core::register_action;
use keydo_jump_list::Location;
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

impl Action for OpenFile {
    const ID: &'static str = "keydo_core_actions.open_file";
    const TITLE: &'static str = "Open File";
    const DESCRIPTION: &'static str = "Open a file path or file:// URL in the current window.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ClapParams<OpenFileArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(OpenFile, open_file);

fn open_file(
    _: &mut CoreActionsPlugin,
    params: &ClapParams<OpenFileArgs>,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    open_at(ctx, params)
}

pub(crate) fn open_at(ctx: &mut CtxMut<'_, InWindow>, params: &OpenFileArgs) -> anyhow::Result<()> {
    let url = parse_open_url(params)?;
    let (line, column) = match params.position {
        Some(pos) => (Some(pos.line), pos.column),
        None => (None, None),
    };
    let here = Location::main(ctx.read_only());
    let handle = open_buffer_from_url_at(ctx, url, line, column)?;
    if let Some(here) = here
        && (here.buffer != handle.id() || line.is_some())
    {
        keydo_jump_list::push(ctx, here);
    }
    Ok(())
}

fn parse_open_url(params: &OpenFileArgs) -> anyhow::Result<Url> {
    let absolute = std::path::absolute(&params.path)
        .context("Could not create absolute path for open file")?;
    Url::from_file_path(absolute)
        .map_err(|_| anyhow::anyhow!("Could not make a URL of the file path"))
}

pub struct NewScratchBuffer;

impl Action for NewScratchBuffer {
    const ID: &'static str = "keydo_core_actions.new_scratch_buffer";
    const TITLE: &'static str = "New Scratch Buffer";
    const DESCRIPTION: &'static str = "Open an empty buffer in memory in the current window.";
    const CATEGORY: &'static str = "Buffers";
    type Params = ();
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(NewScratchBuffer, new_scratch_buffer);

fn new_scratch_buffer(
    _: &mut CoreActionsPlugin,
    _: &(),
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let handle = ctx.insert_buffer(Buffer::builder().scratch("scratch").build()?);
    activate_buffer(ctx, handle);
    Ok(())
}

pub struct GotoBuffer;

#[derive(Debug, Clone, Parser, Serialize, Deserialize)]
pub struct GotoBufferArgs {
    pub buffer_id: BufferId,
}

impl Action for GotoBuffer {
    const ID: &'static str = "keydo_core_actions.goto_buffer";
    const TITLE: &'static str = "Go to Buffer";
    const DESCRIPTION: &'static str = "Show an open buffer in the current window.";
    const CATEGORY: &'static str = "Buffers";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<GotoBufferArgs>;
    type Target = PluginTarget<CoreActionsPlugin>;
}

register_action!(GotoBuffer, show_buffer);

fn show_buffer(
    _: &mut CoreActionsPlugin,
    params: &ClapParams<GotoBufferArgs>,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    let buffer_id = params.buffer_id;
    let handle = ctx
        .buffers()
        .lease(buffer_id)
        .with_context(|| format!("Buffer {buffer_id} is not open"))?;
    activate_buffer(ctx, handle);
    Ok(())
}

/// Those of `buffers` that stay open until closed, named from `root` and ordered by name.
pub fn listed_buffers(buffers: Vec<SharedBuffer>, root: &Path) -> Vec<(String, SharedBuffer)> {
    let mut listed: Vec<(String, BufferId, SharedBuffer)> = buffers
        .into_iter()
        .filter_map(|shared| {
            let buffer = shared.read();
            let is_listed = buffer.lifetime() == BufferLifetime::UntilRemoved;
            let named =
                is_listed.then(|| (buffer.source().display_name(root).into_owned(), buffer.id()));
            drop(buffer);
            named.map(|(name, id)| (name, id, shared))
        })
        .collect();
    listed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    listed.into_iter().map(|(name, _, buffer)| (name, buffer)).collect()
}

pub(crate) fn activate_buffer(ctx: &mut CtxMut<'_, InWindow>, handle: BufferHandle) {
    let here = Location::main(ctx.read_only());
    let buffer_id = handle.id();
    ctx.set_active_buffer(handle);
    if let Some(here) = here
        && here.buffer != buffer_id
    {
        keydo_jump_list::push(ctx, here);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keydo_core::buffer::core::BufferSource;
    use keydo_core::buffer::events::BufferOpened;
    use keydo_core::config::EditorConfig;
    use keydo_core::test::engine;
    use keydo_core::test::engine::NoopDispatchSink;
    use keydo_core::test::engine::Recorder;
    use keydo_core::test::engine::Stage;
    use keydo_jump_list::list::JumpList;
    use ropey::Rope;

    use super::*;

    fn memory(name: &str) -> Buffer {
        Buffer::from_rope_with_source(
            BufferSource::Memory { name: name.into() },
            Rope::from_str("text\n"),
            None,
        )
    }

    /// Shows `buffer_id` in a stage, returning how many jumps that made.
    fn jumps_after_showing(stage: &mut Stage, buffer_id: BufferId) -> usize {
        let params = ClapParams::new(GotoBufferArgs { buffer_id });
        stage
            .handle(|ctx| show_buffer(&mut CoreActionsPlugin, &params, ctx))
            .expect("the buffer shows");
        let extensions = stage.window().read_extensions().expect("unlocked");
        extensions.get::<JumpList>().map_or(0, JumpList::len)
    }

    fn stage() -> Stage {
        Stage::new(
            engine::env(EditorConfig::default()),
            memory("shown"),
            Arc::new(NoopDispatchSink),
        )
    }

    #[test]
    fn a_new_scratch_buffer_is_empty_and_keeps_the_previous_buffer_open() {
        let events = Arc::new(Recorder::default());
        let mut stage =
            Stage::new(engine::env(EditorConfig::default()), memory("shown"), events.clone());
        let previous = stage.buffer().id();
        stage.handle(|ctx| new_scratch_buffer(&mut CoreActionsPlugin, &(), ctx)).unwrap();

        let id = stage.window().active_buffer_id().unwrap();
        assert_ne!(id, previous);
        assert_eq!(events.take_events::<BufferOpened>(), [id]);
        let scratch = stage.env().buffers().get(id).unwrap();
        assert!(matches!(scratch.read().source(), BufferSource::Memory { .. }));
        assert_eq!(scratch.read().rope().len_chars(), 0);
        assert!(!scratch.read().is_modified());
        assert!(stage.env().buffers().contains(previous));
        let extensions = stage.window().read_extensions().unwrap();
        assert_eq!(extensions.get::<JumpList>().unwrap().len(), 1);
    }

    #[test]
    fn showing_another_buffer_records_a_jump() {
        let mut stage = stage();
        let other = engine::insert(stage.env().buffers(), memory("other"));

        assert_eq!(jumps_after_showing(&mut stage, other.id()), 1);
    }

    #[test]
    fn showing_the_shown_buffer_records_nothing() {
        let mut stage = stage();
        let shown = stage.buffer().id();

        assert_eq!(jumps_after_showing(&mut stage, shown), 0);
    }
}
