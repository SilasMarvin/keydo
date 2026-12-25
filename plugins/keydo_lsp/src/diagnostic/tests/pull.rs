use keydo_core::buffer::events::BufferOpened;
use ropey::Rope;

use crate::Held;
use crate::servers::Outbound;
use crate::tests::sync::Serving;
use crate::wire::capabilities::Capabilities;

#[test]
fn a_pull_names_the_registered_identifier_and_the_last_result() {
    let mut serving = Serving::new("fn main() {}\n");
    let (server, buffer_id) = (serving.server.clone(), serving.buffer_id());
    let caps = Capabilities {
        pull_diagnostics: true,
        diagnostic_identifier: Some("rust-analyzer".into()),
        ..Capabilities::default()
    };
    serving.plugged.plugin().capabilities.insert(server.clone(), caps);
    serving.deliver::<BufferOpened>(buffer_id);
    while serving.received.try_recv().is_ok() {}
    let plugin = serving.plugged.plugin();
    let path = plugin.tracked[&buffer_id].path.clone();
    plugin.diagnostics.compared_against(&server, &path, Some("r1"));

    serving.stage.handle_windowless(|ctx| plugin.pull_diagnostics(buffer_id, ctx));

    let Ok(Outbound::Request { method, params, .. }) = serving.received.try_recv() else {
        panic!("a pull went out");
    };
    assert_eq!(method, "textDocument/diagnostic");
    assert_eq!(params["identifier"], "rust-analyzer");
    assert_eq!(params["previousResultId"], "r1");
}

#[test]
fn diagnostics_are_not_asked_for_text_the_servers_have_not_been_told_of() {
    let mut serving = Serving::new("fn main() {}\n");
    let (server, buffer_id) = (serving.server.clone(), serving.buffer_id());
    let caps = Capabilities { pull_diagnostics: true, ..Capabilities::default() };
    serving.plugged.plugin().capabilities.insert(server, caps);
    serving.deliver::<BufferOpened>(buffer_id);
    while serving.received.try_recv().is_ok() {}
    let plugin = serving.plugged.plugin();
    let path = plugin.tracked[&buffer_id].path.clone();
    let behind = Held { text: Rope::from_str("fn mai() {}\n"), version: 0 };
    plugin.sent.insert(path, behind);

    serving.stage.handle_windowless(|ctx| plugin.pull_diagnostics(buffer_id, ctx));

    assert!(serving.received.try_recv().is_err(), "nothing asked");
    assert!(plugin.diagnostics.take_due().contains(&buffer_id), "asked once told");
}
