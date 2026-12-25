use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use keydo::Error;
use keydo::Keydo;
use keydo::LoggingConfig;
use keydo_buffer_list::BufferListPlugin;
use keydo_buffer_search::BufferSearchPlugin;
use keydo_command_palette::CommandPalettePlugin;
use keydo_core::command::CommandExt;
use keydo_core::config::GlobalConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::keymap::KeySequence;
use keydo_core::keymap::LayerId;
use keydo_core::mode::ModeId;
use keydo_core::multiplexer::LaunchMode;
use keydo_core_actions::CoreActionsPlugin;
use keydo_core_actions::SaveBuffer;
use keydo_core_actions::SaveBufferArgs;
use keydo_core_actions::settings::ToggleSoftWrap;
use keydo_file_search::FileSearchPlugin;
use keydo_flash::FlashPlugin;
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
use keydo_lean::LeanPlugin;
use keydo_lean::goal::ToggleLeanGoals;
use keydo_line_numbers::LineNumberConfig;
use keydo_line_numbers::LineNumberPlugin;
use keydo_line_numbers::RelativeConfig;
use keydo_line_numbers::RelativeCurrentLine;
use keydo_live_grep::LiveGrepPlugin;
use keydo_lsp::LspPlugin;
use keydo_lsp::settings::ToggleInlayHints;
use keydo_notification_toast::NotificationToastPlugin;
use keydo_splash::Splash;
use keydo_splash::build_splash_factory;
use keydo_theme_picker::ThemePickerPlugin;
use keydo_unicode_input::UnicodeInputPlugin;
use keydo_which_key::WhichKeyPlugin;

mod saved_toast;
mod status_line;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    Ok(build_editor()?.run().await?)
}

fn build_editor() -> Result<Keydo, Error> {
    // Global Config
    let mut config = GlobalConfig::new(Arc::new(HelixMovementFactory), keydo_multiplexer::detect());
    config.leader = KeySequence::char(' ');
    // Reads `KEYDO_THEME`. To hardcode a theme, use `ThemeConfig::new("tokyo_night")` instead.
    config.theme = ThemeConfig::from_env();

    // Editor + Plugins
    let line_numbers = LineNumberPlugin::new(LineNumberConfig::Hybrid {
        relative: RelativeConfig {
            // Relative numbers everywhere except while inserting.
            enabled_modes: Vec::new(),
            disabled_modes: vec![ModeId::of::<EditorInsert>()],
            current_line: RelativeCurrentLine::Absolute,
        },
        show_on_virtual: false,
        show_on_wrapped: false,
    });

    let mut builder = Keydo::builder(config, LoggingConfig::from_env())
        .add_plugin(CoreActionsPlugin::new())?
        .add_plugin(HelixMovementPlugin)?
        .add_plugin(JumpListPlugin)?
        // Draws the labels `g w` jumps by.
        .add_plugin(FlashPlugin)?
        // Helix-style buffer search. Installs its own default layer binding `/`, `?`
        // (open the search prompt) and `n`/`N` (next/prev match; extend in select
        // mode), so nothing is needed in the user keymap section below.
        .add_plugin(BufferSearchPlugin)?
        .add_plugin(GitPlugin::new())?
        .add_plugin(LspPlugin::new())?
        .add_plugin(LeanPlugin::new())?
        // Lean's `\alpha`-style abbreviations in Lean files.
        .add_plugin(UnicodeInputPlugin::new())?
        .add_plugin(NotificationToastPlugin::new(Duration::from_secs(3), 3))?
        .add_plugin(saved_toast::SavedToastPlugin)?
        .add_plugin(FileSearchPlugin::new())?
        .add_plugin(BufferListPlugin::new())?
        .add_plugin(ThemePickerPlugin::new())?
        .add_plugin(LiveGrepPlugin::new())?
        .add_plugin(CommandPalettePlugin::new())?
        .add_plugin(line_numbers)?
        // Lists what can follow an unfinished key sequence. Hidden while inserting, where `j k`
        // below would open it at every `j`.
        .add_plugin(WhichKeyPlugin::default().hide_in::<EditorInsert>())?
        // StatusLine. The basic version is the shipped default:
        // `.add_plugin(StatusLinePlugin::default().right(keydo_git::branch()))?`
        .add_plugin(status_line::fancy_status_line())?
        .set_splash_factory(build_splash_factory);

    let layer = builder.keymaps_mut().push_layer(LayerId::new("user.keymap"), 100);

    // Splash
    layer.bind::<Splash>().action::<keydo_file_search::OpenFileSearch>().keys("f");
    layer.bind::<Splash>().action::<keydo_live_grep::OpenLiveGrep>().keys("/");
    layer.bind::<Splash>().action::<keydo_command_palette::OpenCommandPalette>().keys(":");
    layer.bind::<Splash>().action::<OpenChangedFiles>().keys("s");
    layer.bind::<Splash>().func(open_yazi).title("Open Yazi").keys("e");
    layer.bind::<Splash>().action::<keydo_core_actions::CloseWindow>().keys("q");

    // Leave insert mode and save with j k.
    layer
        .bind::<EditorInsert>()
        .func(|ctx| {
            ctx.dispatch_action_here::<ExitInsertMode>(());
            ctx.dispatch_action_here::<SaveBuffer>(SaveBufferArgs::default());
            Ok(())
        })
        .title("Save and Exit Insert Mode")
        .keys("j k");

    // Close
    layer.bind::<EditorNormal>().action::<keydo_core_actions::CloseWindow>().keys("Ctrl+q");

    // Keymaps: Editor UI
    layer.bind::<EditorNormal>().func(open_yazi).title("Open Yazi").keys("Leader e");

    layer.bind::<EditorNormal>().action::<keydo_file_search::OpenFileSearch>().keys("Leader f");
    layer.bind::<EditorNormal>().action::<keydo_buffer_list::OpenBufferList>().keys("Leader b");
    layer.bind::<EditorNormal>().action::<keydo_theme_picker::OpenThemePicker>().keys("Leader t");
    layer.bind::<EditorNormal>().action::<ToggleSoftWrap>().keys("Leader w");
    layer.bind::<EditorNormal>().action::<keydo_live_grep::OpenLiveGrep>().keys("Leader /");
    layer.bind::<EditorNormal>().action::<keydo_command_palette::OpenCommandPalette>().keys(":");

    layer
        .bind::<EditorNormal>()
        .func(|ctx| {
            let buffer_id = ctx.active_buffer_id().context("Getting active buffer id")?;
            let buffer_arc = ctx.buffers().get(buffer_id).context("Getting active buffer")?;
            let buffer = buffer_arc.read();
            let Some(path) = buffer.source().path() else { return Ok(()) };
            let name = path.to_str().context("Invalid path")?.to_string();
            keydo_clipboard::write_to_system_clipboard(
                name,
                ctx,
                keydo_clipboard::ClipboardTarget::System,
            );
            Ok(())
        })
        .title("Copy File Path")
        .keys("Leader p");

    // Keymaps: Git. This group is inside the git plugin's.
    let against_main = || BaseArgs { base: "branch:main".to_string() };
    let mut main = layer.group::<EditorNormal>("Leader g m").title("Against main");
    main.action_with::<OpenChangedFiles>(against_main()).keys("s");
    main.action_with::<OpenHunks>(against_main()).keys("h");

    // Keymaps: LSP and Lean
    let mut language = layer.group::<EditorNormal>("Leader l").title("Language");
    language.action::<ToggleInlayHints>().keys("i");
    language.action::<ToggleLeanGoals>().keys("g");

    // Movement bindings (hjkl, words, gotos, insert mode, ...) come from the
    // helix movement plugin's default layer; rebind any of them here to
    // override.

    builder.build()
}

/// Opens Yazi as a file picker. See `docs/guides/yazi.md`.
fn open_yazi(ctx: &mut CtxMut<'_, InWindow>) -> anyhow::Result<()> {
    let mut command = Command::new("yazi");
    command.env("KEYDO_YAZI_CONTEXT", "picker");
    command.run_in_pane(ctx.read_only(), LaunchMode::Float)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    // Links in its actions, which this editor does not use.
    use keydo_simple_movement as _;

    use super::*;

    /// The title an id gives: "Go to Next Hunk" for `keydo_git.goto_next_hunk`.
    fn title_of(id: &str) -> Option<String> {
        let (_, name) = id.split_once('.')?;
        let words = name.split('_').enumerate().map(|(at, word)| match word {
            "goto" => "Go to".to_owned(),
            "prev" => "Previous".to_owned(),
            "char" => "Character".to_owned(),
            "a" | "an" | "and" | "at" | "for" | "in" | "of" | "on" | "or" | "the" | "to"
            | "with"
                if at > 0 =>
            {
                word.to_owned()
            }
            _ => word[..1].to_uppercase() + &word[1..],
        });
        let title = words.collect::<Vec<_>>().join(" ");
        Some(title.replace("Non Whitespace", "Non-Whitespace"))
    }

    /// The id a type gives: `keydo_git.goto_next_hunk` for `keydo_git::nav::GotoNextHunk`.
    fn id_of(type_name: &str) -> Option<String> {
        let (package, _) = type_name.split_once("::")?;
        let (_, name) = type_name.rsplit_once("::")?;
        let mut id = format!("{package}.");
        for (at, letter) in name.char_indices() {
            if at > 0 && letter.is_uppercase() {
                id.push('_');
            }
            id.extend(letter.to_lowercase());
        }
        Some(id)
    }

    /// The id and title of the action `words` finds first.
    fn found_first(editor: &Keydo, words: &str) -> Option<(&'static str, String)> {
        let results = editor.actions().search_actions(words, 1).expect("searched");
        let action = results.first()?.action;
        Some((action.id.as_str(), action.metadata.title.to_string()))
    }

    #[test]
    fn a_title_finds_its_action_first() {
        let editor = build_editor().expect("the editor builds");
        let mut missed = Vec::new();
        for action in editor.actions().searchable_actions() {
            let title = action.metadata.title.as_str();
            // The movement plugins share some titles, so any action of that title will do.
            match found_first(&editor, title) {
                Some((_, found)) if found == title => {}
                found => missed.push((title.to_owned(), found)),
            }
        }
        assert!(missed.is_empty(), "{missed:#?}");
    }

    #[test]
    fn short_searches_find_what_they_mean() {
        let editor = build_editor().expect("the editor builds");
        for (words, id) in [
            ("save", "keydo_core_actions.save_as"),
            ("save all", "keydo_core_actions.save_all_buffers"),
            ("refresh all", "keydo_core_actions.refresh_all_buffers"),
            ("toggle comment", "keydo_core_actions.toggle_comments"),
            ("next match", "keydo_buffer_search.goto_next_match"),
            ("previous match", "keydo_buffer_search.goto_prev_match"),
            ("goto definition", "keydo_lsp.goto_definition"),
            ("toggle blame off", "keydo_git.toggle_blame"),
            ("inlay hints on", "keydo_lsp.toggle_inlay_hints"),
            ("soft wrap off", "keydo_core_actions.toggle_soft_wrap"),
            ("scrolloff 5", "keydo_core_actions.set_scrolloff"),
            ("open file src/main.rs", "keydo_core_actions.open_file"),
            ("open hunks rev:main", "keydo_git.open_hunks"),
            ("toggle_inlay_", "keydo_lsp.toggle_inlay_hints"),
        ] {
            assert_eq!(found_first(&editor, words).map(|(id, _)| id), Some(id), "{words}");
        }
    }

    #[test]
    fn actions_are_named_by_the_rules() {
        let editor = build_editor().expect("the editor builds");
        for action in editor.actions().actions() {
            let id = action.id.as_str();
            let metadata = &action.metadata;
            assert_eq!(id_of(action.type_name).as_deref(), Some(id));
            assert_eq!(title_of(id).as_deref(), Some(metadata.title.as_str()), "{id}");
            assert!(metadata.description.ends_with('.'), "{id}: {}", metadata.description);
        }
    }

    /// Registration smoke test: builds the full plugin set and compiles keymaps. Catches
    /// runtime-only failures — duplicate action IDs, a plugin action with no loaded owner,
    /// a malformed key binding — that `cargo check` cannot.
    #[test]
    fn editor_builds_with_all_plugins() {
        build_editor().expect("all plugins register and keymaps compile without conflict");
    }
}
