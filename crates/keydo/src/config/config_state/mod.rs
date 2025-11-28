use wasmtime_wasi::ResourceTable;
use wasmtime_wasi::WasiCtx;
use wasmtime_wasi::WasiCtxBuilder;
use wasmtime_wasi::WasiCtxView;
use wasmtime_wasi::WasiView;

pub mod command;
pub mod host_info;
pub mod http;
pub mod logger;

pub struct ConfigState {
    pub ctx: WasiCtx,
    pub table: ResourceTable,
}

impl WasiView for ConfigState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.ctx, table: &mut self.table }
    }
}

impl ConfigState {
    pub fn new() -> Self {
        let mut builder = WasiCtxBuilder::new();

        builder
            .preopened_dir(
                "/",
                "/",
                wasmtime_wasi::DirPerms::all(),
                wasmtime_wasi::FilePerms::all(),
            )
            .unwrap();

        ConfigState { ctx: builder.build(), table: ResourceTable::new() }
    }
}
