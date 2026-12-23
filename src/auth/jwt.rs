use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use jsonwebtoken::{DecodingKey, Validation, decode, decode_header};
use reqwest::Client;
use serde::Deserialize;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::warn;

#[derive(Debug, Clone, Deserialize)]
pub struct Claims {
    pub sub: String,
    #[serde(default)]
    pub email: Option<String>,
}

/// Forged key ids cause at most one fetch in this time, and new key may wait this long.
const PAUSE: Duration = Duration::from_secs(30);
/// Withdrawn key stays valid this long at most, unless provider is down. New key does not wait for it.
const RENEW: Duration = Duration::from_secs(3600);

/// Known key never waits: lock on `keys` is held for lookup and swap only, not for fetch.
pub struct JwtValidator {
    issuer: String,
    audience: String,
    jwks_url: String,
    client: Client,
    keys: RwLock<HashMap<String, Arc<Key>>>,
    /// Held during fetch, so that others who miss a key wait for its result.
    fetched: Mutex<Option<Instant>>,
}

/// Key with what it accepts, built once: not per request.
struct Key {
    key: DecodingKey,
    checks: Validation,
}

impl Key {
    fn new(key: DecodingKey, issuer: &str, audience: &str) -> Self {
        let mut checks = Validation::new_for_family(key.family());
        checks.set_issuer(&[issuer]);
        checks.set_audience(&[audience]);
        // Else claim that is missing passes.
        checks.set_required_spec_claims(&["exp", "iss", "aud"]);
        Self { key, checks }
    }
}

impl JwtValidator {
    /// Does not wait for provider: delivery must work without it.
    pub fn new(issuer: String, audience: String, jwks_url: String) -> Result<Arc<Self>> {
        let client = Client::builder()
            .user_agent(concat!("serval-auth/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(5))
            .build()
            .context("failed to build HTTP client for JWT validation")?;

        let validator = Arc::new(Self {
            issuer,
            audience,
            jwks_url,
            client,
            keys: RwLock::default(),
            fetched: Mutex::default(),
        });
        tokio::spawn(Arc::clone(&validator).keep_keys_fresh());
        Ok(validator)
    }

    pub async fn validate(self: &Arc<Self>, token: &str) -> Result<Claims> {
        let header = decode_header(token).context("failed to parse token header")?;
        let kid = header
            .kid
            .ok_or_else(|| anyhow!("token header is missing 'kid'"))?;

        let key = self
            .decoding_key(&kid)
            .await
            .ok_or_else(|| anyhow!("no JWKS entry for key id {kid:?}"))?;

        let data = decode::<Claims>(token, &key.key, &key.checks)
            .context("token failed signature, claim, or expiry validation")?;
        Ok(data.claims)
    }

    async fn decoding_key(self: &Arc<Self>, kid: &str) -> Option<Arc<Key>> {
        let known = || self.keys.read().unwrap().get(kid).cloned();
        if let Some(key) = known() {
            return Some(key);
        }
        // Issuer may have rotated. Task: client that leaves must not cancel fetch for all.
        let _ = tokio::spawn(Arc::clone(self).refresh(PAUSE)).await;
        known()
    }

    async fn keep_keys_fresh(self: Arc<Self>) {
        loop {
            let fetched = Arc::clone(&self).refresh(Duration::ZERO).await;
            tokio::time::sleep(if fetched { RENEW } else { PAUSE }).await;
        }
    }

    /// Unless last one began less than `pause` ago. Old keys stay if it fails.
    async fn refresh(self: Arc<Self>, pause: Duration) -> bool {
        let mut last = self.fetched.lock().await;
        if last.is_some_and(|at| at.elapsed() < pause) {
            return false;
        }
        *last = Some(Instant::now());
        let fetched = self.fetch_keys().await;
        if let Err(e) = &fetched {
            warn!("could not fetch JWKS: {e:#}");
        }
        fetched.is_ok()
    }

    async fn fetch_keys(&self) -> Result<()> {
        let jwks: JwkSet = self
            .client
            .get(&self.jwks_url)
            .send()
            .await
            .context("failed to request JWKS")?
            .error_for_status()
            .context("JWKS endpoint returned an error status")?
            .json()
            .await
            .context("failed to parse JWKS response")?;

        let mut new_keys = HashMap::new();
        for jwk in jwks.keys {
            let Some(kid) = jwk.kid.clone() else {
                warn!("skipping JWKS entry without 'kid'");
                continue;
            };
            match jwk.decoding_key() {
                Ok(key) => {
                    let key = Key::new(key, &self.issuer, &self.audience);
                    new_keys.insert(kid, Arc::new(key));
                }
                Err(e) => warn!(kid, error = %e, "skipping unusable JWKS entry"),
            }
        }

        if new_keys.is_empty() {
            bail!("JWKS response contained no usable keys");
        }

        *self.keys.write().unwrap() = new_keys;
        Ok(())
    }

    /// No network in tests.
    #[cfg(test)]
    fn with_static_key(issuer: String, audience: String, kid: &str, key: DecodingKey) -> Arc<Self> {
        let key = Key::new(key, &issuer, &audience);
        let keys = HashMap::from([(kid.to_owned(), Arc::new(key))]);
        Arc::new(Self {
            issuer,
            audience,
            jwks_url: "https://unused.example/jwks".to_owned(),
            client: Client::new(),
            keys: RwLock::new(keys),
            fetched: Mutex::new(Some(Instant::now())),
        })
    }
}

#[derive(Debug, Deserialize)]
struct JwkSet {
    keys: Vec<Jwk>,
}

#[derive(Debug, Deserialize)]
struct Jwk {
    kid: Option<String>,
    kty: String,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    e: Option<String>,
    #[serde(default)]
    k: Option<String>,
}

impl Jwk {
    fn decoding_key(&self) -> Result<DecodingKey> {
        match self.kty.as_str() {
            "RSA" => {
                let n = self.n.as_deref().context("RSA key missing modulus 'n'")?;
                let e = self.e.as_deref().context("RSA key missing exponent 'e'")?;
                DecodingKey::from_rsa_components(n, e).context("invalid RSA JWKS components")
            }
            "oct" => {
                let k = self.k.as_deref().context("symmetric key missing 'k'")?;
                DecodingKey::from_base64_secret(k).context("invalid symmetric JWKS secret")
            }
            other => bail!("unsupported JWKS key type '{other}'"),
        }
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
    use serde_json::json;

    use super::*;

    const SECRET: &[u8] = b"serval-test-shared-secret";
    const KID: &str = "test-key";
    const ISSUER: &str = "https://issuer.example";
    const AUDIENCE: &str = "serval";

    fn validator() -> Arc<JwtValidator> {
        let key = DecodingKey::from_secret(SECRET).unwrap();
        JwtValidator::with_static_key(ISSUER.to_owned(), AUDIENCE.to_owned(), KID, key)
    }

    fn mint(claims: serde_json::Value) -> String {
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(KID.to_owned());
        encode(&header, &claims, &EncodingKey::from_secret(SECRET).unwrap()).unwrap()
    }

    fn future_exp() -> i64 {
        (chrono::Utc::now() + chrono::Duration::hours(1)).timestamp()
    }

    #[tokio::test]
    async fn accepts_valid_token() {
        let token = mint(json!({
            "sub": "user-123",
            "email": "u@example.com",
            "iss": ISSUER,
            "aud": AUDIENCE,
            "exp": future_exp(),
        }));
        let claims = validator().validate(&token).await.unwrap();
        assert_eq!(claims.sub, "user-123");
        assert_eq!(claims.email.as_deref(), Some("u@example.com"));
    }

    #[tokio::test]
    async fn rejects_expired_token() {
        let token = mint(json!({
            "sub": "user-123",
            "iss": ISSUER,
            "aud": AUDIENCE,
            "exp": (chrono::Utc::now() - chrono::Duration::hours(1)).timestamp(),
        }));
        assert!(validator().validate(&token).await.is_err());
    }

    #[tokio::test]
    async fn rejects_wrong_audience() {
        let token = mint(json!({
            "sub": "user-123",
            "iss": ISSUER,
            "aud": "some-other-service",
            "exp": future_exp(),
        }));
        assert!(validator().validate(&token).await.is_err());
    }

    #[tokio::test]
    async fn rejects_wrong_issuer() {
        let token = mint(json!({
            "sub": "user-123",
            "iss": "https://evil.example",
            "aud": AUDIENCE,
            "exp": future_exp(),
        }));
        assert!(validator().validate(&token).await.is_err());
    }

    #[tokio::test]
    async fn rejects_token_missing_exp() {
        let token = mint(json!({
            "sub": "user-123",
            "iss": ISSUER,
            "aud": AUDIENCE,
        }));
        assert!(
            validator().validate(&token).await.is_err(),
            "tokens without an expiry must be rejected"
        );
    }

    #[tokio::test]
    async fn rejects_unknown_kid_without_network() {
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some("rotated-away".to_owned());
        let token = encode(
            &header,
            &json!({
                "sub": "x",
                "iss": ISSUER,
                "aud": AUDIENCE,
                "exp": future_exp(),
            }),
            &EncodingKey::from_secret(SECRET).unwrap(),
        )
        .unwrap();
        assert!(validator().validate(&token).await.is_err());
    }

    #[test]
    fn rsa_jwk_builds_decoding_key() {
        let n = URL_SAFE_NO_PAD.encode([0xC0u8; 256]);
        let jwk = Jwk {
            kid: Some("r1".to_owned()),
            kty: "RSA".to_owned(),
            n: Some(n),
            e: Some(URL_SAFE_NO_PAD.encode([0x01, 0x00, 0x01])),
            k: None,
        };
        assert!(jwk.decoding_key().is_ok());
    }

    #[test]
    fn unsupported_kty_is_rejected() {
        let jwk = Jwk {
            kid: Some("e1".to_owned()),
            kty: "EC".to_owned(),
            n: None,
            e: None,
            k: None,
        };
        assert!(jwk.decoding_key().is_err());
    }
}
