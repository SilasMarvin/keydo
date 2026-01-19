use std::path::PathBuf;

use clap::Parser;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::context::open_buffer_from_url;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::plugin::deps::anyhow;
use keydo_core::plugin::deps::anyhow::Context as _;
use keydo_core::register_action;
use serde::Deserialize;
use serde::Serialize;
use url::Url;

use crate::CoreActionsPlugin;

pub struct OpenFile;

#[derive(Debug, Parser, Serialize, Deserialize)]
pub struct OpenFileArgs {
    pub path: PathBuf,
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
    ctx: &mut PluginExecutionContext,
) -> PluginResult {
    let url = parse_open_url(&params.params)?;
    open_buffer_from_url(ctx, url)?;
    Ok(())
}

fn parse_open_url(params: &OpenFileArgs) -> anyhow::Result<Url> {
    let absolute = std::path::absolute(&params.path)
        .context("Failed to create absolute path for open file")?;
    Url::from_file_path(absolute).map_err(|_| anyhow::anyhow!("Invalid file path for URL"))
}
