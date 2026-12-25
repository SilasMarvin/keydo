use std::sync::Arc;

use keydo_types::BufferId;
use ropey::Rope;

use super::*;
use crate::action::registry::ActionRegistryBuilder;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::catalog::Catalogs;
use crate::config::EditorConfig;
use crate::config::ThemeConfig;
use crate::context::Ctx;
use crate::context::CtxMut;
use crate::context::Global;
use crate::format::FormatReply;
use crate::format::FormatRequest;
use crate::format::Formatter;
use crate::indent::IndentWidth;
use crate::indent::Indentation;
use crate::line_ending::LineEnding;
use crate::plugin::Plugin;
use crate::plugin::PluginDispatchError;
use crate::plugin::dispatcher::PluginRegistry;
use crate::plugin::registrar::PluginRegistrar;
use crate::plugin::wrapper::RunnablePlugin;
use crate::runtime::GlobalRuntime;
use crate::syntax::config::LanguageConfig;
use crate::test::engine;
use crate::test::engine::NoopDispatchSink;
use crate::test::engine::Stage;
use crate::test::engine::set_up;
use crate::theme::TERMINAL;
use crate::tui::widget::document::formatter::TextFormat;
use crate::tui::widget::document::layout::LayoutSink;
use crate::tui::widget::document::provider::DocumentView;

struct Nothing;

impl LayoutProvider for Nothing {
    fn layout(&self, _: Ctx<'_, Global>, _: DocumentView<'_>, _: &TextFormat, _: &mut LayoutSink) {}
}

/// Registers a layout under its name.
struct Named(&'static str);

impl Plugin for Named {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_layout(self.0, Nothing);
        Ok(())
    }
}

#[test]
fn a_render_name_another_plugin_registered_fails_the_second_setup() {
    let mut registry = Registry::default();
    set_up(Named("hints"), &mut registry).unwrap();

    let error = set_up(Twice, &mut registry).err().expect("rejected");

    let (first, second) = (std::any::type_name::<Named>(), std::any::type_name::<Twice>());
    let both = format!("layout 'hints' is registered by both {first} and {second}");
    assert_eq!(error.to_string(), both);
    let error = error.downcast::<PluginDispatchError>().expect("a registration error");
    assert!(matches!(
        error,
        PluginDispatchError::DuplicateName { kind: "layout", name: "hints", .. }
    ));
    assert_eq!(registry.into_render().layouts.iter().count(), 1, "the second is not kept");
}

/// Registers one layout name twice.
struct Twice;

impl Plugin for Twice {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_layout("hints", Nothing);
        registrar.register_layout("hints", Nothing);
        Ok(())
    }
}

#[test]
fn a_name_one_plugin_registers_twice_says_so_once() {
    let error = set_up(Twice, &mut Registry::default()).err().expect("rejected");

    let twice = format!("layout 'hints' is registered twice by {}", std::any::type_name::<Twice>());
    assert_eq!(error.to_string(), twice);
}

#[test]
fn a_render_name_that_is_not_lowercase_words_fails_the_setup() {
    let error = set_up(Named("Hints"), &mut Registry::default()).err().expect("rejected");

    let error = error.downcast::<PluginDispatchError>().expect("a registration error");
    assert!(matches!(
        error,
        PluginDispatchError::InvalidName { kind: "layout", name: "Hints", .. }
    ));
}

#[test]
fn a_name_is_lowercase_words_joined_by_dots() {
    for name in ["lsp", "git.removed_lines", "lsp.inlay_hints", "a1.b_2"] {
        assert!(is_valid_name(name), "{name}");
    }
    for name in ["", "Lsp", "git.", ".git", "git..diff", "1git", "git.diff-lines", "_git"] {
        assert!(!is_valid_name(name), "{name}");
    }
}

const NAMES: [&str; 2] = ["fmt", "other"];

/// Serves the formatter `NAMES[N]` and answers with that name.
struct Answers<const N: usize>;

impl<const N: usize> Plugin for Answers<N> {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_formatter(NAMES[N]);
        Ok(())
    }
}

impl<const N: usize> Formatter for Answers<N> {
    fn format(&mut self, _: FormatRequest, reply: FormatReply, _: &mut CtxMut<'_, Global>) {
        reply.formatted(Rope::from_str(NAMES[N]));
    }
}

#[test]
fn a_request_reaches_only_the_plugin_serving_its_name() {
    let mut registry = Registry::default();
    let plugins: Vec<Box<dyn RunnablePlugin>> = vec![
        Box::new(set_up(Answers::<0>, &mut registry).unwrap()),
        Box::new(set_up(Answers::<1>, &mut registry).unwrap()),
    ];
    let actions = ActionRegistryBuilder::new().finish();
    let mut plugins = PluginRegistry::new(plugins, &actions, &registry).expect("no actions");
    let scratch = BufferSource::Memory { name: "scratch".into() };
    let scratch = Buffer::from_rope_with_source(scratch, Rope::new(), None);
    let env = engine::env(EditorConfig::default());
    let mut stage = Stage::new(env, scratch, Arc::new(NoopDispatchSink));
    let indentation = Indentation::spaces(IndentWidth::new(4).unwrap());
    let request =
        FormatRequest::new("other", BufferId::new(1), 0, Rope::new(), indentation, LineEnding::LF);
    let (reply, mut answer) = FormatReply::channel();
    let request = AnyRequest::new::<Formatters>("other".into(), request, reply);

    let plugin = plugins.plugin_mut_for_request(&request).expect("served");
    stage.handle_windowless(|ctx| plugin.handle_request(request, ctx));

    let answered = answer.try_recv().map(|answer| answer.map(String::from));
    assert_eq!(answered, Ok(Ok("other".into())));
}

/// A runtime whose one language names `formatter`.
fn naming(formatter: &str) -> GlobalRuntime {
    let mut catalogs = Catalogs::new();
    let mut language = LanguageConfig::new("formatted");
    language.editor.format.formatter = Some(formatter.into());
    catalogs.catalog_mut::<LanguageConfig>().add(language).unwrap();
    GlobalRuntime::new(&ThemeConfig::new(TERMINAL), catalogs).unwrap()
}

#[test]
fn only_a_formatter_nobody_serves_is_unknown() {
    let mut registry = Registry::default();
    set_up(Answers::<0>, &mut registry).unwrap();
    assert_eq!(unknown_formatter(&registry, &naming("fmt")), None);

    let unknown = unknown_formatter(&registry, &naming("nope"));
    assert_eq!(unknown, Some(("formatted".into(), "nope".into())));
}

/// Serves `other` too, answering nothing.
struct AlsoOther;

impl Plugin for AlsoOther {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_formatter("other");
        Ok(())
    }
}

impl Formatter for AlsoOther {
    fn format(&mut self, _: FormatRequest, _: FormatReply, _: &mut CtxMut<'_, Global>) {}
}

#[test]
fn a_formatter_two_plugins_serve_fails_the_second_setup() {
    let mut registry = Registry::default();
    set_up(Answers::<1>, &mut registry).unwrap();
    let error = set_up(AlsoOther, &mut registry).err().expect("rejected");
    let first = std::any::type_name::<Answers<1>>();
    let second = std::any::type_name::<AlsoOther>();
    let both = format!("formatter 'other' is registered by both {first} and {second}");
    assert_eq!(error.to_string(), both);
    let error = error.downcast::<PluginDispatchError>().expect("a registration error");
    assert!(matches!(
        error,
        PluginDispatchError::DuplicateName { kind: "formatter", name: "other", .. }
    ));
}
