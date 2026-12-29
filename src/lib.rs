pub mod api;
pub mod auth;
pub mod cache;
pub mod config;
pub mod crypto;
pub mod db;
pub mod delivery;
pub mod renderer;
mod settings;
pub mod state;

/// For requests under way when process is told to stop. Docker kills after 10 seconds.
pub const GRACE: std::time::Duration = std::time::Duration::from_secs(3);

// musl's allocator takes one lock for all threads. Here, so that tests and benches measure what ships.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
