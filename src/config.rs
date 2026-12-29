use std::net::SocketAddr;
use std::num::NonZeroU32;

use anyhow::{Context, Result, bail};

use crate::auth::{AuthConfig, CloudflareSettings, OAuthSettings};
use crate::settings::{self, Settings};

#[cfg_attr(test, derive(Debug))]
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
        Self::read(&settings::from_env())
    }

    fn read<F: Fn(&str) -> Option<String>>(settings: &Settings<F>) -> Result<Self> {
        let server_secret = settings
            .secret("SERVAL_SERVER_SECRET")
            .context("SERVAL_SERVER_SECRET must be set")?;
        if server_secret.len() < MIN_SECRET_LEN {
            let length = server_secret.len();
            bail!(
                "SERVAL_SERVER_SECRET has {length} characters and needs {MIN_SECRET_LEN} or more"
            );
        }
        let data_plane_url = settings.text("DATA_PLANE_PUBLIC_URL");
        Ok(Self {
            database_url: settings.required("DATABASE_URL")?,
            database_max_connections: settings
                .parsed("DATABASE_MAX_CONNECTIONS")?
                .map_or(16, NonZeroU32::get),
            control_plane_addr: settings.address("CONTROL_PLANE_ADDR", 8080)?,
            data_plane_addr: settings.address("DATA_PLANE_ADDR", 3000)?,
            data_plane_url: data_plane_url.map(|url| url.trim_end_matches('/').to_owned()),
            cache_byte_budget: settings
                .parsed("CACHE_BYTE_BUDGET")?
                .unwrap_or(32 * 1024 * 1024),
            server_secret,
            auth: AuthConfig::read(settings)?,
        })
    }
}

impl AuthConfig {
    fn read<F: Fn(&str) -> Option<String>>(settings: &Settings<F>) -> Result<Self> {
        let mode = settings.text("AUTH_MODE").unwrap_or_default();
        Ok(match mode.to_lowercase().as_str() {
            "" | "none" => Self::None,
            "oauth" => Self::Oauth(OAuthSettings {
                issuer: settings.required("OAUTH_ISSUER")?,
                audience: settings.required("OAUTH_AUDIENCE")?,
                jwks_url: settings.required("OAUTH_JWKS_URL")?,
                client_id: settings.required("OAUTH_CLIENT_ID")?,
                scopes: settings
                    .text("OAUTH_SCOPES")
                    .unwrap_or_else(|| "openid profile email".to_owned()),
                redirect_uri: settings.required("OAUTH_REDIRECT_URI")?,
            }),
            "cloudflare" => Self::Cloudflare(CloudflareSettings {
                team_domain: settings.required("CLOUDFLARE_TEAM_DOMAIN")?,
                audience: settings.required("CLOUDFLARE_AUDIENCE")?,
            }),
            other => bail!("AUTH_MODE is '{other}'; it can be none, oauth or cloudflare"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::tests::are_as_documented;

    #[test]
    fn settings_are_as_documented() {
        const BARE: [(&str, &str); 2] = [
            ("DATABASE_URL", "x"),
            (
                "SERVAL_SERVER_SECRET",
                "a secret for tests only, 32 characters or more",
            ),
        ];
        let [database, secret] = BARE;
        let oauth = [
            database,
            secret,
            ("AUTH_MODE", "oauth"),
            ("OAUTH_ISSUER", "x"),
            ("OAUTH_AUDIENCE", "x"),
            ("OAUTH_JWKS_URL", "x"),
            ("OAUTH_CLIENT_ID", "x"),
            ("OAUTH_REDIRECT_URI", "x"),
        ];
        let cloudflare = [
            database,
            secret,
            ("AUTH_MODE", "cloudflare"),
            ("CLOUDFLARE_TEAM_DOMAIN", "x"),
            ("CLOUDFLARE_AUDIENCE", "x"),
        ];
        are_as_documented(&[&BARE, &oauth, &cloudflare], |settings| {
            Ok(format!("{:?}", Config::read(&settings)?))
        });
    }

    /// Every link that was given out is signed with it.
    #[test]
    fn the_secret_is_used_byte_for_byte() {
        let secret = format!(" {}\n", "x".repeat(MIN_SECRET_LEN - 2));
        let settings = Settings(|name: &str| match name {
            "SERVAL_SERVER_SECRET" => Some(secret.clone()),
            "DATABASE_URL" => Some("x".to_owned()),
            _ => None,
        });
        assert_eq!(Config::read(&settings).unwrap().server_secret, secret);
    }

    #[test]
    fn a_short_secret_stops_the_start() {
        let settings = Settings(|name: &str| match name {
            "SERVAL_SERVER_SECRET" => Some("x".repeat(MIN_SECRET_LEN - 1)),
            _ => Some("x".to_owned()),
        });
        let refusal = Config::read(&settings).err().unwrap().to_string();
        assert_eq!(
            refusal,
            "SERVAL_SERVER_SECRET has 31 characters and needs 32 or more"
        );
    }
}
