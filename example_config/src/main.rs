use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_buffer_list::BufferListPlugin;
use keydo_buffer_search::BufferSearchPlugin;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::action::ActionRequest;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::context::ExecutionContext;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_core::multiplexer::MultiplexerResult;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow::Context;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::tui::widget::ViewContext;
use keydo_core_actions::CloseWindowArgs;
use keydo_core_actions::CoreActionsPlugin;
use keydo_core_actions::SaveBuffer;
use keydo_core_actions::settings::SetSoftWrap;
use keydo_core_actions::settings::Switch;
use keydo_file_search::FileSearchPlugin;
use keydo_git::BaseArgs;
use keydo_git::GitPlugin;
use keydo_git::OpenChangedFiles;
use keydo_git::OpenHunks;
use keydo_helix_movement::EditorInsert;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_helix_movement::actions::modes::ExitInsertMode;
use keydo_jump_list::JumpListPlugin;
use keydo_line_numbers::LineNumberConfig;
use keydo_line_numbers::LineNumberPlugin;
use keydo_line_numbers::RelativeConfig;
use keydo_line_numbers::RelativeCurrentLine;
use keydo_live_grep::LiveGrepPlugin;
use keydo_lsp::LspPlugin;
use keydo_notification_toast::NotificationToastPlugin;
use keydo_splash::Splash;
use keydo_splash::build_splash_factory;
use keydo_status_line::Segment;
use keydo_status_line::StatusLinePlugin;
use keydo_status_line::cursor_readout;
use keydo_status_line::file_name_text;
use keydo_status_line::mode_text;
use keydo_status_line::modified_flag;
use keydo_status_line::pending_keys_text;
use keydo_theme_picker::ThemePickerPlugin;

#[tokio::main]
async fn main() -> Result<(), Error> {
    build_editor()?.run().await
}

fn build_editor() -> Result<Keydo, Error> {
    //////////////////////////////////////////////////////////
    // Global Config
    //////////////////////////////////////////////////////////
    let config = GlobalConfig {
        editor_movement: Arc::new(HelixMovementFactory),
        editor: EditorConfig::default(),
        leader: KeySequence::char(' '),
        multiplexer: detect_multiplexer()?,
        theme: ThemeConfig::default(),
    };

    //////////////////////////////////////////////////////////
    // Editor + Plugins
    //////////////////////////////////////////////////////////
    let mut builder = Keydo::builder(config, LoggingConfig::from_env());
    builder.add_plugin(CoreActionsPlugin::new())?;

    builder.add_plugin(HelixMovementPlugin)?;
    builder.add_plugin(JumpListPlugin)?;

    // Helix-style buffer search. Installs its own default layer binding `/`, `?`
    // (open the search prompt) and `n`/`N` (next/prev match; extend in select
    // mode), so nothing is needed in the user keymap section below.
    builder.add_plugin(BufferSearchPlugin)?;

    builder.add_plugin(GitPlugin::new())?;
    builder.add_plugin(LspPlugin::new())?;

    let toast = NotificationToastPlugin::new(Duration::from_secs(3), 3);
    builder.add_plugin(toast)?;
    builder.add_plugin(SavedToastPlugin)?;

    let file_search = FileSearchPlugin::new();
    builder.add_plugin(file_search)?;
    builder.add_plugin(BufferListPlugin::new())?;
    builder.add_plugin(ThemePickerPlugin::new())?;

    let live_grep = LiveGrepPlugin::new();
    builder.add_plugin(live_grep)?;

    let command_palette = CommandPalettePlugin::new();
    builder.add_plugin(command_palette)?;

    let line_numbers = LineNumberPlugin::new(LineNumberConfig::Hybrid {
        relative: RelativeConfig {
            // TODO: Should ModeId just be a TypeAlias so we don't have to call .into()
            // Is there an even better way to do this?
            //
            // Relative numbers everywhere except while inserting.
            enabled_modes: Vec::new(),
            disabled_modes: vec![EditorInsert::ID.into()],
            current_line: RelativeCurrentLine::Absolute,
        },
        show_on_virtual: false,
        show_on_wrapped: false,
    });
    builder.add_plugin(line_numbers)?;

    // Set a fun splash screen -- see it by running: `kdc` with no file to open
    //
    // TODO: Create a configure splash helper that:
    // 1. Builds the spash factory with the appropriate actions shown
    // 2. Sets the appropriate keybindings
    builder.set_splash_factory(build_splash_factory);

    //////////////////////////////////////////////////////////
    // StatusLine
    //////////////////////////////////////////////////////////

    // Basic version: the shipped default. Uncomment to use it as-is.
    //
    // let sb = StatusLinePlugin::default().right(keydo_git::branch());
    // builder.add_plugin(sb)?;

    // Fancy version
    builder.add_plugin(fancy_status_line())?;

    //////////////////////////////////////////////////////////
    // Keymaps
    //////////////////////////////////////////////////////////
    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);

    // Splash
    layer.bind::<Splash>().action::<keydo_file_search::OpenFileSearch>().keys("f");
    layer.bind::<Splash>().action::<keydo_live_grep::OpenLiveGrep>().keys("/");
    layer.bind::<Splash>().action::<keydo_command_palette::OpenCommandPalette>().keys(":");
    layer
        .bind::<Splash>()
        .action_with_payload::<OpenChangedFiles, _>(BaseArgs::default())
        .keys("s");
    layer
        .bind::<Splash>()
        .func(|ctx| {
            let mut command = Command::new("yazi");
            command.env("KEYDO_YAZI_CONTEXT", "picker");
            command.run_in_pane(ctx, LaunchMode::Float)?;
            Ok(())
        })
        .keys("e");
    layer
        .bind::<Splash>()
        .action_with_payload::<keydo_core_actions::CloseWindow, CloseWindowArgs>(CloseWindowArgs {
            window_id: None,
        })
        .keys("q");

    //////////////////////////////////////////////////////////
    // Save
    //////////////////////////////////////////////////////////
    layer
        .bind::<EditorInsert>()
        .func(|ctx| {
            let window_id = ctx.current_window_id().context("j k runs in a window")?;
            let requests = [
                ActionRequest::typed_widget::<ExitInsertMode, _>(())?,
                ActionRequest::typed_widget::<SaveBuffer, _>(())?,
            ];
            for request in requests {
                if let Some(invocation) = request.resolve(ctx.action_registry())? {
                    ctx.dispatch().dispatch_action_to(window_id, invocation);
                }
            }
            Ok(())
        })
        .keys("j k");

    //////////////////////////////////////////////////////////
    // Close
    //////////////////////////////////////////////////////////
    //
    // TODO: Allow .action when the payload implements Default
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<keydo_core_actions::CloseWindow, CloseWindowArgs>(CloseWindowArgs {
            window_id: None,
        })
        .keys("Ctrl+q");

    //////////////////////////////////////////////////////////
    // Keymaps: Editor UI
    //////////////////////////////////////////////////////////
    layer
        .bind::<EditorNormal>()
        .func(|ctx| {
            let mut command = Command::new("yazi");
            command.env("KEYDO_YAZI_CONTEXT", "picker");
            command.run_in_pane(ctx, LaunchMode::Float)?;
            Ok(())
        })
        .keys("Leader e");

    layer.bind::<EditorNormal>().action::<keydo_file_search::OpenFileSearch>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<keydo_buffer_list::OpenBufferList>().keys("Leader b");
    layer.bind::<EditorNormal>().action::<keydo_theme_picker::OpenThemePicker>().keys("Leader t");
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<SetSoftWrap, _>(Switch::Toggle)
        .keys("Leader w");
    layer.bind::<EditorNormal>().action::<keydo_live_grep::OpenLiveGrep>().keys("Leader /");
    layer.bind::<EditorNormal>().action::<keydo_command_palette::OpenCommandPalette>().keys(":");

    layer
        .bind::<EditorNormal>()
        .func(|ctx| {
            let buffer_id = ctx
                .current_window()
                .and_then(|window| window.active_buffer_id())
                .context("Getting active buffer id")?;
            let buffer_arc = ctx.buffers().get(buffer_id).context("Getting active buffer")?;
            let buffer = buffer_arc.read();
            let name = match &buffer.source {
                BufferSource::File { path, .. } => {
                    path.to_str().context("Invalid path")?.to_string()
                }
                BufferSource::Memory { .. } => return Ok(()),
            };
            keydo_clipboard::write_to_system_clipboard(
                name,
                ctx,
                keydo_clipboard::ClipboardTarget::System,
            );
            Ok(())
        })
        .keys("Leader p");

    //////////////////////////////////////////////////////////
    // Keymaps: Git
    //////////////////////////////////////////////////////////
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<OpenChangedFiles, BaseArgs>(BaseArgs {
            base: "branch:main".to_string(),
        })
        .keys("Leader g m s");
    layer
        .bind::<EditorNormal>()
        .action_with_payload::<OpenHunks, BaseArgs>(BaseArgs { base: "branch:main".to_string() })
        .keys("Leader g m h");

    // Movement bindings (hjkl, words, gotos, insert mode, ...) come from the
    // helix movement plugin's default layer; rebind any of them here to
    // override.

    builder.build()
}

//////////////////////////////////////////////////////////
// Multiplexer detection
//////////////////////////////////////////////////////////

const ZELLIJ_FLOAT: CommandTemplate = CommandTemplate {
    program: "zellij",
    args: &[
        "run", "-f", "-c", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%", "--name",
        "keydo", "--", "bash", "-c", "{script}",
    ],
};
const ZELLIJ_NEW_PANE: CommandTemplate = CommandTemplate {
    program: "zellij",
    args: &["run", "-c", "--name", "keydo", "--", "bash", "-c", "{script}"],
};
const TMUX_FLOAT: CommandTemplate = CommandTemplate {
    program: "tmux",
    args: &["display-popup", "-E", "-w", "90%", "-h", "90%", "bash -c {script_sh}"],
};
const TMUX_NEW_PANE: CommandTemplate =
    CommandTemplate { program: "tmux", args: &["split-window", "bash -c {script_sh}"] };
// `rex do` reads a first argument containing `/` as a script path, so pass the script in env.
const REX_FLOAT: CommandTemplate = CommandTemplate {
    program: "env",
    args: &["KEYDO_SCRIPT={script}", "rex", "--autostart=false", "do", "-e", REX_FLOAT_LUA],
};
const REX_FLOAT_LUA: &str = r#"
local block = assert(rex.session.describe_block { block_id = rex.block_id }).block
assert(rex.session.new_layer {
    window_id = block.window_id,
    bounds = { 0.05, 0.05, 0.90, 0.90 },
    focus = true,
    layout = rex.layout.block {
        flavor = "com.superlogical.terminal.shell",
        options = {
            command = { "bash", "-c", os.getenv("KEYDO_SCRIPT") },
            -- The login shell Rex starts can have a narrower PATH than keydo.
            env = { PATH = os.getenv("PATH") },
        },
    },
})
"#;
const REX_NEW_PANE: CommandTemplate = CommandTemplate {
    program: "rex",
    args: &["--autostart=false", "split", "--env", "PATH", "--", "bash", "-c", "{script}"],
};

/// Picks pane templates from the environment of the `kdc` that started the server, else zellij.
fn detect_multiplexer() -> MultiplexerResult<MultiplexerConfig> {
    if std::env::var_os("ZELLIJ").is_some() {
        MultiplexerConfig::new(ZELLIJ_FLOAT, ZELLIJ_NEW_PANE)
    } else if std::env::var_os("TMUX").is_some() {
        MultiplexerConfig::new(TMUX_FLOAT, TMUX_NEW_PANE)
    } else if std::env::var_os("REX_BLOCK").is_some() {
        MultiplexerConfig::new(REX_FLOAT, REX_NEW_PANE)
    } else {
        MultiplexerConfig::new(ZELLIJ_FLOAT, ZELLIJ_NEW_PANE)
    }
}

/// Toasts each file as it is saved.
struct SavedToastPlugin;

impl Plugin for SavedToastPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<SavedBuffer>().call(Self::on_saved);
        Ok(())
    }
}

impl SavedToastPlugin {
    fn on_saved(&mut self, buffer_id: &BufferId, ctx: &mut dyn ExecutionContext) -> PluginResult {
        let Some(buffer) = ctx.buffers().get(*buffer_id) else { return Ok(()) };
        let buffer = buffer.read();
        let BufferSource::File { path, .. } = &buffer.source else { return Ok(()) };
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        let notice = Notification::info(format!("Saved {name}"));
        ctx.dispatch().dispatch_event::<UserNotification>(notice);
        Ok(())
    }
}

//////////////////////////////////////////////////////////
// Status line: my fancy powerline build
//////////////////////////////////////////////////////////

const SEP_RIGHT: &str = "";
const SEP_LEFT: &str = "";
const GIT_ICON: &str = "";
const ERROR_ICON: &str = "";
const WARNING_ICON: &str = "";
const INFO_ICON: &str = "";
const HINT_ICON: &str = "";

/// Minimum width reserved for the `row:col` readout so its powerline wedge stays
/// put as the digit count changes, rather than jittering on every cursor move.
/// Short values get ≈2–3 spaces of left padding.
const POSITION_WIDTH: usize = 6;

/// The mode block's style, resolved from the theme
fn mode_style(ctx: &ViewContext<'_>) -> Style {
    let theme = ctx.runtime().theme();
    let scope = format!("ui.statusline.mode.{}", mode_text(ctx).to_lowercase());
    theme
        .try_get_exact(&scope)
        .or_else(|| theme.try_get_exact("ui.statusline.mode"))
        .unwrap_or_default()
}

/// A powerline separator glyph that carries `block`'s background as its
/// foreground over `behind`'s background — the trick that makes the wedge read
/// as a continuation of the block it borders.
fn separator(glyph: &'static str, block: Style, behind: Style) -> Span<'static> {
    Span::styled(glyph, Style { fg: block.bg, bg: behind.bg, ..Style::default() })
}

/// The solid background painted across the whole bar: the theme's own status
/// line style, so the bar follows the theme like every other block.
fn bar_background(ctx: &ViewContext<'_>) -> Style {
    Style { bg: ctx.runtime().theme().get("ui.statusline").bg, ..Style::default() }
}

/// The accent used by the cursor blocks (as their background) and the branch
/// (as its text color): the background of `ui.statusline.mode`.
fn accent_style(ctx: &ViewContext<'_>) -> Style {
    ctx.runtime().theme().get("ui.statusline.mode")
}

fn fancy_status_line() -> StatusLinePlugin {
    let mode_block = Segment::new(|ctx| {
        let mode = mode_style(ctx);
        let section = ctx.runtime().theme().get("ui.statusline");
        let label = mode_text(ctx).to_uppercase();
        Some(Line::from(vec![
            Span::styled(format!(" {label} "), mode),
            separator(SEP_RIGHT, mode, section),
        ]))
    });

    let file_block = Segment::new(|ctx| {
        let section = ctx.runtime().theme().get("ui.statusline");
        let name = file_name_text(ctx).unwrap_or_else(|| "[no name]".to_string());
        let mark = if modified_flag(ctx) { " [+]" } else { "" };
        Some(Line::from(vec![
            Span::styled(format!(" {name}{mark} "), section),
            separator(SEP_RIGHT, section, Style::default()),
        ]))
    });

    // Branch: plain accent-colored text on the bar — no background block of its
    // own, so it reads as part of the black bar rather than a separate segment.
    let git_block = Segment::new(|ctx| {
        let branch = keydo_git::branch_text(ctx)?;
        // Same trick as `separator`: carry the accent's background as foreground.
        // If the theme sets none, `fg` stays unset and the text inherits the bar
        // rather than being forced to a reset color.
        let style = Style { fg: accent_style(ctx).bg, ..Style::default() };
        Some(Line::from(Span::styled(format!(" {GIT_ICON} {branch} "), style)))
    });

    // One count per severity, each in its own `diagnostic.*` color; nothing on a clean buffer.
    let diagnostics_block = Segment::new(|ctx| {
        let counts = keydo_lsp::diagnostic_counts(ctx);
        if counts.is_empty() {
            return None;
        }
        let theme = ctx.runtime().theme();
        let severity = |key: &str, fallback: Color| {
            // A theme may give `diagnostic.*` only an underline color; fall back to it for fg.
            let color = theme
                .try_get(key)
                .and_then(|style| style.fg.or(style.underline_color))
                .unwrap_or(fallback);
            Style::default().fg(color)
        };
        let mut spans: Vec<Span<'_>> = [
            (counts.errors, ERROR_ICON, "diagnostic.error", Color::Red),
            (counts.warnings, WARNING_ICON, "diagnostic.warning", Color::Yellow),
            (counts.infos, INFO_ICON, "diagnostic.info", Color::Blue),
            (counts.hints, HINT_ICON, "diagnostic.hint", Color::Cyan),
        ]
        .into_iter()
        .filter(|&(count, ..)| count > 0)
        .map(|(count, icon, key, fallback)| {
            Span::styled(format!(" {icon} {count}"), severity(key, fallback))
        })
        .collect();
        spans.push(Span::raw(" "));
        Some(Line::from(spans))
    });

    let keys = Segment::new(|ctx| {
        let keys = pending_keys_text(ctx);
        (!keys.is_empty())
            .then(|| Line::from(Span::styled(keys, ctx.runtime().theme().get("ui.text.muted"))))
    });

    // Cursor position: an accent block whose powerline wedge rises out of the
    // bar. `row:col` is right-aligned to a minimum width so the wedge stays put
    // as the digit count changes.
    let position_block = Segment::new(|ctx| {
        let accent = accent_style(ctx);
        let cursor = cursor_readout(ctx)?;
        let position = format!("{}:{}", cursor.row, cursor.col);
        let position = format!(" {position:>POSITION_WIDTH$} ");
        Some(Line::from(vec![
            separator(SEP_LEFT, accent, bar_background(ctx)),
            Span::styled(position, accent),
        ]))
    });

    // How far the cursor sits through the document. Continues the accent cap to
    // the far-right edge — no wedge between it and the position block, which
    // shares its background — so the two read as one block.
    let percent_block = Segment::new(|ctx| {
        let accent = accent_style(ctx);
        let percent = cursor_readout(ctx)?.position_percentage;
        Some(Line::from(Span::styled(format!("{percent:>3}% "), accent)))
    });

    StatusLinePlugin::new()
        .background(bar_background)
        .left(mode_block)
        .left(file_block)
        .center(keys)
        .right(diagnostics_block)
        .right(git_block)
        .right(position_block)
        .right(percent_block)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Registration smoke test: builds the full plugin set and compiles keymaps. Catches
    /// runtime-only failures — duplicate action IDs, a plugin action with no loaded owner,
    /// a malformed key binding — that `cargo check` cannot.
    #[test]
    fn editor_builds_with_all_plugins() {
        build_editor().expect("all plugins register and keymaps compile without conflict");
    }

    #[test]
    fn every_multiplexer_config_is_valid() {
        for (float, new_pane) in [
            (ZELLIJ_FLOAT, ZELLIJ_NEW_PANE),
            (TMUX_FLOAT, TMUX_NEW_PANE),
            (REX_FLOAT, REX_NEW_PANE),
        ] {
            MultiplexerConfig::new(float, new_pane).unwrap();
        }
    }
}
