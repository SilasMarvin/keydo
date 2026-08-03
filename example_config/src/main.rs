use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_buffer_search::BufferSearchPlugin;
use keydo_clipboard::ClipboardPlugin;
use keydo_clipboard::PasteFromClipboard;
use keydo_clipboard::YankToClipboard;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::LayerId;
use keydo_core::mode::Mode;
use keydo_core::multiplexer::CommandTemplate;
use keydo_core::multiplexer::MultiplexerConfig;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::tui::widget::RenderContext;
use keydo_core_actions::CloseWindowArgs;
use keydo_core_actions::CoreActionsPlugin;
use keydo_file_search::FileSearchPlugin;
use keydo_git::BaseArgs;
use keydo_git::GitPlugin;
use keydo_git::OpenChangedFiles;
use keydo_git::OpenHunks;
use keydo_helix_movement::EditorInsert;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::EditorSelect;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_line_numbers::LineNumberConfig;
use keydo_line_numbers::LineNumberPlugin;
use keydo_line_numbers::RelativeConfig;
use keydo_line_numbers::RelativeCurrentLine;
use keydo_live_grep::LiveGrepPlugin;
use keydo_notification_toast::NotificationToastPlugin;
use keydo_splash::Splash;
use keydo_splash::build_splash_factory;
use keydo_status_line::Segment;
use keydo_status_line::StatusLinePlugin;
use keydo_status_line::file_name_text;
use keydo_status_line::mode_text;
use keydo_status_line::pending_keys_text;

#[tokio::main]
async fn main() -> Result<(), Error> {
    build_editor()?.run().await
}

fn build_editor() -> Result<Keydo, Error> {
    //////////////////////////////////////////////////////////
    // Multiplexer Configuration
    //////////////////////////////////////////////////////////
    const ZELLIJ_FLOAT_ARGS: &[&str] = &[
        "run", "-f", "-c", "--width", "90%", "--height", "90%", "--x", "5%", "--y", "5%", "--name",
        "keydo", "--", "bash", "-c", "{script}",
    ];
    const ZELLIJ_NEW_WINDOW_ARGS: &[&str] =
        &["run", "-c", "--name", "keydo", "--", "bash", "-c", "{script}"];
    let zellij_multiplexer = MultiplexerConfig::new(
        CommandTemplate { program: "zellij", args: ZELLIJ_FLOAT_ARGS },
        CommandTemplate { program: "zellij", args: ZELLIJ_NEW_WINDOW_ARGS },
    )?;

    //////////////////////////////////////////////////////////
    // Global Config
    //////////////////////////////////////////////////////////
    let config = GlobalConfig {
        editor_movement: Arc::new(HelixMovementFactory),
        editor: EditorConfig::default(),
        leader: KeySequence::char(' '),
        multiplexer: zellij_multiplexer,
        theme: ThemeConfig::default(),
    };

    //////////////////////////////////////////////////////////
    // Editor + Plugins
    //////////////////////////////////////////////////////////
    let mut builder = Keydo::builder(config, LoggingConfig::from_env());
    builder.add_plugin(CoreActionsPlugin::new())?;

    builder.add_plugin(HelixMovementPlugin)?;

    // Helix-style buffer search. Installs its own default layer binding `/`, `?`
    // (open the search prompt) and `n`/`N` (next/prev match; extend in select
    // mode), so nothing is needed in the user keymap section below.
    builder.add_plugin(BufferSearchPlugin)?;

    builder.add_plugin(ClipboardPlugin::new())?;

    builder.add_plugin(GitPlugin::new())?;

    let toast = NotificationToastPlugin::new(Duration::from_secs(3), 3);
    builder.add_plugin(toast)?;

    let file_search = FileSearchPlugin::new();
    builder.add_plugin(file_search)?;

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

    //////////////////////////////////////////////////////////
    // Keymaps: Clipboard
    //////////////////////////////////////////////////////////
    layer.bind::<EditorNormal>().action::<YankToClipboard>().keys("Leader y");
    layer.bind::<EditorNormal>().action::<PasteFromClipboard>().keys("Leader p");
    layer.bind::<EditorSelect>().action::<YankToClipboard>().keys("Leader y");

    layer.bind::<EditorNormal>().action::<keydo_file_search::OpenFileSearch>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<keydo_live_grep::OpenLiveGrep>().keys("Leader /");
    layer.bind::<EditorNormal>().action::<keydo_command_palette::OpenCommandPalette>().keys(":");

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
// Status line: my fancy powerline build
//////////////////////////////////////////////////////////

const SEP_RIGHT: &str = "";
const SEP_LEFT: &str = "";
const GIT_ICON: &str = "";

/// The mode block's style, resolved from the theme
fn mode_style(ctx: &RenderContext<'_>) -> Style {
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
        Some(Line::from(vec![
            Span::styled(format!(" {name} "), section),
            separator(SEP_RIGHT, section, Style::default()),
        ]))
    });

    let git_block = Segment::new(|ctx| {
        let section = ctx.runtime().theme().get("ui.statusline");
        let branch = keydo_git::branch_text(ctx)?;
        Some(Line::from(vec![
            separator(SEP_LEFT, section, Style::default()),
            Span::styled(format!(" {GIT_ICON} {branch} "), section),
        ]))
    });

    let keys = Segment::new(|ctx| {
        let keys = pending_keys_text(ctx);
        (!keys.is_empty())
            .then(|| Line::from(Span::styled(keys, ctx.runtime().theme().get("ui.text.muted"))))
    });

    StatusLinePlugin::new().left(mode_block).left(file_block).center(keys).right(git_block)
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
}
