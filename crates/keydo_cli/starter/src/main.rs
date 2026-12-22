use std::sync::Arc;
use std::time::Duration;

use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_buffer_list::BufferListPlugin;
use keydo_buffer_list::OpenBufferList;
use keydo_buffer_search::BufferSearchPlugin;
use keydo_command_palette::CommandPalettePlugin;
use keydo_command_palette::OpenCommandPalette;
use keydo_core::config::GlobalConfig;
use keydo_core::context::Ctx;
use keydo_core::context::InWindow;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::LayerId;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core_actions::CloseWindow;
use keydo_core_actions::CoreActionsPlugin;
use keydo_core_actions::NewScratchBuffer;
use keydo_core_actions::SaveAs;
use keydo_core_actions::SaveBuffer;
use keydo_file_search::FileSearchPlugin;
use keydo_file_search::OpenFileSearch;
use keydo_flash::FlashPlugin;
use keydo_git::GitPlugin;
use keydo_helix_movement::EditorNormal;
use keydo_helix_movement::HelixMovementFactory;
use keydo_helix_movement::HelixMovementPlugin;
use keydo_jump_list::JumpListPlugin;
use keydo_line_numbers::LineNumberConfig;
use keydo_line_numbers::LineNumberPlugin;
use keydo_live_grep::LiveGrepPlugin;
use keydo_live_grep::OpenLiveGrep;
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
use keydo_theme_picker::OpenThemePicker;
use keydo_theme_picker::ThemePickerPlugin;

#[tokio::main]
async fn main() -> Result<(), Error> {
    build_editor()?.run().await
}

fn build_editor() -> Result<Keydo, Error> {
    let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), keydo_multiplexer::detect());
    config.leader = KeySequence::char(' ');

    let mut builder = Keydo::builder(config, LoggingConfig::from_env())
        .add_plugin(CoreActionsPlugin::new())?
        .add_plugin(HelixMovementPlugin)?
        .add_plugin(JumpListPlugin)?
        .add_plugin(FlashPlugin)?
        .add_plugin(BufferSearchPlugin)?
        .add_plugin(GitPlugin::new())?
        .add_plugin(LspPlugin::new())?
        .add_plugin(FileSearchPlugin::new())?
        .add_plugin(LiveGrepPlugin::new())?
        .add_plugin(BufferListPlugin::new())?
        .add_plugin(ThemePickerPlugin::new())?
        .add_plugin(CommandPalettePlugin::new())?
        .add_plugin(NotificationToastPlugin::new(Duration::from_secs(3), 3))?
        .add_plugin(LineNumberPlugin::new(LineNumberConfig::Absolute {
            show_on_virtual: false,
            show_on_wrapped: false,
        }))?
        .add_plugin(status_line())?
        .set_splash_factory(build_splash_factory);

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);
    layer.bind::<Splash>().action::<NewScratchBuffer>().keys("n");
    layer.bind::<Splash>().action::<OpenCommandPalette>().keys(":");
    layer.bind::<Splash>().action::<OpenFileSearch>().keys("f");
    layer.bind::<Splash>().action::<OpenLiveGrep>().keys("/");
    layer.bind::<Splash>().action::<OpenBufferList>().keys("b");
    layer.bind::<Splash>().action::<CloseWindow>().keys("q");

    layer.bind::<EditorNormal>().action::<OpenCommandPalette>().keys(":");
    layer.bind::<EditorNormal>().action::<OpenFileSearch>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<OpenLiveGrep>().keys("Leader /");
    layer.bind::<EditorNormal>().action::<OpenBufferList>().keys("Leader b");
    layer.bind::<EditorNormal>().action::<OpenThemePicker>().keys("Leader t");
    layer.bind::<EditorNormal>().action::<SaveBuffer>().keys("Ctrl+s");
    layer.bind::<EditorNormal>().action::<SaveAs>().keys("Leader w");
    layer.bind::<EditorNormal>().action::<CloseWindow>().keys("Ctrl+q");

    builder.build()
}

// These glyphs need a Nerd Font. Replace them with plain text if your terminal lacks one.
const SEP_RIGHT: &str = "\u{e0b0}";
const SEP_LEFT: &str = "\u{e0b2}";
const GIT_ICON: &str = "\u{e725}";
const ERROR_ICON: &str = "\u{f057}";
const WARNING_ICON: &str = "\u{f071}";
const INFO_ICON: &str = "\u{f05a}";
const HINT_ICON: &str = "\u{f0eb}";

/// Minimum width of the `row:col` readout, so it holds still as the digit count changes.
const POSITION_WIDTH: usize = 6;

/// A status line with Powerline separators and Nerd Font icons.
fn status_line() -> StatusLinePlugin {
    StatusLinePlugin::new()
        .background(bar_style)
        .left(mode())
        .left(file())
        .center(pending_keys())
        .right(diagnostics())
        .right(git_branch())
        .right(position())
        .right(percent())
}

fn bar_style(ctx: Ctx<'_, InWindow>) -> Style {
    Style { bg: ctx.runtime().theme().get("ui.statusline").bg, ..Style::default() }
}

/// Colors the cursor blocks and, through its background, the branch text.
fn accent_style(ctx: Ctx<'_, InWindow>) -> Style {
    ctx.runtime().theme().get("ui.statusline.mode")
}

fn mode_style(ctx: Ctx<'_, InWindow>) -> Style {
    let theme = ctx.runtime().theme();
    let scope = format!("ui.statusline.mode.{}", mode_text(ctx).to_lowercase());
    theme
        .try_get_exact(&scope)
        .or_else(|| theme.try_get_exact("ui.statusline.mode"))
        .unwrap_or_default()
}

/// A wedge that extends `block`'s background over `behind`'s.
fn separator(glyph: &'static str, block: Style, behind: Style) -> Span<'static> {
    Span::styled(glyph, Style { fg: block.bg, bg: behind.bg, ..Style::default() })
}

fn mode() -> Segment {
    Segment::new(|ctx| {
        let style = mode_style(ctx);
        let label = mode_text(ctx).to_uppercase();
        Some(Line::from(vec![
            Span::styled(format!(" {label} "), style),
            separator(SEP_RIGHT, style, bar_style(ctx)),
        ]))
    })
}

/// Renders nothing when no buffer is open, as on the splash screen.
fn file() -> Segment {
    Segment::new(|ctx| {
        let name = file_name_text(ctx)?;
        let mark = if modified_flag(ctx) { " [+]" } else { "" };
        let style = ctx.runtime().theme().get("ui.statusline");
        Some(Line::from(Span::styled(format!(" {name}{mark} "), style)))
    })
}

fn pending_keys() -> Segment {
    Segment::new(|ctx| {
        let keys = pending_keys_text(ctx);
        (!keys.is_empty())
            .then(|| Line::from(Span::styled(keys, ctx.runtime().theme().get("ui.text.muted"))))
    })
}

fn diagnostics() -> Segment {
    Segment::new(|ctx| {
        let counts = keydo_lsp::diagnostic_counts(ctx);
        if counts.is_empty() {
            return None;
        }
        let theme = ctx.runtime().theme();
        let severity = |key: &str, fallback: Color| {
            // A theme may give `diagnostic.*` only an underline color.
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
    })
}

fn git_branch() -> Segment {
    Segment::new(|ctx| {
        let branch = keydo_git::branch_text(ctx)?;
        let style = Style { fg: accent_style(ctx).bg, ..Style::default() };
        Some(Line::from(Span::styled(format!(" {GIT_ICON} {branch} "), style)))
    })
}

fn position() -> Segment {
    Segment::new(|ctx| {
        let cursor = cursor_readout(ctx)?;
        let accent = accent_style(ctx);
        let position = format!("{}:{}", cursor.row, cursor.col);
        Some(Line::from(vec![
            separator(SEP_LEFT, accent, bar_style(ctx)),
            Span::styled(format!(" {position:>POSITION_WIDTH$} "), accent),
        ]))
    })
}

fn percent() -> Segment {
    Segment::new(|ctx| {
        let percent = cursor_readout(ctx)?.position_percentage;
        Some(Line::from(Span::styled(format!("{percent:>3}% "), accent_style(ctx))))
    })
}

#[cfg(test)]
mod tests {
    /// Fails when a key binding names an action no registered plugin provides.
    #[test]
    fn editor_builds() {
        super::build_editor().unwrap();
    }
}
