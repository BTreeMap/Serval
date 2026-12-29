use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpSocket};
use tokio::signal;
use tokio::sync::watch;

use serval::auth::{AuthConfig, AuthService};
use serval::cache::DeliveryCache;
use serval::config::Config;
use serval::crypto;
use serval::db::{self, Repository};
use serval::state::{ControlState, DeliveryState};
use serval::{GRACE, api, delivery};

/// Version of this commit, `0.1.0-20261226-1a2b3c4`, set by CI. Without it, number alone.
const VERSION: &str = match option_env!("BUILD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Parser)]
#[command(name = "serval", version = VERSION, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run both planes (the default when no subcommand is given).
    Serve,
    /// Manage the local admin allowlist.
    Admin {
        #[command(subcommand)]
        action: AdminAction,
    },
}

#[derive(Subcommand)]
enum AdminAction {
    /// Grant a user the admin role.
    Promote {
        /// The user's stable identity (the token `sub`, or the dev superuser).
        user_id: String,
    },
    /// Revoke a user's admin role.
    Demote {
        /// The user's stable identity.
        user_id: String,
    },
    /// List every user currently holding the admin role.
    List,
}

#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();

    let cli = Cli::parse();
    let config = Config::from_env().context("failed to load configuration")?;
    let pool = db::connect(&config.database_url, config.database_max_connections)
        .await
        .context("failed to connect to PostgreSQL")?;
    let repo = Repository::new(pool);

    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(config, repo).await,
        Command::Admin { action } => run_admin(&repo, action).await,
    }
}
async fn serve(config: Config, repo: Repository) -> Result<()> {
    log_startup_config(&config);
    // One for both planes: write evicts what read would load.
    let cache = DeliveryCache::new(config.cache_byte_budget);
    let signer = crypto::IdSigner::new(&config.server_secret);
    let auth = Arc::new(
        AuthService::new(config.auth)
            .await
            .context("failed to initialize the auth service")?,
    );

    // Read-only pool: public plane cannot write, whatever happens to it.
    let delivery_pool =
        db::connect_read_only(&config.database_url, config.database_max_connections)
            .await
            .context("failed to connect the read-only data plane pool")?;
    let delivery_repo = Repository::new(delivery_pool);

    let control_state = ControlState {
        repo: repo.clone(),
        cache: cache.clone(),
        auth,
        signer: signer.clone(),
        data_plane_url: config.data_plane_url.as_deref().map(Arc::from),
    };
    let delivery_state = DeliveryState {
        repo: delivery_repo,
        cache,
        signer,
        loader: tokio::runtime::Handle::current(),
    };

    let control_app = api::router(control_state);
    let control_listener = TcpListener::bind(config.control_plane_addr)
        .await
        .with_context(|| {
            format!(
                "failed to bind control plane on {}",
                config.control_plane_addr
            )
        })?;
    let control_addr = control_listener.local_addr()?;
    let delivery_listeners = bind_delivery_listeners(config.data_plane_addr)?;
    let delivery_addr = delivery_listeners[0].local_addr()?;

    let (stop, stopped) = watch::channel(false);
    let workers = delivery::spawn_workers(delivery_listeners, &delivery_state, &stopped)
        .context("failed to start data plane workers")?;
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = stop.send(true);
    });

    tracing::info!(
        version = VERSION,
        control_plane = %control_addr,
        data_plane = %delivery_addr,
        "serval is listening"
    );

    let stopping = |mut stop: watch::Receiver<bool>| async move {
        let _ = stop.wait_for(|&stop| stop).await;
    };
    let control_server = axum::serve(control_listener, control_app)
        .with_graceful_shutdown(stopping(stopped.clone()));
    // Request that never ends must not hold up a restart.
    tokio::select! {
        served = control_server => served.context("control plane server error")?,
        () = async { stopping(stopped).await; tokio::time::sleep(GRACE).await } => {}
    }
    tokio::task::spawn_blocking(move || {
        for worker in workers {
            let _ = worker.join();
        }
    })
    .await
    .context("data plane worker panicked")?;

    tracing::info!("serval shut down cleanly");
    Ok(())
}

/// Kernel spreads connections over them.
fn bind_delivery_listeners(mut addr: SocketAddr) -> Result<Vec<std::net::TcpListener>> {
    let n = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .max(1);
    let mut listeners = Vec::with_capacity(n);
    for _ in 0..n {
        let sock = match addr {
            SocketAddr::V4(_) => TcpSocket::new_v4(),
            SocketAddr::V6(_) => TcpSocket::new_v6(),
        }
        .context("create delivery socket")?;
        sock.set_reuseport(true)
            .context("SO_REUSEPORT on delivery socket")?;
        sock.set_reuseaddr(true)
            .context("SO_REUSEADDR on delivery socket")?;
        sock.bind(addr)
            .with_context(|| format!("bind delivery socket to {addr}"))?;
        let listener = sock.listen(65535).context("listen on delivery socket")?;
        // Port 0: first one draws, rest take same.
        addr = listener.local_addr()?;
        // Worker registers it with its own runtime.
        listeners.push(listener.into_std().context("detach delivery socket")?);
    }
    Ok(listeners)
}

/// Secrets are left out.
fn log_startup_config(config: &Config) {
    match &config.data_plane_url {
        Some(url) => tracing::info!(url = %url, "data plane public URL"),
        None => tracing::warn!(
            "DATA_PLANE_PUBLIC_URL is not set: links in the dashboard lead to port 3000 of its own host"
        ),
    }

    tracing::info!(
        max_connections = config.database_max_connections,
        "database pool"
    );

    let budget_mib = config.cache_byte_budget / (1024 * 1024);
    tracing::info!(
        byte_budget = config.cache_byte_budget,
        budget_mib = budget_mib,
        "delivery cache"
    );

    match &config.auth {
        AuthConfig::None => tracing::warn!(
            "AUTH_MODE=none: every request acts as an admin, so nobody else may reach the control plane"
        ),
        AuthConfig::Oauth(s) => tracing::info!(
            issuer             = %s.issuer,
            audience           = %s.audience,
            scopes             = %s.scopes,
            jwks_url           = %s.jwks_url,
            "auth=oauth"
        ),
        AuthConfig::Cloudflare(s) => tracing::info!(
            team_domain        = %s.team_domain,
            audience           = %s.audience,
            "auth=cloudflare"
        ),
    }
}

async fn run_admin(repo: &Repository, action: AdminAction) -> Result<()> {
    match action {
        AdminAction::Promote { user_id } => {
            repo.promote(&user_id)
                .await
                .context("failed to grant admin role")?;
            println!("Granted admin role to {user_id}.");
        }
        AdminAction::Demote { user_id } => {
            let demoted = repo.demote(&user_id).await;
            if demoted.context("failed to revoke admin role")? {
                println!("Revoked admin role from {user_id}.");
            } else {
                println!("{user_id} does not hold the admin role.");
            }
        }
        AdminAction::List => {
            let admins = repo.admins().await.context("failed to list admins")?;
            if admins.is_empty() {
                println!("No users currently hold the admin role.");
            } else {
                println!("Admins ({}):", admins.len());
                for admin in admins {
                    println!("  {admin}");
                }
            }
        }
    }
    Ok(())
}

fn init_tracing() {
    use tracing_subscriber::{EnvFilter, fmt};

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    fmt().with_env_filter(filter).init();
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl-C handler");
    };

    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("shutdown signal received; draining connections");
}
