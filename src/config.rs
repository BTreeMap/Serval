use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::net::TcpSocket;

use crate::auth::{AuthConfig, AuthMode, CloudflareSettings, OAuthSettings};

pub struct Config {
    pub database_url: String,
    pub database_max_connections: u32,
    pub control_plane_addr: SocketAddr,
    pub data_plane_addr: SocketAddr,
    /// None: dashboard guesses from its own address.
    pub data_plane_url: Option<String>,
    pub cache_byte_budget: u64,
    /// Other value kills every issued id. Never log it.
    pub server_secret: String,
    pub auth: AuthConfig,
}

/// Short secret makes ids forgeable.
const MIN_SECRET_LEN: usize = 32;

impl Config {
    pub fn from_env() -> Result<Self> {
        let _ = dotenvy::dotenv();

        let database_url =
            require("DATABASE_URL").context("a PostgreSQL connection string is required")?;

        let database_max_connections = parse_or("DATABASE_MAX_CONNECTIONS", 16)?;

        let control_plane_addr = listen_addr("CONTROL_PLANE_ADDR", 8080)?;
        let data_plane_addr = listen_addr("DATA_PLANE_ADDR", 3000)?;

        let data_plane_url = env("DATA_PLANE_PUBLIC_URL")
            .map(|v| v.trim().trim_end_matches('/').to_owned())
            .filter(|v| !v.is_empty());

        let cache_byte_budget = parse_or("CACHE_BYTE_BUDGET", 32 * 1024 * 1024)?;

        let server_secret = load_server_secret()?;

        let auth = load_auth()?;

        Ok(Self {
            database_url,
            database_max_connections,
            control_plane_addr,
            data_plane_addr,
            data_plane_url,
            cache_byte_budget,
            server_secret,
            auth,
        })
    }
}

fn load_server_secret() -> Result<String> {
    let secret = require("SERVAL_SERVER_SECRET").context(
        "SERVAL_SERVER_SECRET is required: every snippet URL is signed with a key \
         derived from it",
    )?;
    if secret.len() < MIN_SECRET_LEN {
        bail!(
            "SERVAL_SERVER_SECRET must be at least {MIN_SECRET_LEN} characters \
             (got {})",
            secret.len()
        );
    }
    Ok(secret)
}

fn load_auth() -> Result<AuthConfig> {
    let mode = match env("AUTH_MODE").as_deref() {
        None | Some("none") => AuthMode::None,
        Some("oauth") => AuthMode::Oauth,
        Some("cloudflare") => AuthMode::Cloudflare,
        Some(other) => {
            bail!("AUTH_MODE must be 'none', 'oauth', or 'cloudflare', got '{other}'")
        }
    };

    match mode {
        AuthMode::None => Ok(AuthConfig::None),
        AuthMode::Oauth => {
            let issuer =
                require("OAUTH_ISSUER").context("AUTH_MODE=oauth requires OAUTH_ISSUER")?;
            let audience =
                require("OAUTH_AUDIENCE").context("AUTH_MODE=oauth requires OAUTH_AUDIENCE")?;
            let jwks_url =
                require("OAUTH_JWKS_URL").context("AUTH_MODE=oauth requires OAUTH_JWKS_URL")?;
            let client_id =
                require("OAUTH_CLIENT_ID").context("AUTH_MODE=oauth requires OAUTH_CLIENT_ID")?;
            let scopes = env("OAUTH_SCOPES").unwrap_or_else(|| "openid profile email".to_owned());
            let redirect_uri = require("OAUTH_REDIRECT_URI")
                .context("AUTH_MODE=oauth requires OAUTH_REDIRECT_URI")?;
            let jwks_cache_ttl =
                Duration::from_secs(parse_or("OAUTH_JWKS_CACHE_TTL_SECS", 300)?.max(60));
            Ok(AuthConfig::Oauth(OAuthSettings {
                issuer,
                audience,
                jwks_url,
                jwks_cache_ttl,
                client_id,
                scopes,
                redirect_uri,
            }))
        }
        AuthMode::Cloudflare => {
            let team_domain = require("CLOUDFLARE_TEAM_DOMAIN")
                .context("AUTH_MODE=cloudflare requires CLOUDFLARE_TEAM_DOMAIN")?;
            let audience = require("CLOUDFLARE_AUDIENCE")
                .context("AUTH_MODE=cloudflare requires CLOUDFLARE_AUDIENCE")?;
            // Access rotates keys slowly.
            let certs_cache_ttl =
                Duration::from_secs(parse_or("CLOUDFLARE_CERTS_CACHE_TTL_SECS", 86400)?.max(3600));
            Ok(AuthConfig::Cloudflare(CloudflareSettings {
                team_domain,
                audience,
                certs_cache_ttl,
            }))
        }
    }
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

fn require(key: &str) -> Result<String> {
    env(key).with_context(|| format!("missing required environment variable {key}"))
}

fn parse_or<T>(key: &str, default: T) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    match env(key) {
        Some(raw) => raw
            .parse()
            .map_err(|e| anyhow::anyhow!("invalid value for {key}: {e}")),
        None => Ok(default),
    }
}

/// `key` = whole address, else `port` on every interface.
fn listen_addr(key: &str, port: u16) -> Result<SocketAddr> {
    let addr = match env(key) {
        Some(raw) => raw
            .parse()
            .with_context(|| format!("{key} is '{raw}'; write it like [::]:{port}"))?,
        None => (Ipv6Addr::UNSPECIFIED, port).into(),
    };
    Ok(or_ipv4(addr))
}

/// `[::]` takes IPv4 too, but fails on kernel without IPv6.
fn or_ipv4(addr: SocketAddr) -> SocketAddr {
    if addr.ip() == Ipv6Addr::UNSPECIFIED && TcpSocket::new_v6().is_err() {
        return (Ipv4Addr::UNSPECIFIED, addr.port()).into();
    }
    addr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_or_uses_default_when_absent() {
        let v: u32 = parse_or("SERVAL_TEST_DEFINITELY_UNSET_KEY", 42).unwrap();
        assert_eq!(v, 42);
    }

    #[test]
    fn every_interface_takes_ipv4_with_or_without_ipv6() {
        let addr = or_ipv4("[::]:0".parse().unwrap());
        let listener = std::net::TcpListener::bind(addr).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    }

    #[test]
    fn a_chosen_address_is_kept() {
        for text in ["127.0.0.1:8080", "0.0.0.0:8080", "[::1]:8080"] {
            let addr = text.parse().unwrap();
            assert_eq!(or_ipv4(addr), addr);
        }
    }
}
