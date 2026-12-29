// The embedder test installs its own allocator in a separate binary.
#[global_allocator]
static ROUTED: kontra_lua::alloc::Routed = kontra_lua::alloc::Routed;

mod dispatch;
mod realtime;
mod uvi_api_parity;
mod uvi_ui;
