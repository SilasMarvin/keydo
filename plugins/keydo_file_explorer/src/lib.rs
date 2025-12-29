use std::fs;
use std::process::Command;

use anyhow::Context as _;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::register_action;

const OPEN_SCRIPT: &str = include_str!("../scripts/keydo_file_explorer_open.sh");

pub struct FileExplorerOpen;

impl KeydoAction for FileExplorerOpen {
    const ID: &'static str = "keydo_file_explorer.open";
    const TITLE: &'static str = "Open File Explorer";
    const DESCRIPTION: &'static str = "Open the file explorer and open the selected file.";
    const CATEGORY: &'static str = "File Explorer";
    type Params = ();
    type Target = PluginTarget<FileExplorerPlugin>;
}

register_action!(FileExplorerOpen, FileExplorerPlugin::open);

pub struct FileExplorerPlugin;

impl FileExplorerPlugin {
    pub fn new() -> Self {
        Self
    }

    fn open(&mut self, _payload: &(), ctx: &mut PluginExecutionContext) -> PluginResult {
        let server_id = ctx.server_id();
        let window_id = ctx.window().window_id;

        tracing::info!("Launching file explorer for server {server_id}, window {window_id}");
        let log_path = ctx.server().logging.path.clone();
        let env = vec![
            ("KEYDO_SERVER_ID".to_string(), server_id.to_string()),
            ("KEYDO_WINDOW_ID".to_string(), window_id.to_string()),
            ("KEYDO_YAZI_CONTEXT".to_string(), "picker".to_string()),
            ("KEYDO_LOG_PATH".to_string(), log_path.display().to_string()),
        ];
        let mux_vars = keydo_core::multiplexer::CommandTemplateVars {
            script: OPEN_SCRIPT,
            env,
            server_id,
            window_id,
            log_path: &log_path,
        };
        let command = ctx.settings().multiplexer.render_float(&mux_vars)?;

        let output = Command::new(command.program)
            .args(&command.args)
            .output()
            .with_context(|| "Failed to run file explorer script")?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stdout.trim().is_empty() {
            tracing::info!("File explorer script stdout: {stdout}");
        }
        if !stderr.trim().is_empty() {
            tracing::info!("File explorer script stderr: {stderr}");
        }

        tracing::info!("File explorer script exited with status {}", output.status);

        if let Ok(logs) = fs::read_to_string(&log_path) {
            if !logs.trim().is_empty() {
                tracing::info!("File explorer script log: {logs}");
            }
        }
        if !output.status.success() {
            if !stdout.trim().is_empty() {
                tracing::error!("File explorer script stdout: {stdout}");
            }
            if !stderr.trim().is_empty() {
                tracing::error!("File explorer script stderr: {stderr}");
            }
            anyhow::bail!("File explorer script exited with status {}", output.status);
        }

        Ok(())
    }
}

impl Plugin for FileExplorerPlugin {
    fn setup(&mut self, _registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        Ok(())
    }
}
