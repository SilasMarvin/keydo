use wasmtime::Config;
use wasmtime::Engine;
use wasmtime::Store;
use wasmtime::component::Component;
use wasmtime::component::HasSelf;
use wasmtime::component::Linker;
use wasmtime::component::bindgen;

mod config_state;

use crate::config::config_state::ConfigState;
use crate::config::keydo::config::command;
use crate::config::keydo::config::host_info;
use crate::config::keydo::config::http;
use crate::config::keydo::config::logger;

bindgen!({
    world: "config-world",
    with: {
        "keydo:config/command/cmd": config_state::command::CommandResource,
        "keydo:config/http/request": config_state::http::HttpRequestResource,
    },
    path: "wit/world.wit",
    imports: { default: async },
    exports: { default: async },
});

pub struct ConfigManager {
    store: Store<ConfigState>,
    config_world: ConfigWorld,
}

impl ConfigManager {
    // TODO: Make this return proper errors
    pub async fn new(wasm: &[u8]) -> Self {
        let mut config = Config::new();
        config.async_support(true);
        let engine = Engine::new(&config).unwrap();

        let component = match Component::from_binary(&engine, wasm) {
            Ok(component) => component,
            Err(e) => panic!("Error loading wasm config - {e:?}"),
        };

        let mut store = Store::new(&engine, ConfigState::new());

        let mut linker = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker).unwrap();
        command::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state).unwrap();
        http::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state).unwrap();
        logger::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state).unwrap();
        host_info::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state).unwrap();

        let config_world =
            ConfigWorld::instantiate_async(&mut store, &component, &linker).await.unwrap();

        // TODO: Improve this error experience
        config_world
            .keydo_config_config()
            .call_init(&mut store)
            .await
            .expect("Config init failed - check logs for detailed error message");

        ConfigManager { store, config_world }
    }

    // pub fn run(mut self) {
    //     tracing::info_span!("actor_lifecycle", actor_id = self.actor_id).in_scope(move || {
    //         tokio::spawn(async move {
    //             let _ = self.tx.send(MessageEnvelope {
    //                 id: crate::utils::generate_root_correlation_id(),
    //                 message_type: actors::ActorReady::MESSAGE_TYPE.to_string(),
    //                 from_actor_id: self.actor_id.to_string(),
    //                 from_scope: self.scope.to_string(),
    //                 payload: serde_json::to_string(&actors::ActorReady).unwrap().into_bytes(),
    //             });
    //
    //             loop {
    //                 match self.rx.recv().await {
    //                     Ok(msg) => {
    //                         if msg.from_scope == self.scope
    //                             && msg.message_type == actors::Exit::MESSAGE_TYPE
    //                         {
    //                             break;
    //                         } else {
    //                             let span = tracing::span!(
    //                                 Level::ERROR,
    //                                 "wasmind_actor_manager",
    //                                 correlation_id = msg.id
    //                             );
    //
    //                             self.store.data_mut().current_message_id = Some(msg.id.clone());
    //
    //                             if let Err(e) = self
    //                                 .actor_world
    //                                 .wasmind_actor_actor()
    //                                 .actor()
    //                                 .call_handle_message(&mut self.store, self.actor_resource,
    // &msg)                                 .instrument(span)
    //                                 .await
    //                             {
    //                                 tracing::error!("Calling handle_message: {e:?}");
    //                             }
    //
    //                             self.store.data_mut().current_message_id = None;
    //                         }
    //                     }
    //                     Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
    //                         tracing::error!(
    //                             "Receiver lagged by {n} messages! This was unexpected.",
    //                         );
    //                     }
    //                     Err(tokio::sync::broadcast::error::RecvError::Closed) => {
    //                         tracing::error!("Channel closed");
    //                     }
    //                 }
    //             }
    //
    //             if let Err(e) = self
    //                 .actor_world
    //                 .wasmind_actor_actor()
    //                 .actor()
    //                 .call_destructor(&mut self.store, self.actor_resource)
    //                 .await
    //             {
    //                 tracing::error!("Calling destructor: {e:?}");
    //             }
    //         });
    //     });
    // }
}
