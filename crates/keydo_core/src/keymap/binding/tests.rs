use super::*;
use crate::action::Action;
use crate::action::PluginTarget;
use crate::action::registry::ActionRegistryBuilder;
use crate::attachment::Attachment;
use crate::keymap::KeymapRegistry;
use crate::keymap::LayerId;
use crate::plugin::Plugin;
use crate::tui::widget::editor::Editor;

struct First;

impl Attachment for First {
    const TITLE: &'static str = "First";
    type Widget = Editor;
}

#[test]
fn unit_params_bind_as_unit() {
    assert!(matches!(ParamsSource::static_value(()), ParamsSource::Unit));
    assert!(matches!(ParamsSource::static_value(3u16), ParamsSource::Static(_)));
}

#[test]
fn a_binding_goes_by_its_own_title_then_its_actions() {
    struct Named;
    impl Action for Named {
        const ID: &'static str = "test.named";
        const TITLE: &'static str = "The Action";
        const DESCRIPTION: &'static str = "";
        const CATEGORY: &'static str = "";
        type Params = ();
        type Target = PluginTarget<Owner>;
    }
    struct Owner;
    impl Plugin for Owner {
        type Requires = ();
    }

    let mut actions = ActionRegistryBuilder::new();
    actions.register_plugin_action::<Named>().expect("it registers");
    let actions = actions.finish().expect("the registry builds");
    let mut keymaps = KeymapRegistry::new();
    let user = keymaps.push_layer(LayerId::new("user"), 0);
    user.bind::<First>().action::<Named>().keys("a");
    user.bind::<First>().action::<Named>().title("Its Own").keys("b");
    user.bind::<First>().func(|_| Ok(())).keys("c");

    let titles: Vec<&str> = user.bindings().iter().map(|it| it.title_in(&actions)).collect();
    assert_eq!(titles, ["The Action", "Its Own", "Inline Action"]);
}
