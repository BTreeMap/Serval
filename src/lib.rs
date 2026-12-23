pub mod api;
pub mod auth;
pub mod cache;
pub mod config;
pub mod crypto;
pub mod db;
pub mod delivery;
pub mod renderer;
pub mod state;

// musl's allocator takes one lock for all threads. Here, so that tests and benches measure what ships.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
