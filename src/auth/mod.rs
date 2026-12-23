//! Says who caller is. Who is admin comes from `users` table, never from token.

mod jwt;

use std::sync::Arc;
use std::time::Duration;

use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;

use self::jwt::JwtValidator;

const CF_ACCESS_HEADER: &str = "Cf-Access-Jwt-Assertion";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    None,
    Oauth,
    Cloudflare,
}

impl AuthMode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            AuthMode::None => "none",
            AuthMode::Oauth => "oauth",
            AuthMode::Cloudflare => "cloudflare",
        }
    }
}

pub enum AuthConfig {
    None,
    Oauth(OAuthSettings),
    Cloudflare(CloudflareSettings),
}

#[derive(Debug, Clone)]
pub struct OAuthSettings {
    pub issuer: String,
    pub audience: String,
    pub jwks_url: String,
    pub jwks_cache_ttl: Duration,
    pub client_id: String,
    pub scopes: String,
    pub redirect_uri: String,
}

#[derive(Debug, Clone)]
pub struct OAuthFrontendConfig {
    pub issuer_url: String,
    pub client_id: String,
    pub scopes: String,
    pub redirect_uri: String,
}

/// Issuer and key set follow from team domain: `<team_domain>/cdn-cgi/access/certs`.
#[derive(Debug, Clone)]
pub struct CloudflareSettings {
    pub team_domain: String,
    pub audience: String,
    pub certs_cache_ttl: Duration,
}

#[derive(Debug, Clone)]
pub struct Identity {
    pub user_id: String,
    pub email: Option<String>,
    /// Only `AuthMode::None` sets it.
    pub dev_superuser: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("missing credentials")]
    MissingAuthorization,
    #[error("malformed credentials")]
    MalformedAuthorization,
    #[error("token validation failed: {0}")]
    InvalidToken(String),
}

#[derive(Debug, Clone, Copy)]
enum TokenSource {
    Bearer,
    CloudflareAccess,
}

struct JwtAuth {
    validator: Arc<JwtValidator>,
    source: TokenSource,
}

pub struct AuthService {
    mode: AuthMode,
    jwt: Option<JwtAuth>,
    oauth_frontend: Option<OAuthFrontendConfig>,
}

impl AuthService {
    pub async fn new(config: AuthConfig) -> anyhow::Result<Self> {
        let (mode, jwt, oauth_frontend) = match config {
            AuthConfig::None => (AuthMode::None, None, None),
            AuthConfig::Oauth(settings) => {
                let oauth_frontend = OAuthFrontendConfig {
                    issuer_url: settings.issuer.clone(),
                    client_id: settings.client_id.clone(),
                    scopes: settings.scopes.clone(),
                    redirect_uri: settings.redirect_uri.clone(),
                };
                let validator = JwtValidator::new(
                    settings.issuer,
                    settings.audience,
                    settings.jwks_url,
                    settings.jwks_cache_ttl,
                )
                .await?;
                (
                    AuthMode::Oauth,
                    Some(JwtAuth {
                        validator,
                        source: TokenSource::Bearer,
                    }),
                    Some(oauth_frontend),
                )
            }
            AuthConfig::Cloudflare(settings) => {
                let issuer = settings.team_domain.trim_end_matches('/').to_owned();
                let certs_url = format!("{issuer}/cdn-cgi/access/certs");
                let validator = JwtValidator::new(
                    issuer,
                    settings.audience,
                    certs_url,
                    settings.certs_cache_ttl,
                )
                .await?;
                (
                    AuthMode::Cloudflare,
                    Some(JwtAuth {
                        validator,
                        source: TokenSource::CloudflareAccess,
                    }),
                    None,
                )
            }
        };
        Ok(Self {
            mode,
            jwt,
            oauth_frontend,
        })
    }

    #[must_use]
    pub fn mode(&self) -> AuthMode {
        self.mode
    }

    #[must_use]
    pub fn oauth_frontend(&self) -> Option<&OAuthFrontendConfig> {
        self.oauth_frontend.as_ref()
    }

    #[must_use]
    pub fn is_enforcing(&self) -> bool {
        self.jwt.is_some()
    }

    pub async fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, AuthError> {
        match &self.jwt {
            None => Ok(Identity {
                user_id: "local-dev".to_owned(),
                email: None,
                dev_superuser: true,
            }),
            Some(JwtAuth { validator, source }) => {
                let token = extract_token(headers, *source)?;
                let claims = validator
                    .validate(token)
                    .await
                    .map_err(|e| AuthError::InvalidToken(e.to_string()))?;
                Ok(Identity {
                    user_id: claims.sub,
                    email: claims.email,
                    dev_superuser: false,
                })
            }
        }
    }
}

fn extract_token(headers: &HeaderMap, source: TokenSource) -> Result<&str, AuthError> {
    match source {
        TokenSource::Bearer => bearer_token(headers),
        TokenSource::CloudflareAccess => cloudflare_token(headers),
    }
}

fn bearer_token(headers: &HeaderMap) -> Result<&str, AuthError> {
    let value = headers
        .get(AUTHORIZATION)
        .ok_or(AuthError::MissingAuthorization)?
        .to_str()
        .map_err(|_| AuthError::MalformedAuthorization)?;
    value
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or(AuthError::MalformedAuthorization)
}

fn cloudflare_token(headers: &HeaderMap) -> Result<&str, AuthError> {
    let value = headers
        .get(CF_ACCESS_HEADER)
        .ok_or(AuthError::MissingAuthorization)?
        .to_str()
        .map_err(|_| AuthError::MalformedAuthorization)?
        .trim();
    if value.is_empty() {
        return Err(AuthError::MalformedAuthorization);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn none_mode_yields_dev_superuser() {
        let service = AuthService::new(AuthConfig::None).await.unwrap();
        assert!(!service.is_enforcing());
        assert_eq!(service.mode(), AuthMode::None);
        let id = service.authenticate(&HeaderMap::new()).await.unwrap();
        assert_eq!(id.user_id, "local-dev");
        assert!(id.dev_superuser);
    }

    #[test]
    fn auth_mode_labels_are_stable() {
        assert_eq!(AuthMode::None.as_str(), "none");
        assert_eq!(AuthMode::Oauth.as_str(), "oauth");
        assert_eq!(AuthMode::Cloudflare.as_str(), "cloudflare");
    }

    #[test]
    fn bearer_token_requires_prefix() {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, "token-without-bearer".parse().unwrap());
        assert!(matches!(
            bearer_token(&headers),
            Err(AuthError::MalformedAuthorization)
        ));
    }

    #[test]
    fn bearer_token_rejects_empty() {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, "Bearer    ".parse().unwrap());
        assert!(matches!(
            bearer_token(&headers),
            Err(AuthError::MalformedAuthorization)
        ));
    }

    #[test]
    fn bearer_token_missing_header() {
        assert!(matches!(
            bearer_token(&HeaderMap::new()),
            Err(AuthError::MissingAuthorization)
        ));
    }

    #[test]
    fn bearer_token_extracts_value() {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, "Bearer abc.def.ghi".parse().unwrap());
        assert_eq!(bearer_token(&headers).unwrap(), "abc.def.ghi");
    }

    #[test]
    fn cloudflare_token_extracts_raw_jwt() {
        let mut headers = HeaderMap::new();
        headers.insert(CF_ACCESS_HEADER, "abc.def.ghi".parse().unwrap());
        assert_eq!(cloudflare_token(&headers).unwrap(), "abc.def.ghi");
    }

    #[test]
    fn cloudflare_token_missing_header() {
        assert!(matches!(
            cloudflare_token(&HeaderMap::new()),
            Err(AuthError::MissingAuthorization)
        ));
    }

    #[test]
    fn cloudflare_token_rejects_empty() {
        let mut headers = HeaderMap::new();
        headers.insert(CF_ACCESS_HEADER, "   ".parse().unwrap());
        assert!(matches!(
            cloudflare_token(&headers),
            Err(AuthError::MalformedAuthorization)
        ));
    }
}
