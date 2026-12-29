pub mod models;
mod repo;

use std::str::FromStr;
use std::time::Duration;

use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Connection, PgPool};

pub use repo::{CreateRoute, Repository, RouteFilter, RouteMetadataPatch};

pub async fn connect(url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    let pool = open(url.parse()?, max_connections).await?;
    // Edited migration fails here: checksums differ.
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

/// PostgreSQL itself refuses writes from public plane.
pub async fn connect_read_only(url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    let options =
        PgConnectOptions::from_str(url)?.options([("default_transaction_read_only", "on")]);
    open(options, max_connections).await
}

/// PostgreSQL that restarts leaves dead connections behind. One that worked a moment ago is not asked again: that would
/// be a second round trip for every query.
const TRUSTED: Duration = Duration::from_secs(1);

async fn open(options: PgConnectOptions, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(10))
        .test_before_acquire(false)
        .before_acquire(|connection, use_| {
            Box::pin(async move { Ok(use_.idle_for < TRUSTED || connection.ping().await.is_ok()) })
        })
        .connect_with(options)
        .await
}
