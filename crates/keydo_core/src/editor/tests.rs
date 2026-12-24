use std::any::TypeId;
use std::sync::Arc;

use keydo_stdx::error::with_causes;

use crate::action::Action;
use crate::action::PluginTarget;
use crate::action::WidgetActionOutcome;
use crate::action::WidgetTarget;
use crate::config::GlobalConfig;
use crate::config::ThemeConfig;
use crate::context::CtxMut;
use crate::context::Of;
use crate::editor::EditorBuilder;
use crate::editor::EditorBuilderError;
use crate::keymap::KeySequence;
use crate::keymap::default_leader_sequence;
use crate::plugin::Plugin;
use crate::syntax::config::LanguageConfig;
use crate::test::engine::RecordingMultiplexer;
use crate::theme::NOCTIS_BORDO;
use crate::theme::Theme;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::NoopEditorMovementFactory;

struct NoopPlugin;

impl Plugin for NoopPlugin {
    type Requires = ();
}

struct GhostPlugin;

impl Plugin for GhostPlugin {
    type Requires = ();
}

struct NeedsNoop;

impl Plugin for NeedsNoop {
    type Requires = (NoopPlugin,);
}

struct NeedsBoth;

impl Plugin for NeedsBoth {
    type Requires = (NoopPlugin, GhostPlugin);
}

struct Numbered<const N: usize>;

impl<const N: usize> Plugin for Numbered<N> {
    type Requires = ();
}

struct NeedsTwenty;

impl Plugin for NeedsTwenty {
    type Requires = (
        Numbered<0>,
        Numbered<1>,
        Numbered<2>,
        Numbered<3>,
        Numbered<4>,
        Numbered<5>,
        Numbered<6>,
        Numbered<7>,
        Numbered<8>,
        Numbered<9>,
        Numbered<10>,
        Numbered<11>,
        Numbered<12>,
        Numbered<13>,
        Numbered<14>,
        Numbered<15>,
        Numbered<16>,
        Numbered<17>,
        Numbered<18>,
        Numbered<19>,
    );
}

struct GhostAction;

impl Action for GhostAction {
    const ID: &'static str = "test.builder.ghost_action";
    const TITLE: &'static str = "Ghost Plugin Action";
    const DESCRIPTION: &'static str = "Owned by GhostPlugin, which is never added.";
    const CATEGORY: &'static str = "test";
    type Params = ();
    type Target = PluginTarget<GhostPlugin>;
}

fn test_config() -> GlobalConfig {
    GlobalConfig::new(
        Arc::new(NoopEditorMovementFactory),
        Arc::new(RecordingMultiplexer::default()),
    )
}

#[test]
fn a_configured_theme_that_does_not_exist_does_not_build() {
    let mut config = test_config();
    config.theme = ThemeConfig::new("mine");
    let builder = EditorBuilder::new(config.clone());
    assert!(matches!(builder.build(), Err(EditorBuilderError::Runtime { .. })));

    let mut builder = EditorBuilder::new(config);
    builder.catalog_mut().add(Theme::new("mine")).expect("a new name");
    assert!(builder.build().is_ok());
}

#[test]
fn a_missing_theme_with_a_fallback_starts_in_the_fallback() {
    let mut config = test_config();
    config.theme = ThemeConfig::new("mine");
    config.theme.fallback = Some(NOCTIS_BORDO.to_owned());
    let builder = EditorBuilder::new(config.clone());
    let editor = builder.build().expect("falls back");
    assert_eq!(editor.config.theme, ThemeConfig::new(NOCTIS_BORDO));
    assert_eq!(editor.runtime.theme().name(), NOCTIS_BORDO);

    let mut builder = EditorBuilder::new(config);
    builder.catalog_mut().add(Theme::new("mine")).expect("a new name");
    let editor = builder.build().expect("has the theme");
    assert_eq!(editor.config.theme, ThemeConfig::new("mine"));
    assert_eq!(editor.runtime.theme().name(), "mine");
}

#[test]
fn a_language_naming_a_formatter_nobody_registered_does_not_build() {
    let mut builder = EditorBuilder::new(test_config());
    let mut language = LanguageConfig::new("formatted");
    language.editor.format.formatter = Some("nope".into());
    builder.catalog_mut().add(language).expect("a new name");

    let Err(EditorBuilderError::UnknownFormatter { language, formatter, .. }) = builder.build()
    else {
        panic!("an unknown formatter fails the build");
    };
    assert_eq!((language.as_str(), formatter.as_str()), ("formatted", "nope"));
}

#[test]
fn a_requirement_added_after_the_plugin_that_needs_it_is_met() {
    let builder = EditorBuilder::new(test_config())
        .add_plugin(NeedsNoop)
        .and_then(|builder| builder.add_plugin(NoopPlugin))
        .expect("adds");

    assert!(builder.build().is_ok());
}

#[test]
fn every_plugin_in_a_requirement_is_checked() {
    let builder = EditorBuilder::new(test_config())
        .add_plugin(GhostPlugin)
        .and_then(|builder| builder.add_plugin(NeedsBoth))
        .and_then(|builder| builder.add_plugin(NoopPlugin))
        .expect("adds");

    assert!(builder.build().is_ok());
}

#[test]
fn a_plugin_can_require_twenty_plugins() {
    let builder = EditorBuilder::new(test_config())
        .add_plugin(NeedsTwenty)
        .and_then(|builder| builder.add_plugin(Numbered::<0>))
        .and_then(|builder| builder.add_plugin(Numbered::<1>))
        .and_then(|builder| builder.add_plugin(Numbered::<2>))
        .and_then(|builder| builder.add_plugin(Numbered::<3>))
        .and_then(|builder| builder.add_plugin(Numbered::<4>))
        .and_then(|builder| builder.add_plugin(Numbered::<5>))
        .and_then(|builder| builder.add_plugin(Numbered::<6>))
        .and_then(|builder| builder.add_plugin(Numbered::<7>))
        .and_then(|builder| builder.add_plugin(Numbered::<8>))
        .and_then(|builder| builder.add_plugin(Numbered::<9>))
        .and_then(|builder| builder.add_plugin(Numbered::<10>))
        .and_then(|builder| builder.add_plugin(Numbered::<11>))
        .and_then(|builder| builder.add_plugin(Numbered::<12>))
        .and_then(|builder| builder.add_plugin(Numbered::<13>))
        .and_then(|builder| builder.add_plugin(Numbered::<14>))
        .and_then(|builder| builder.add_plugin(Numbered::<15>))
        .and_then(|builder| builder.add_plugin(Numbered::<16>))
        .and_then(|builder| builder.add_plugin(Numbered::<17>))
        .and_then(|builder| builder.add_plugin(Numbered::<18>))
        .and_then(|builder| builder.add_plugin(Numbered::<19>))
        .expect("adds");

    assert!(builder.build().is_ok());
}

#[test]
fn an_unchecked_builder_takes_plugins_added_conditionally() {
    for add_ghost in [false, true] {
        let builder = EditorBuilder::new(test_config()).unchecked();
        let builder = if std::hint::black_box(add_ghost) {
            builder.add_plugin(GhostPlugin)
        } else {
            Ok(builder)
        };
        let builder = builder.and_then(|builder| builder.add_plugin(NoopPlugin)).expect("adds");

        assert!(builder.build().is_ok(), "with the ghost plugin: {add_ghost}");
    }
}

#[test]
fn an_unchecked_builder_missing_a_requirement_does_not_build() {
    let builder = EditorBuilder::new(test_config())
        .unchecked()
        .add_plugin(NeedsBoth)
        .and_then(|builder| builder.add_plugin(NoopPlugin))
        .expect("adds");

    let Err(err @ EditorBuilderError::MissingRequiredPlugins { .. }) = builder.build() else {
        panic!("expected EditorBuilderError::MissingRequiredPlugins");
    };
    assert_eq!(
        err.to_string(),
        "keydo_core::editor::tests::NeedsBoth requires \
         keydo_core::editor::tests::GhostPlugin, which was not added"
    );
}

#[test]
fn add_plugin_rejects_duplicate_plugin_type() {
    let builder = EditorBuilder::new(test_config())
        .add_plugin(NoopPlugin)
        .expect("first add_plugin succeeds");

    let Err(EditorBuilderError::DuplicatePluginType { plugin_name, .. }) =
        builder.add_plugin(NoopPlugin)
    else {
        panic!(
            "expected EditorBuilderError::DuplicatePluginType for a second add_plugin of the same type"
        );
    };

    assert_eq!(plugin_name, std::any::type_name::<NoopPlugin>());
}

#[test]
fn default_keys_finds_the_layer_of_any_added_plugin() {
    let mut builder = EditorBuilder::new(test_config())
        .add_plugin(NoopPlugin)
        .and_then(|builder| builder.add_plugin(GhostPlugin))
        .expect("both plugins register");

    builder.default_keys::<NoopPlugin, _>();
    builder.default_keys::<GhostPlugin, _>();
    assert_eq!(builder.keymaps_mut().layers().len(), 2);
}

#[test]
fn build_rejects_plugin_action_with_missing_owner() {
    let mut builder =
        EditorBuilder::new(test_config()).add_plugin(NoopPlugin).expect("noop plugin registers");

    builder.parts.actions.register_plugin_action::<GhostAction>().expect("ghost action registers");

    let Err(EditorBuilderError::MissingPluginForAction { missing, .. }) = builder.build() else {
        panic!(
            "expected EditorBuilderError::MissingPluginForAction for an action whose owner plugin is not loaded"
        );
    };

    assert_eq!(missing.len(), 1, "exactly one offending action");
    assert_eq!(missing[0].action_id, crate::action::ActionId::new("test.builder.ghost_action"));
    assert_eq!(missing[0].type_id, TypeId::of::<GhostPlugin>());
    assert!(
        missing[0].owner_name.contains("GhostPlugin"),
        "owner_name should include the missing owner's type name, got {:?}",
        missing[0].owner_name,
    );
}

#[test]
fn build_succeeds_when_all_plugin_actions_have_loaded_owners() {
    let builder = EditorBuilder::new(test_config());
    let _ = builder.build().expect("builder with no plugin actions builds cleanly");
}

#[test]
fn a_leader_that_names_the_leader_keeps_the_default() {
    let mut config = test_config();
    config.leader = KeySequence::from("Leader a");
    let editor = EditorBuilder::new(config).build().expect("builds");
    let default = default_leader_sequence().chords_only().expect("the default is chords");
    assert_eq!(editor.keymaps.leader, default);
}

fn do_nothing(
    _: &mut Editor,
    _: &(),
    _: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(WidgetActionOutcome::done())
}

macro_rules! widget_action {
    ($action:ident, $id:literal, $searchable:literal) => {
        struct $action;

        impl Action for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = "Test";
            const DESCRIPTION: &'static str = "Does nothing.";
            const CATEGORY: &'static str = "test";
            const SEARCHABLE: bool = $searchable;
            type Params = ();
            type Target = WidgetTarget<Editor>;
        }
    };
}

widget_action!(Listed, "test.builder.listed", true);
widget_action!(Hidden, "test.builder.hidden", false);

/// A builder with [`Listed`] and [`Hidden`] registered.
fn with_widget_actions() -> EditorBuilder {
    let mut builder = EditorBuilder::new(test_config());
    builder.parts.actions.register_widget_action::<Listed>(None, do_nothing).expect("registers");
    builder.parts.actions.register_widget_action::<Hidden>(None, do_nothing).expect("registers");
    builder
}

/// Why a builder with `alias` in it did not build.
fn refused(alias: impl FnOnce(&mut EditorBuilder)) -> String {
    let mut builder = with_widget_actions();
    alias(&mut builder);
    with_causes(&builder.build().err().expect("does not build"))
}

#[test]
fn an_alias_of_an_action_the_palette_lists_builds() {
    let mut builder = with_widget_actions();
    builder.alias::<Listed, _>("l!");
    assert!(builder.build().is_ok());
}

#[test]
fn an_alias_that_could_not_run_its_action_does_not_build() {
    assert_eq!(
        refused(|builder| builder.alias::<Hidden, _>("h")),
        "The alias 'h' runs test.builder.hidden, which the command palette does not list"
    );
    assert_eq!(
        refused(|builder| builder.alias::<Listed, _>("test.builder.hidden")),
        "The alias 'test.builder.hidden' for test.builder.listed is already an action's id"
    );
    for name in ["", "two words"] {
        let error = refused(|builder| builder.alias::<Listed, _>(name));
        assert!(error.contains("is not one word"), "{error}");
    }
}

#[test]
fn an_unchecked_builder_missing_an_aliased_actions_plugin_does_not_build() {
    let mut builder = EditorBuilder::new(test_config()).unchecked();
    builder.alias::<GhostAction, _>("g");
    assert_eq!(
        builder.build().err().expect("does not build").to_string(),
        "The alias 'g' runs test.builder.ghost_action, which no added plugin provides"
    );
}
