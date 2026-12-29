//! Says who caller is. Who is admin comes from table `admins`, never from token.

mod token;

use std::sync::Arc;

use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use serde::Deserialize;
use serde_json::Value;

use self::token::TokenValidator;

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

#[derive(Debug, Clone)]
pub enum AuthConfig {
    None,
    Oauth(OAuthSettings),
    Cloudflare(CloudflareSettings),
}

#[derive(Debug, Clone)]
pub struct OAuthSettings {
    pub issuer: String,
    pub audience: String,
    /// Found with the issuer's discovery if absent.
    pub jwks_url: Option<String>,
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

#[derive(Debug, Clone)]
pub struct CloudflareSettings {
    pub team_domain: String,
    pub audience: String,
}

/// What Serval reads of a token. Email of another type says nothing.
#[derive(Deserialize)]
struct Claims {
    sub: String,
    #[serde(default)]
    email: Value,
}

/// Who asks. Only a verified token makes one, or `AUTH_MODE=none`.
#[derive(Debug, Clone)]
pub struct Caller {
    /// `sub`.
    pub user_id: String,
    /// For display only: never identity, never stored.
    pub email: Option<String>,
    /// `AUTH_MODE=none`: admin without a row.
    pub superuser: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("missing credentials")]
    MissingAuthorization,
    #[error("malformed credentials")]
    MalformedAuthorization,
    #[error("token validation failed: {0:#}")]
    InvalidToken(anyhow::Error),
}

#[derive(Debug, Clone, Copy)]
enum TokenSource {
    Bearer,
    CloudflareAccess,
}

struct JwtAuth {
    validator: Arc<TokenValidator>,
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
                let validator =
                    TokenValidator::start(&settings.issuer, &settings.audience, settings.jwks_url)?;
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
                let validator =
                    TokenValidator::cloudflare(&settings.team_domain, &settings.audience)?;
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

    pub async fn authenticate(&self, headers: &HeaderMap) -> Result<Caller, AuthError> {
        match &self.jwt {
            None => Ok(Caller {
                user_id: "local-dev".to_owned(),
                email: None,
                superuser: true,
            }),
            Some(JwtAuth { validator, source }) => {
                let token = extract_token(headers, *source)?;
                let claims = validator.validate::<Claims>(token).await;
                let claims = claims.map_err(AuthError::InvalidToken)?;
                Ok(Caller {
                    user_id: claims.sub,
                    email: claims.email.as_str().map(str::to_owned),
                    superuser: false,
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
    // Scheme has no case (RFC 9110).
    value
        .split_once(' ')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
        .map(|(_, token)| token.trim())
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

    #[test]
    fn a_bearer_token_is_read_in_every_form_that_clients_send() {
        for (value, expected) in [
            ("Bearer abc.def.ghi", Some("abc.def.ghi")),
            ("bearer  abc.def.ghi ", Some("abc.def.ghi")),
            ("Basic abc", None),
            ("abc.def.ghi", None),
            ("Bearer   ", None),
        ] {
            let headers = HeaderMap::from_iter([(AUTHORIZATION, value.parse().unwrap())]);
            assert_eq!(bearer_token(&headers).ok(), expected, "{value}");
        }
    }
}
