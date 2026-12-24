//! Both planes over HTTP, real PostgreSQL in Docker. Feature `integration` keeps plain `cargo test` free of Docker.
#![cfg(feature = "integration")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde_json::{Value, json};
use serval::api;
use serval::auth::{AuthConfig, AuthService, OAuthSettings};
use serval::cache::DeliveryCache;
use serval::crypto::IdSigner;
use serval::db::models::RouteId;
use serval::db::{self, Repository};
use serval::delivery;
use serval::state::{ControlState, DeliveryState};
use std::sync::Arc;
use std::time::Duration;
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, ImageExt};
use testcontainers_modules::postgres::Postgres;
use tokio::net::TcpListener;

/// Oldest supported major.
const POSTGRES_TAG: &str = "16-alpine";

const TEST_ID_SECRET: &str = "acceptance-suite-id-signing-secret-please";

/// Drop stops PostgreSQL.
struct Harness {
    control_base: String,
    data_base: String,
    client: reqwest::Client,
    signer: IdSigner,
    repo: Repository,
    pool: sqlx::PgPool,
    _pg: ContainerAsync<Postgres>,
}

fn route(id: &str) -> RouteId {
    RouteId::parse(id).expect("route id")
}

impl Harness {
    async fn start() -> Self {
        let pg = Postgres::default()
            .with_tag(POSTGRES_TAG)
            .start()
            .await
            .expect("failed to start postgres container");
        let host = pg.get_host().await.expect("container host");
        let port = pg
            .get_host_port_ipv4(5432)
            .await
            .expect("container port mapping");
        let database_url = format!("postgres://postgres:postgres@{host}:{port}/postgres");

        let pool = db::connect(&database_url, 8)
            .await
            .expect("failed to connect and migrate");
        let repo = Repository::new(pool.clone());

        let cache = DeliveryCache::new(32 * 1024 * 1024);
        let signer = IdSigner::new(TEST_ID_SECRET);
        let auth = Arc::new(
            AuthService::new(AuthConfig::None)
                .await
                .expect("auth service"),
        );

        let control_state = ControlState {
            repo: repo.clone(),
            cache: cache.clone(),
            auth,
            signer: signer.clone(),
            data_plane_url: None,
        };
        let data_state = DeliveryState {
            repo: repo.clone(),
            cache,
            signer: signer.clone(),
            loader: tokio::runtime::Handle::current(),
        };

        let control_base = serve(api::router(control_state)).await;
        let data_base = serve_data_plane(data_state).await;

        Self {
            control_base,
            data_base,
            client: reqwest::Client::new(),
            signer,
            repo,
            pool,
            _pg: pg,
        }
    }

    async fn create(&self, body: Value) -> Value {
        let resp = self
            .client
            .post(format!("{}/api/snippets", self.control_base))
            .json(&body)
            .send()
            .await
            .expect("create request");
        assert!(
            resp.status().is_success(),
            "create failed: {}",
            resp.status()
        );
        resp.json().await.expect("create json")
    }

    async fn update(&self, id: &str, content: &str) {
        let resp = self
            .client
            .patch(format!("{}/api/snippets/{id}", self.control_base))
            .json(&json!({ "content": content }))
            .send()
            .await
            .expect("update request");
        assert!(
            resp.status().is_success(),
            "update failed: {}",
            resp.status()
        );
    }

    async fn update_content_type(&self, id: &str, content_type: &str) {
        let resp = self
            .client
            .patch(format!("{}/api/snippets/{id}", self.control_base))
            .json(&json!({ "content_type": content_type }))
            .send()
            .await
            .expect("content-type update request");
        assert!(
            resp.status().is_success(),
            "content-type update failed: {}",
            resp.status()
        );
    }

    async fn update_title(&self, id: &str, title: &str) {
        let resp = self
            .client
            .patch(format!("{}/api/snippets/{id}", self.control_base))
            .json(&json!({ "title": title }))
            .send()
            .await
            .expect("title update request");
        assert!(
            resp.status().is_success(),
            "title update failed: {}",
            resp.status()
        );
    }

    async fn update_description(&self, id: &str, description: &str) {
        let resp = self
            .client
            .patch(format!("{}/api/snippets/{id}", self.control_base))
            .json(&json!({ "description": description }))
            .send()
            .await
            .expect("description update request");
        assert!(
            resp.status().is_success(),
            "description update failed: {}",
            resp.status()
        );
    }

    async fn detail(&self, id: &str) -> Value {
        let resp = self
            .client
            .get(format!("{}/api/snippets/{id}", self.control_base))
            .send()
            .await
            .expect("detail request");
        assert!(
            resp.status().is_success(),
            "detail failed: {}",
            resp.status()
        );
        resp.json().await.expect("detail json")
    }

    async fn version(&self, id: &str, hash: &str) -> Value {
        let resp = self
            .client
            .get(format!(
                "{}/api/snippets/{id}/versions/{hash}",
                self.control_base
            ))
            .send()
            .await
            .expect("version request");
        assert!(
            resp.status().is_success(),
            "version failed: {}",
            resp.status()
        );
        resp.json().await.expect("version json")
    }

    async fn restore(&self, id: &str, hash: &str) {
        let resp = self
            .client
            .post(format!("{}/api/snippets/{id}/restore", self.control_base))
            .json(&json!({ "target_hash": hash }))
            .send()
            .await
            .expect("restore request");
        assert!(
            resp.status().is_success(),
            "restore failed: {}",
            resp.status()
        );
    }

    async fn list(&self, query: &[(&str, &str)]) -> Value {
        let resp = self
            .client
            .get(format!("{}/api/snippets", self.control_base))
            .query(query)
            .send()
            .await
            .expect("list request");
        assert!(resp.status().is_success(), "list failed: {}", resp.status());
        resp.json().await.expect("list json")
    }

    async fn list_status(&self, query: &[(&str, &str)]) -> reqwest::StatusCode {
        self.client
            .get(format!("{}/api/snippets", self.control_base))
            .query(query)
            .send()
            .await
            .expect("list request")
            .status()
    }

    async fn history_page(&self, id: &str, query: &[(&str, &str)]) -> Value {
        let resp = self
            .client
            .get(format!("{}/api/snippets/{id}/history", self.control_base))
            .query(query)
            .send()
            .await
            .expect("history page request");
        assert!(
            resp.status().is_success(),
            "history page failed: {}",
            resp.status()
        );
        resp.json().await.expect("history page json")
    }

    async fn history_status(&self, id: &str, query: &[(&str, &str)]) -> reqwest::StatusCode {
        self.client
            .get(format!("{}/api/snippets/{id}/history", self.control_base))
            .query(query)
            .send()
            .await
            .expect("history page request")
            .status()
    }

    async fn deliver(&self, path: &str) -> (String, reqwest::header::HeaderMap) {
        let resp = self
            .client
            .get(format!("{}/{path}", self.data_base))
            .send()
            .await
            .expect("delivery request");
        assert!(
            resp.status().is_success(),
            "delivery failed: {}",
            resp.status()
        );
        let headers = resp.headers().clone();
        let body = resp.text().await.expect("delivery body");
        (body, headers)
    }

    async fn deliver_status(&self, path: &str) -> reqwest::StatusCode {
        self.client
            .get(format!("{}/{path}", self.data_base))
            .send()
            .await
            .expect("delivery request")
            .status()
    }

    async fn deliver_conditional(&self, path: &str, etag: &str) -> reqwest::Response {
        self.client
            .get(format!("{}/{path}", self.data_base))
            .header("If-None-Match", etag)
            .send()
            .await
            .expect("conditional delivery request")
    }

    async fn raw_status(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> reqwest::StatusCode {
        let mut req = self
            .client
            .request(method, format!("{}{path}", self.control_base));
        if let Some(b) = body {
            req = req.json(b);
        }
        req.send().await.expect("request").status()
    }

    async fn create_status(&self, body: Value) -> reqwest::StatusCode {
        self.client
            .post(format!("{}/api/snippets", self.control_base))
            .json(&body)
            .send()
            .await
            .expect("create request")
            .status()
    }
}

async fn serve_data_plane(state: DeliveryState) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(delivery::serve(listener, state, std::future::pending()));
    format!("http://{addr}")
}

async fn serve(router: axum::Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        axum::serve(listener, router).await.expect("serve");
    });
    format!("http://{addr}")
}

/// `oct` key: no RSA key pair needed, validation is real.
async fn start_jwks_server(secret: &[u8], kid: &str) -> String {
    let jwks = json!({
        "keys": [{
            "kty": "oct",
            "kid": kid,
            "k": STANDARD.encode(secret),
        }]
    });
    let router = axum::Router::new().route(
        "/jwks.json",
        axum::routing::get(move || {
            let jwks = jwks.clone();
            async move { axum::Json(jwks) }
        }),
    );
    format!("{}/jwks.json", serve(router).await)
}

/// `AuthMode::None` is always admin, so ownership needs real tokens.
struct OAuthHarness {
    control_base: String,
    client: reqwest::Client,
    repo: Repository,
    pool: sqlx::PgPool,
    jwt_secret: Vec<u8>,
    kid: String,
    issuer: String,
    audience: String,
    _pg: ContainerAsync<Postgres>,
}

impl OAuthHarness {
    async fn start() -> Self {
        let pg = Postgres::default()
            .with_tag(POSTGRES_TAG)
            .start()
            .await
            .expect("failed to start postgres container");
        let host = pg.get_host().await.expect("container host");
        let port = pg
            .get_host_port_ipv4(5432)
            .await
            .expect("container port mapping");
        let database_url = format!("postgres://postgres:postgres@{host}:{port}/postgres");

        let pool = db::connect(&database_url, 8)
            .await
            .expect("failed to connect and migrate");
        let repo = Repository::new(pool.clone());

        let jwt_secret = b"acceptance-suite-oauth-shared-secret".to_vec();
        let kid = "acceptance-test-key".to_owned();
        let issuer = "https://issuer.example.test".to_owned();
        let audience = "serval-acceptance".to_owned();
        let jwks_url = start_jwks_server(&jwt_secret, &kid).await;

        let auth = Arc::new(
            AuthService::new(AuthConfig::Oauth(OAuthSettings {
                issuer: issuer.clone(),
                audience: audience.clone(),
                jwks_url,
                client_id: "test-client".to_owned(),
                scopes: "openid".to_owned(),
                redirect_uri: "http://localhost/callback".to_owned(),
            }))
            .await
            .expect("oauth auth service"),
        );

        let cache = DeliveryCache::new(32 * 1024 * 1024);
        let signer = IdSigner::new(TEST_ID_SECRET);
        let control_state = ControlState {
            repo: repo.clone(),
            cache,
            auth,
            signer,
            data_plane_url: None,
        };
        let control_base = serve(api::router(control_state)).await;

        Self {
            control_base,
            client: reqwest::Client::new(),
            repo,
            pool,
            jwt_secret,
            kid,
            issuer,
            audience,
            _pg: pg,
        }
    }

    fn token(&self, sub: &str) -> String {
        self.token_with_exp(sub, chrono::Utc::now() + chrono::Duration::hours(1))
    }

    fn token_with_exp(&self, sub: &str, exp: chrono::DateTime<chrono::Utc>) -> String {
        self.sign(json!({ "sub": sub, "exp": exp.timestamp() }))
    }

    fn sign(&self, mut claims: Value) -> String {
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(self.kid.clone());
        claims["iss"] = json!(self.issuer);
        claims["aud"] = json!(self.audience);
        encode(
            &header,
            &claims,
            &EncodingKey::from_secret(&self.jwt_secret).unwrap(),
        )
        .expect("mint jwt")
    }

    async fn create_as(&self, sub: &str, body: Value) -> Value {
        let resp = self
            .client
            .post(format!("{}/api/snippets", self.control_base))
            .bearer_auth(self.token(sub))
            .json(&body)
            .send()
            .await
            .expect("create request");
        assert!(
            resp.status().is_success(),
            "create failed: {}",
            resp.status()
        );
        resp.json().await.expect("create json")
    }

    async fn status_as(
        &self,
        sub: Option<&str>,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> reqwest::StatusCode {
        let mut req = self
            .client
            .request(method, format!("{}{path}", self.control_base));
        if let Some(s) = sub {
            req = req.bearer_auth(self.token(s));
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        req.send().await.expect("request").status()
    }

    /// Titles, in order of list.
    async fn titles_as(&self, sub: &str, query: &[(&str, &str)]) -> Vec<String> {
        let resp = self
            .client
            .get(format!("{}/api/snippets", self.control_base))
            .bearer_auth(self.token(sub))
            .query(query)
            .send()
            .await
            .expect("list request");
        assert_eq!(resp.status(), reqwest::StatusCode::OK, "{sub} {query:?}");
        let page: Value = resp.json().await.expect("list json");
        let snippets = page["snippets"].as_array().expect("snippets");
        snippets
            .iter()
            .map(|s| s["title"].as_str().expect("title").to_owned())
            .collect()
    }
}

#[tokio::test]
async fn cross_thread_invalidation() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "version one" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (body, _) = h.deliver(&id).await;
    assert_eq!(body, "version one");

    h.update(&id, "version two").await;

    let (body, _) = h.deliver(&id).await;
    assert_eq!(body, "version two", "cache was not evicted on update");
}

/// Client leaves while PostgreSQL commits: edit is saved, so it must be served.
#[tokio::test]
async fn an_edit_whose_client_left_is_served() {
    let h = Harness::start().await;
    let created = h.create(json!({ "content": "version one" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    h.deliver(&id).await;

    for statement in [
        "CREATE FUNCTION slow_commit() RETURNS trigger LANGUAGE plpgsql AS
         $$ BEGIN PERFORM pg_sleep(1); RETURN NULL; END $$",
        "CREATE CONSTRAINT TRIGGER slow_commit AFTER INSERT ON pointer_history
         DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION slow_commit()",
    ] {
        sqlx::query(statement).execute(&h.pool).await.unwrap();
    }
    let gone = h
        .client
        .patch(format!("{}/api/snippets/{id}", h.control_base))
        .json(&json!({ "content": "version two" }))
        .timeout(Duration::from_millis(300))
        .send()
        .await;
    assert!(gone.is_err_and(|error| error.is_timeout()));

    while h.repo.history_count(&route(&id)).await.unwrap() < 2 {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Eviction follows commit.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.deliver(&id).await.0, "version two");
}

#[tokio::test]
async fn tolerant_rendering() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "{{uuid}} on {{port}}" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (body, _) = h.deliver(&format!("{id}?port=8080")).await;
    assert_eq!(body, "{{uuid}} on 8080");
}

#[tokio::test]
async fn content_addressed_delivery() {
    let h = Harness::start().await;

    let content = "deterministic content";
    let expected = h.signer.content_id(content);

    let created = h.create(json!({ "content": content })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    assert_eq!(id.len(), 64);
    assert_ne!(
        id, expected,
        "snippet ids must be random, not the content id"
    );

    let detail = h.detail(&id).await;
    let hash = detail["history"][0]["target_hash"]
        .as_str()
        .expect("target_hash")
        .to_owned();
    assert_eq!(hash, expected, "version hash is not the signed content id");
    assert_eq!(hash.len(), 64);
    assert!(
        h.signer.verify(&hash),
        "content hash must carry a valid MAC"
    );

    let (body, headers) = h.deliver(&format!("{hash}/snippet.json")).await;
    assert_eq!(body, content);
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("application/json")
    );
    let cache_control = headers
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        cache_control.contains("immutable"),
        "a content-addressed version must be immutably cached, got {cache_control:?}"
    );
}

#[tokio::test]
async fn restore_repoints_and_appends_history() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "original" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    h.update(&id, "edited").await;

    let detail = h.detail(&id).await;
    let history = detail["history"].as_array().expect("history");
    assert_eq!(history.len(), 2);
    let original_hash = history
        .last()
        .and_then(|e| e["target_hash"].as_str())
        .expect("original hash")
        .to_owned();

    let version = h.version(&id, &original_hash).await;
    assert_eq!(version["content"], json!("original"));

    h.restore(&id, &original_hash).await;
    let (body, _) = h.deliver(&id).await;
    assert_eq!(body, "original", "restore did not repoint the snippet");

    let detail = h.detail(&id).await;
    assert_eq!(
        detail["history_count"].as_u64(),
        Some(3),
        "restore must append a new version, not rewrite history"
    );
}

#[tokio::test]
async fn forged_ids_are_rejected_by_the_data_plane() {
    let h = Harness::start().await;

    // Right shape, wrong MAC.
    let forged = "A".repeat(64);
    assert_eq!(
        h.deliver_status(&forged).await,
        reqwest::StatusCode::NOT_FOUND,
        "an id with an invalid MAC must be rejected"
    );

    let alien = IdSigner::new("a-totally-different-deployment-secret-xx").random_id();
    assert_eq!(
        h.deliver_status(&alien).await,
        reqwest::StatusCode::NOT_FOUND,
        "an id signed by another secret must be rejected"
    );

    let created = h.create(json!({ "content": "genuine" })).await;
    let id = created["id"].as_str().expect("id");
    assert!(h.signer.verify(id), "harness must mint valid ids");
    let (body, _) = h.deliver(id).await;
    assert_eq!(body, "genuine");
}

#[tokio::test]
async fn infinite_ledger() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    for i in 1..=100 {
        h.update(&id, &format!("v{i}")).await;
    }

    let detail = h.detail(&id).await;
    assert_eq!(
        detail["history_count"].as_u64(),
        Some(101),
        "ledger must retain every version"
    );
}

#[tokio::test]
async fn content_type_update_is_metadata_only() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "{ \"k\": 1 }" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (_, headers) = h.deliver(&id).await;
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("text/plain; charset=utf-8"),
        "default stored content type should serve verbatim"
    );

    h.update_content_type(&id, "application/json").await;

    let detail = h.detail(&id).await;
    assert_eq!(detail["content_type"], json!("application/json"));
    assert_eq!(
        detail["history_count"].as_u64(),
        Some(1),
        "changing content type must not append a version"
    );

    let (_, headers) = h.deliver(&id).await;
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("application/json"),
        "cache was not evicted on a content-type update"
    );
}

#[tokio::test]
async fn title_and_description_are_metadata_only() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "data" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    assert!(
        created["title"].is_null(),
        "title should be null on creation"
    );
    assert!(
        created["description"].is_null(),
        "description should be null on creation"
    );

    h.update_title(&id, "My Snippet").await;
    h.update_description(&id, "A test snippet").await;

    let detail = h.detail(&id).await;
    assert_eq!(detail["title"], json!("My Snippet"));
    assert_eq!(detail["description"], json!("A test snippet"));
    assert_eq!(
        detail["history_count"].as_u64(),
        Some(1),
        "annotation updates must not append a version"
    );

    let created2 = h
        .create(json!({
            "content": "v1",
            "title": "Inline Title",
            "description": "  Trimmed  "
        }))
        .await;
    assert_eq!(created2["title"], json!("Inline Title"));
    assert_eq!(
        created2["description"],
        json!("Trimmed"),
        "leading/trailing whitespace should be stripped"
    );

    let id2 = created2["id"].as_str().expect("id2").to_owned();
    h.update_title(&id2, "").await;
    let detail2 = h.detail(&id2).await;
    assert!(
        detail2["title"].is_null(),
        "empty title update should clear the annotation"
    );

    assert_eq!(detail2["description"], json!("Trimmed"));
    assert_eq!(
        detail2["history_count"].as_u64(),
        Some(1),
        "clearing a title must not append a version"
    );
}

/// Longest that page allows, in script that takes most bytes. Then one byte more than server allows.
#[tokio::test]
async fn whatever_the_page_allows_is_saved_whole() {
    let h = Harness::start().await;
    let longest = |units: usize| "\u{5b57}".repeat(units);
    let body =
        json!({ "content": longest(2 << 20), "title": longest(256), "description": longest(4096) });
    let created = h.create(body.clone()).await;
    let id = created["id"].as_str().expect("id");
    let detail = h.detail(id).await;
    assert!(detail["title"] == body["title"] && detail["description"] == body["description"]);
    assert!(body["content"] == h.deliver(id).await.0);
    // 2 MiB of these take 12 MiB as JSON
    h.create(json!({ "content": "\u{1}".repeat(2 << 20) }))
        .await;

    for (field, most) in [
        ("title", 1 << 10),
        ("content_type", 1 << 10),
        ("description", 16 << 10),
        ("content", 8 << 20),
    ] {
        let mut body = json!({ "content": "x" });
        body[field] = json!("a".repeat(most));
        assert_eq!(
            h.create_status(body.clone()).await,
            reqwest::StatusCode::CREATED,
            "{field}"
        );
        body[field] = json!("a".repeat(most + 1));
        assert_eq!(
            h.create_status(body).await,
            reqwest::StatusCode::BAD_REQUEST,
            "{field}"
        );
    }
    let body = json!({ "content": "a".repeat(16 << 20) });
    assert_eq!(
        h.create_status(body).await,
        reqwest::StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[tokio::test]
async fn etag_and_conditional_get() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "etag payload" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (_, headers) = h.deliver(&id).await;
    let etag = headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("ETag header must be present on 200")
        .to_owned();
    assert!(
        etag.starts_with('"') && etag.ends_with('"'),
        "ETag must be a double-quoted strong validator, got {etag:?}"
    );

    let resp = h.deliver_conditional(&id, &etag).await;
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::NOT_MODIFIED,
        "matching ETag must yield 304"
    );
    let body = resp.bytes().await.expect("304 bytes");
    assert!(body.is_empty(), "304 must have no body");
}

#[tokio::test]
async fn conditional_get_reflects_update() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "before" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (_, headers) = h.deliver(&id).await;
    let old_etag = headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("ETag on first 200")
        .to_owned();

    h.update(&id, "after").await;

    let resp = h.deliver_conditional(&id, &old_etag).await;
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::OK,
        "stale ETag must not 304 after an update"
    );
    let new_headers = resp.headers().clone();
    let body = resp.text().await.expect("200 body");
    assert_eq!(body, "after");

    let new_etag = new_headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("ETag on second 200")
        .to_owned();
    assert_ne!(old_etag, new_etag, "ETag must change when content changes");
}

#[tokio::test]
async fn immutable_etag_is_id_and_304_is_instant() {
    let h = Harness::start().await;

    let content = "immutable content for etag test";
    let hash = h.signer.content_id(content);

    h.create(json!({ "content": content })).await;

    let (_, headers) = h.deliver(&hash).await;
    let etag = headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("ETag on immutable 200")
        .to_owned();

    assert_eq!(
        etag,
        format!("\"{}\"", hash),
        "immutable ETag must equal the double-quoted id"
    );

    let resp = h.deliver_conditional(&hash, &etag).await;
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::NOT_MODIFIED,
        "immutable INM shortcut must yield 304"
    );
}

/// Eviction cannot reach caches in front, so they must ask.
#[tokio::test]
async fn cache_control_mutable_is_no_cache() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "no-cache payload" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (_, headers) = h.deliver(&id).await;
    let cc = headers
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();

    assert_eq!(
        cc, "no-cache",
        "mutable route must carry no-cache in Cache-Control, got {cc:?}"
    );
}

#[tokio::test]
async fn list_snippets_pages_without_overlap() {
    let h = Harness::start().await;

    let mut ids = Vec::new();
    for i in 0..5 {
        let created = h.create(json!({ "content": format!("snippet {i}") })).await;
        ids.push(created["id"].as_str().expect("id").to_owned());
    }

    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut query = vec![("limit", "2")];
        if let Some(c) = cursor.as_deref() {
            query.push(("cursor", c));
        }
        let page = h.list(&query).await;
        let snippets = page["snippets"].as_array().expect("snippets");
        assert!(snippets.len() <= 2, "page must respect limit");
        for s in snippets {
            seen.push(s["id"].as_str().expect("id").to_owned());
        }
        cursor = page["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }

    seen.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(
        seen, expected,
        "cursor traversal must visit every route exactly once"
    );
}

/// Time of newest version stands twice: in its row and in ledger.
#[tokio::test]
async fn a_new_version_moves_a_snippet_to_the_top() {
    let h = Harness::start().await;
    let mut ids = Vec::new();
    for title in ["first", "second"] {
        let created = h.create(json!({ "content": "one", "title": title })).await;
        ids.push(created["id"].as_str().unwrap().to_owned());
    }
    let id = ids[0].as_str();
    let top = async || {
        let list = h.list(&[]).await["snippets"].clone();
        for snippet in list.as_array().unwrap() {
            let newest = &h.detail(snippet["id"].as_str().unwrap()).await["history"][0];
            assert_eq!(snippet["updated_at"], newest["changed_at"]);
        }
        list[0]["id"].as_str().unwrap().to_owned()
    };

    assert_eq!(top().await, ids[1]);
    h.update_title(id, "renamed").await;
    assert_eq!(top().await, ids[1], "a title is no version");
    h.update(id, "two").await;
    assert_eq!(top().await, ids[0]);

    h.update(&ids[1], "two").await;
    let one = h.detail(id).await["history"][1]["target_hash"].clone();
    h.restore(id, one.as_str().unwrap()).await;
    assert_eq!(top().await, ids[0]);
}

#[tokio::test]
async fn list_snippets_rejects_invalid_limit_and_cursor() {
    let h = Harness::start().await;

    let asked = h.list(&[("limit", "1000")]).await;
    assert_eq!(asked["limit"], json!(50), "a larger limit is lowered");
    assert_eq!(
        h.list_status(&[("limit", "not-a-number")]).await,
        reqwest::StatusCode::BAD_REQUEST,
        "non-numeric limit must be rejected"
    );
    assert_eq!(
        h.list_status(&[("cursor", "not a valid cursor")]).await,
        reqwest::StatusCode::BAD_REQUEST,
        "malformed cursor must be rejected"
    );
}

/// Two numbers, counted apart.
#[tokio::test]
async fn snippet_detail_caps_history_page_but_reports_exact_count() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    for i in 1..=12 {
        h.update(&id, &format!("v{i}")).await;
    }

    let resp = h
        .client
        .get(format!("{}/api/snippets/{id}?limit=5", h.control_base))
        .send()
        .await
        .expect("detail request");
    assert!(resp.status().is_success());
    let detail: Value = resp.json().await.expect("detail json");

    assert_eq!(detail["history_count"].as_u64(), Some(13));
    let history = detail["history"].as_array().expect("history");
    assert_eq!(history.len(), 5, "embedded history page must respect limit");
    assert!(
        detail["history_next_cursor"].as_str().is_some(),
        "more history remains, so a next_cursor must be present"
    );
    assert_eq!(history[0]["is_current"], json!(true));
    assert_eq!(history[0]["version_number"], json!(13));
}

#[tokio::test]
async fn history_pagination_covers_full_ledger_with_stable_version_numbers() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    for i in 1..=100 {
        h.update(&id, &format!("v{i}")).await;
    }

    let detail = h.detail(&id).await;
    assert_eq!(detail["history_count"].as_u64(), Some(101));
    let mut version_numbers = Vec::new();
    for item in detail["history"].as_array().expect("history") {
        version_numbers.push(item["version_number"].as_i64().expect("version_number"));
    }
    assert_eq!(version_numbers[0], 101, "newest entry is version 101");
    assert_eq!(detail["history"][0]["is_current"], json!(true));

    let mut cursor = detail["history_next_cursor"]
        .as_str()
        .map(str::to_owned)
        .expect("more history to page through");
    loop {
        let page = h.history_page(&id, &[("cursor", &cursor)]).await;
        for item in page["history"].as_array().expect("history") {
            assert_eq!(
                item["is_current"],
                json!(false),
                "only the newest entry may be current"
            );
            version_numbers.push(item["version_number"].as_i64().expect("version_number"));
        }
        match page["next_cursor"].as_str() {
            Some(next) => cursor = next.to_owned(),
            None => break,
        }
    }

    assert_eq!(
        version_numbers.len(),
        101,
        "every ledger row must be visited exactly once"
    );
    let expected: Vec<i64> = (1..=101).rev().collect();
    assert_eq!(
        version_numbers, expected,
        "version numbers must be stable and strictly decreasing across pages"
    );
}

#[tokio::test]
async fn history_page_rejects_invalid_limit_and_cursor() {
    let h = Harness::start().await;

    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    // Else list has no next page, so no cursor.
    h.create(json!({ "content": "other snippet" })).await;

    let asked = h.history_page(&id, &[("limit", "1000")]).await;
    assert_eq!(asked["limit"], json!(50));
    assert_eq!(
        h.history_status(&id, &[("cursor", "garbage")]).await,
        reqwest::StatusCode::BAD_REQUEST,
        "malformed cursor must be rejected"
    );

    let list_page = h.list(&[("limit", "1")]).await;
    let list_cursor = list_page["next_cursor"]
        .as_str()
        .expect("two routes exist, so the list page must have a next_cursor");
    assert_eq!(
        h.history_status(&id, &[("cursor", list_cursor)]).await,
        reqwest::StatusCode::BAD_REQUEST,
        "a snippets-list cursor must not be accepted by the history endpoint"
    );
}

/// `403`, not `404`: existence is no secret, content is.
#[tokio::test]
async fn ownership_forbids_cross_user_access() {
    let h = OAuthHarness::start().await;

    let created = h
        .create_as("alice", json!({ "content": "alice's secret" }))
        .await;
    let id = created["id"].as_str().expect("id").to_owned();

    let cases: Vec<(reqwest::Method, String, Option<Value>)> = vec![
        (reqwest::Method::GET, format!("/api/snippets/{id}"), None),
        (
            reqwest::Method::PATCH,
            format!("/api/snippets/{id}"),
            Some(json!({ "content": "hijacked" })),
        ),
        (
            reqwest::Method::GET,
            format!("/api/snippets/{id}/history"),
            None,
        ),
        (
            reqwest::Method::GET,
            format!("/api/snippets/{id}/versions/{}", "A".repeat(64)),
            None,
        ),
        (
            reqwest::Method::POST,
            format!("/api/snippets/{id}/restore"),
            Some(json!({ "target_hash": "A".repeat(64) })),
        ),
    ];
    for (method, path, body) in cases {
        let status = h
            .status_as(Some("bob"), method.clone(), &path, body.as_ref())
            .await;
        assert_eq!(
            status,
            reqwest::StatusCode::FORBIDDEN,
            "bob must be forbidden from {method} {path} on alice's snippet, got {status}"
        );
    }

    let resp = h
        .client
        .get(format!("{}/api/snippets", h.control_base))
        .bearer_auth(h.token("bob"))
        .send()
        .await
        .expect("bob's list request");
    assert!(resp.status().is_success());
    let page: Value = resp.json().await.expect("list json");
    assert_eq!(
        page["snippets"].as_array().expect("snippets").len(),
        0,
        "bob must not see alice's snippets in his own listing"
    );
}

#[tokio::test]
async fn admins_list_and_search_everyone_and_others_themselves() {
    let h = OAuthHarness::start().await;
    h.repo.promote("root").await.unwrap();
    let mut ids = Vec::new();
    for (sub, title) in [
        ("ann", "Router ÉTÉ"),
        ("joe", "router 100%"),
        ("ann", "50 routers"),
        ("root", "a_b\\c"),
    ] {
        let body = json!({ "content": "text", "title": title });
        ids.push(h.create_as(sub, body).await["id"].clone());
    }
    let joes = ids[1].as_str().unwrap();

    type Query<'a> = &'a [(&'a str, &'a str)];
    let cases: [(&str, Query<'_>, &[&str]); 14] = [
        (
            "root",
            &[],
            &["a_b\\c", "50 routers", "router 100%", "Router ÉTÉ"],
        ),
        ("ann", &[], &["50 routers", "Router ÉTÉ"]),
        ("eve", &[], &[]),
        (
            "root",
            &[("q", " ROUTER ")],
            &["50 routers", "router 100%", "Router ÉTÉ"],
        ),
        ("ann", &[("q", "router")], &["50 routers", "Router ÉTÉ"]),
        ("ann", &[("q", "été")], &["Router ÉTÉ"]),
        // Wildcards of `LIKE` are plain text.
        ("root", &[("q", "0%")], &["router 100%"]),
        ("root", &[("q", "a_b\\")], &["a_b\\c"]),
        ("root", &[("q", &joes[8..40])], &["router 100%"]),
        ("ann", &[("q", &joes[8..40])], &[]),
        ("root", &[("owner_id", "joe")], &["router 100%"]),
        ("root", &[("owner_id", "ann"), ("q", "50")], &["50 routers"]),
        ("ann", &[("owner_id", "ann"), ("q", "50")], &["50 routers"]),
        // Someone else's, asked for by name: narrows own ones to none.
        ("ann", &[("owner_id", "joe")], &[]),
    ];
    for (sub, query, expected) in cases {
        assert_eq!(h.titles_as(sub, query).await, expected, "{sub} {query:?}");
    }

    for (q, status) in [("a".repeat(1024), 200), ("a".repeat(1025), 400)] {
        let path = format!("/api/snippets?q={q}");
        let found = h.status_as(Some("ann"), reqwest::Method::GET, &path, None);
        assert_eq!(found.await, status);
    }
}

#[tokio::test]
async fn admin_role_grants_cross_user_access() {
    let h = OAuthHarness::start().await;

    let created = h
        .create_as("alice", json!({ "content": "alice's content" }))
        .await;
    let id = created["id"].as_str().expect("id").to_owned();

    assert_eq!(
        h.status_as(
            Some("bob"),
            reqwest::Method::GET,
            &format!("/api/snippets/{id}"),
            None
        )
        .await,
        reqwest::StatusCode::FORBIDDEN,
        "bob must be forbidden before promotion"
    );

    h.repo.promote("bob").await.expect("grant admin");

    assert_eq!(
        h.status_as(
            Some("bob"),
            reqwest::Method::GET,
            &format!("/api/snippets/{id}"),
            None
        )
        .await,
        reqwest::StatusCode::OK,
        "an admin must be able to read another user's snippet"
    );
    assert_eq!(
        h.status_as(
            Some("bob"),
            reqwest::Method::PATCH,
            &format!("/api/snippets/{id}"),
            Some(&json!({ "content": "admin edit" })),
        )
        .await,
        reqwest::StatusCode::OK,
        "an admin must be able to write another user's snippet"
    );

    assert_eq!(h.repo.admins().await.unwrap(), ["bob"]);
    h.repo.demote("bob").await.expect("revoke admin");
    assert_eq!(
        h.status_as(
            Some("bob"),
            reqwest::Method::GET,
            &format!("/api/snippets/{id}"),
            None
        )
        .await,
        reqwest::StatusCode::FORBIDDEN,
        "bob must be forbidden again, with the token he has"
    );
}

#[tokio::test]
async fn invalid_or_expired_tokens_are_rejected() {
    let h = OAuthHarness::start().await;
    let me = format!("{}/api/me", h.control_base);

    let resp = h.client.get(&me).send().await.expect("no-auth request");
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::UNAUTHORIZED,
        "missing credentials must be rejected"
    );

    let resp = h
        .client
        .get(&me)
        .header("Authorization", "Basic dXNlcjpwYXNz")
        .send()
        .await
        .expect("non-bearer request");
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::UNAUTHORIZED,
        "a non-bearer scheme must be rejected"
    );

    let expired = h.token_with_exp("alice", chrono::Utc::now() - chrono::Duration::hours(1));
    let resp = h
        .client
        .get(&me)
        .bearer_auth(expired)
        .send()
        .await
        .expect("expired-token request");
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::UNAUTHORIZED,
        "an expired token must be rejected"
    );

    let mut wrong_aud_header = Header::new(Algorithm::HS256);
    wrong_aud_header.kid = Some(h.kid.clone());
    let wrong_aud_claims = json!({
        "sub": "alice",
        "iss": h.issuer,
        "aud": "some-other-audience",
        "exp": (chrono::Utc::now() + chrono::Duration::hours(1)).timestamp(),
    });
    let wrong_aud = encode(
        &wrong_aud_header,
        &wrong_aud_claims,
        &EncodingKey::from_secret(&h.jwt_secret).unwrap(),
    )
    .expect("mint wrong-audience jwt");
    let resp = h
        .client
        .get(&me)
        .bearer_auth(wrong_aud)
        .send()
        .await
        .expect("wrong-audience request");
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::UNAUTHORIZED,
        "a token for a different audience must be rejected"
    );

    let mut unknown_kid_header = Header::new(Algorithm::HS256);
    unknown_kid_header.kid = Some("no-such-key".to_owned());
    let unknown_kid_claims = json!({
        "sub": "alice",
        "iss": h.issuer,
        "aud": h.audience,
        "exp": (chrono::Utc::now() + chrono::Duration::hours(1)).timestamp(),
    });
    let unknown_kid = encode(
        &unknown_kid_header,
        &unknown_kid_claims,
        &EncodingKey::from_secret(&h.jwt_secret).unwrap(),
    )
    .expect("mint unknown-kid jwt");
    let resp = h
        .client
        .get(&me)
        .bearer_auth(unknown_kid)
        .send()
        .await
        .expect("unknown-kid request");
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::UNAUTHORIZED,
        "a token with an unrecognized key id must be rejected"
    );

    let resp = h
        .client
        .get(&me)
        .bearer_auth(h.token("alice"))
        .send()
        .await
        .expect("valid-token request");
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let me_body: Value = resp.json().await.expect("me json");
    assert_eq!(me_body["user_id"], json!("alice"));
    assert_eq!(me_body["is_admin"], json!(false));
}

#[tokio::test]
async fn not_found_sweep_for_nonexistent_route() {
    let h = Harness::start().await;
    let nonexistent = h.signer.random_id();
    let some_hash = h.signer.content_id("irrelevant content");

    let cases: Vec<(reqwest::Method, String, Option<Value>)> = vec![
        (
            reqwest::Method::GET,
            format!("/api/snippets/{nonexistent}"),
            None,
        ),
        (
            reqwest::Method::PATCH,
            format!("/api/snippets/{nonexistent}"),
            Some(json!({ "content": "x" })),
        ),
        (
            reqwest::Method::GET,
            format!("/api/snippets/{nonexistent}/history"),
            None,
        ),
        (
            reqwest::Method::GET,
            format!("/api/snippets/{nonexistent}/versions/{some_hash}"),
            None,
        ),
        (
            reqwest::Method::POST,
            format!("/api/snippets/{nonexistent}/restore"),
            Some(json!({ "target_hash": some_hash })),
        ),
    ];
    for (method, path, body) in cases {
        let status = h.raw_status(method.clone(), &path, body.as_ref()).await;
        assert_eq!(
            status,
            reqwest::StatusCode::NOT_FOUND,
            "{method} {path} on a nonexistent route must 404, got {status}"
        );
    }
}

#[tokio::test]
async fn malformed_ids_are_bad_request_not_not_found() {
    let h = Harness::start().await;
    let too_short = "abc";
    let illegal_chars = "!".repeat(64);
    let valid_hash = h.signer.content_id("whatever");

    for bad in [too_short, illegal_chars.as_str()] {
        assert_eq!(
            h.raw_status(reqwest::Method::GET, &format!("/api/snippets/{bad}"), None)
                .await,
            reqwest::StatusCode::BAD_REQUEST,
            "malformed route id {bad:?} must 400, not 404"
        );
        assert_eq!(
            h.raw_status(
                reqwest::Method::GET,
                &format!("/api/snippets/{bad}/versions/{valid_hash}"),
                None
            )
            .await,
            reqwest::StatusCode::BAD_REQUEST,
            "malformed route id {bad:?} in a version fetch must 400"
        );
    }

    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id");
    assert_eq!(
        h.raw_status(
            reqwest::Method::GET,
            &format!("/api/snippets/{id}/versions/{too_short}"),
            None
        )
        .await,
        reqwest::StatusCode::BAD_REQUEST,
        "malformed hash in a version fetch must 400"
    );
    assert_eq!(
        h.raw_status(
            reqwest::Method::POST,
            &format!("/api/snippets/{id}/restore"),
            Some(&json!({ "target_hash": too_short })),
        )
        .await,
        reqwest::StatusCode::BAD_REQUEST,
        "malformed target_hash in a restore body must 400"
    );
}

/// Blocks are shared between routes, ledgers are not.
#[tokio::test]
async fn version_and_restore_are_scoped_to_their_own_route() {
    let h = Harness::start().await;

    let a = h.create(json!({ "content": "route A v0" })).await;
    let a_id = a["id"].as_str().expect("id").to_owned();
    h.update(&a_id, "route A v1").await;
    let a_detail = h.detail(&a_id).await;
    let a_original_hash = a_detail["history"][1]["target_hash"]
        .as_str()
        .expect("original hash")
        .to_owned();

    let b = h.create(json!({ "content": "route B v0" })).await;
    let b_id = b["id"].as_str().expect("id").to_owned();

    let v = h.version(&a_id, &a_original_hash).await;
    assert_eq!(v["content"], json!("route A v0"));

    assert_eq!(
        h.raw_status(
            reqwest::Method::GET,
            &format!("/api/snippets/{b_id}/versions/{a_original_hash}"),
            None
        )
        .await,
        reqwest::StatusCode::NOT_FOUND,
        "a hash belonging to another route must not be readable through this route's id"
    );

    assert_eq!(
        h.raw_status(
            reqwest::Method::POST,
            &format!("/api/snippets/{b_id}/restore"),
            Some(&json!({ "target_hash": a_original_hash })),
        )
        .await,
        reqwest::StatusCode::BAD_REQUEST,
        "restoring to a hash that is not a genuine version of this route must be rejected"
    );
}

#[tokio::test]
async fn update_requires_at_least_one_field() {
    let h = Harness::start().await;
    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    assert_eq!(
        h.raw_status(
            reqwest::Method::PATCH,
            &format!("/api/snippets/{id}"),
            Some(&json!({})),
        )
        .await,
        reqwest::StatusCode::BAD_REQUEST,
        "an update with no fields must be rejected"
    );
}

#[tokio::test]
async fn an_edit_is_saved_whole_or_not_at_all() {
    let h = Harness::start().await;
    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    h.deliver(&id).await;
    let before = h.detail(&id).await;

    for bad in [
        json!({ "content": "v1", "title": "a".repeat(1025) }),
        json!({ "content": "v1", "description": "a".repeat(16385) }),
        json!({ "content": "v1", "content_type": "bad\nvalue" }),
    ] {
        let path = format!("/api/snippets/{id}");
        let status = h
            .raw_status(reqwest::Method::PATCH, &path, Some(&bad))
            .await;
        assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
        assert_eq!(h.detail(&id).await, before);
        assert_eq!(h.deliver(&id).await.0, "v0");
    }

    let resp = h
        .client
        .patch(format!("{}/api/snippets/{id}", h.control_base))
        .json(&json!({ "content": "v1", "title": "first edit" }))
        .send()
        .await
        .expect("update request");
    let edited: Value = resp.json().await.expect("update json");
    assert_eq!(edited["title"], "first edit");
    assert_eq!(h.repo.history_count(&route(&id)).await.unwrap(), 2);
    assert_eq!(h.deliver(&id).await.0, "v1");
}

#[tokio::test]
async fn create_and_update_reject_invalid_metadata() {
    let h = Harness::start().await;

    assert_eq!(
        h.create_status(json!({ "content": "x", "content_type": "bad\nvalue" }))
            .await,
        reqwest::StatusCode::BAD_REQUEST,
        "a content_type with illegal header bytes must be rejected at create"
    );
    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    assert_eq!(
        h.raw_status(
            reqwest::Method::PATCH,
            &format!("/api/snippets/{id}"),
            Some(&json!({ "content_type": "bad\nvalue" })),
        )
        .await,
        reqwest::StatusCode::BAD_REQUEST,
        "the same content_type validation must apply on update"
    );
    for field in ["content", "title", "description", "content_type"] {
        let mut new = json!({ "content": "x" });
        new[field] = json!("a\0b");
        assert_eq!(
            h.create_status(new).await,
            reqwest::StatusCode::BAD_REQUEST,
            "NUL in {field} must be rejected at create"
        );
        assert_eq!(
            h.raw_status(
                reqwest::Method::PATCH,
                &format!("/api/snippets/{id}"),
                Some(&json!({ field: "a\0b" })),
            )
            .await,
            reqwest::StatusCode::BAD_REQUEST,
            "NUL in {field} must be rejected on update"
        );
    }

    // Longest allowed.
    let exact_title = "a".repeat(255);
    let boundary = h
        .create(json!({ "content": "boundary", "title": exact_title.clone() }))
        .await;
    assert_eq!(
        boundary["title"],
        json!(exact_title),
        "a title at exactly the length cap must be accepted"
    );
}

#[tokio::test]
async fn empty_content_is_permitted_and_deliverable() {
    let h = Harness::start().await;
    let created = h.create(json!({ "content": "" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    let (body, _) = h.deliver(&id).await;
    assert_eq!(body, "", "empty content must be stored and served verbatim");
}

#[tokio::test]
async fn identical_content_across_routes_shares_storage_but_stays_independent() {
    let h = Harness::start().await;

    let a = h.create(json!({ "content": "shared payload" })).await;
    let b = h.create(json!({ "content": "shared payload" })).await;
    let a_id = a["id"].as_str().expect("id").to_owned();
    let b_id = b["id"].as_str().expect("id").to_owned();
    assert_ne!(
        a_id, b_id,
        "routes must have distinct random ids even with identical content"
    );

    let a_detail = h.detail(&a_id).await;
    let b_detail = h.detail(&b_id).await;
    let a_hash = a_detail["history"][0]["target_hash"]
        .as_str()
        .expect("a hash");
    let b_hash = b_detail["history"][0]["target_hash"]
        .as_str()
        .expect("b hash");
    assert_eq!(
        a_hash, b_hash,
        "identical content must dedup to the same content-block hash"
    );

    h.update(&a_id, "only A now").await;
    let (body_a, _) = h.deliver(&a_id).await;
    let (body_b, _) = h.deliver(&b_id).await;
    assert_eq!(body_a, "only A now");
    assert_eq!(
        body_b, "shared payload",
        "routes sharing a content block must stay independently mutable"
    );
}

#[tokio::test]
async fn updating_to_identical_content_still_appends_history() {
    let h = Harness::start().await;
    let created = h.create(json!({ "content": "same" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    h.update(&id, "same").await;

    let detail = h.detail(&id).await;
    assert_eq!(
        detail["history_count"].as_u64(),
        Some(2),
        "a content-identical update must still append a ledger row"
    );
}

#[tokio::test]
async fn restoring_current_version_still_appends_history() {
    let h = Harness::start().await;
    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    let detail = h.detail(&id).await;
    let current_hash = detail["history"][0]["target_hash"]
        .as_str()
        .expect("current hash")
        .to_owned();

    h.restore(&id, &current_hash).await;

    let detail2 = h.detail(&id).await;
    assert_eq!(
        detail2["history_count"].as_u64(),
        Some(2),
        "restoring the current version must still append a ledger row"
    );
    assert_eq!(detail2["history"][0]["target_hash"], json!(current_hash));
}

#[tokio::test]
async fn empty_snippet_list_has_no_next_cursor() {
    let h = Harness::start().await;
    let page = h.list(&[]).await;
    assert_eq!(page["snippets"].as_array().expect("snippets").len(), 0);
    assert!(page["next_cursor"].is_null());
}

/// Off by one hides here: page plus one row is read.
#[tokio::test]
async fn list_snippets_exact_page_boundary_has_no_next_cursor() {
    let h = Harness::start().await;
    for i in 0..3 {
        h.create(json!({ "content": format!("s{i}") })).await;
    }

    let page = h.list(&[("limit", "3")]).await;
    assert_eq!(page["snippets"].as_array().expect("snippets").len(), 3);
    assert!(
        page["next_cursor"].is_null(),
        "requesting exactly the remaining count must not report a next page"
    );
}

#[tokio::test]
async fn history_exact_page_boundary_has_no_next_cursor() {
    let h = Harness::start().await;
    let created = h.create(json!({ "content": "v0" })).await;
    let id = created["id"].as_str().expect("id").to_owned();
    for i in 1..=4 {
        h.update(&id, &format!("v{i}")).await;
    }

    let resp = h
        .client
        .get(format!("{}/api/snippets/{id}?limit=5", h.control_base))
        .send()
        .await
        .expect("detail request");
    assert!(resp.status().is_success());
    let detail: Value = resp.json().await.expect("detail json");
    assert_eq!(detail["history"].as_array().expect("history").len(), 5);
    assert!(
        detail["history_next_cursor"].is_null(),
        "requesting exactly the remaining history count must not report a next page"
    );
}

/// Cursor is position, not single-use token.
#[tokio::test]
async fn pagination_cursor_is_idempotent_and_replayable() {
    let h = Harness::start().await;
    for i in 0..5 {
        h.create(json!({ "content": format!("s{i}") })).await;
    }

    let page1 = h.list(&[("limit", "2")]).await;
    let cursor = page1["next_cursor"]
        .as_str()
        .expect("more pages remain")
        .to_owned();

    let page2a = h.list(&[("limit", "2"), ("cursor", &cursor)]).await;
    let page2b = h.list(&[("limit", "2"), ("cursor", &cursor)]).await;
    assert_eq!(
        page2a, page2b,
        "replaying the same cursor must be idempotent"
    );
}

/// Valid shape, wrong MAC.
#[tokio::test]
async fn tampered_cursor_mac_is_rejected() {
    let h = Harness::start().await;
    for i in 0..3 {
        h.create(json!({ "content": format!("s{i}") })).await;
    }

    let page = h.list(&[("limit", "1")]).await;
    let cursor = page["next_cursor"]
        .as_str()
        .expect("more pages remain")
        .to_owned();
    let mut chars: Vec<char> = cursor.chars().collect();
    let last = chars.len() - 1;
    chars[last] = if chars[last] == 'A' { 'B' } else { 'A' };
    let tampered: String = chars.into_iter().collect();

    assert_eq!(
        h.list_status(&[("cursor", &tampered)]).await,
        reqwest::StatusCode::BAD_REQUEST,
        "a cursor with a tampered MAC must be rejected"
    );
}

/// Cursor names its kind, not its route: other route's cursor must show nothing foreign.
#[tokio::test]
async fn history_cursor_from_another_route_stays_scoped_to_the_path_route() {
    let h = Harness::start().await;

    let a = h.create(json!({ "content": "a0" })).await;
    let a_id = a["id"].as_str().expect("id").to_owned();
    h.update(&a_id, "a1").await;
    h.update(&a_id, "a2").await;

    let b = h.create(json!({ "content": "b0" })).await;
    let b_id = b["id"].as_str().expect("id").to_owned();
    h.update(&b_id, "b1").await;
    h.update(&b_id, "b2").await;

    let a_page = h.history_page(&a_id, &[("limit", "1")]).await;
    let a_cursor = a_page["next_cursor"]
        .as_str()
        .expect("route A has more history")
        .to_owned();

    let b_full = h.history_page(&b_id, &[("limit", "50")]).await;
    let b_hashes: Vec<String> = b_full["history"]
        .as_array()
        .expect("history")
        .iter()
        .map(|e| e["target_hash"].as_str().expect("hash").to_owned())
        .collect();

    let resp = h
        .client
        .get(format!("{}/api/snippets/{b_id}/history", h.control_base))
        .query(&[("cursor", a_cursor.as_str())])
        .send()
        .await
        .expect("cross-route history request");
    assert!(
        resp.status().is_success() || resp.status() == reqwest::StatusCode::BAD_REQUEST,
        "a cross-route cursor must fail cleanly, not 500"
    );
    if resp.status().is_success() {
        let page: Value = resp.json().await.expect("history json");
        for item in page["history"].as_array().expect("history") {
            let hash = item["target_hash"].as_str().expect("hash").to_owned();
            assert!(
                b_hashes.contains(&hash),
                "a history cursor minted for another route must never surface rows outside \
                 the path route's own ledger"
            );
        }
    }
}

/// Headers make content harmless, type stays as stored.
#[tokio::test]
async fn delivery_responses_carry_hardened_security_headers() {
    let h = Harness::start().await;
    let created = h
        .create(json!({
            "content": "<script>alert(1)</script>",
            "content_type": "text/html; charset=utf-8"
        }))
        .await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (_, headers) = h.deliver(&id).await;
    assert_eq!(
        headers
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        headers.get("referrer-policy").and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok()),
        Some("default-src 'none'; sandbox")
    );
}

#[tokio::test]
async fn repeated_query_params_use_the_last_value() {
    let h = Harness::start().await;
    let created = h.create(json!({ "content": "{{name}}" })).await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (body, _) = h.deliver(&format!("{id}?name=first&name=second")).await;
    assert_eq!(
        body, "second",
        "a duplicated query key must resolve deterministically to the last value"
    );
}

/// Whole dump is searched for it.
#[tokio::test]
async fn email_is_shown_and_never_stored() {
    let h = OAuthHarness::start().await;
    let exp = (chrono::Utc::now() + chrono::Duration::hours(1)).timestamp();
    let named = h.sign(json!({ "sub": "user-ann", "email": "ann@example.com", "exp": exp }));
    let get = |token: String| {
        let request = h.client.get(format!("{}/api/me", h.control_base));
        async move {
            let response = request.bearer_auth(token).send().await.expect("me");
            response.json::<Value>().await.expect("me json")
        }
    };

    let expected = json!({ "user_id": "user-ann", "email": "ann@example.com", "is_admin": false });
    assert_eq!(get(named.clone()).await, expected);
    let unnamed = json!({ "user_id": "user-ann", "is_admin": false });
    assert_eq!(get(h.token("user-ann")).await, unnamed);
    h.repo.promote("user-ann").await.unwrap();
    let admin = json!({ "user_id": "user-ann", "is_admin": true });
    assert_eq!(get(h.token("user-ann")).await, admin);

    let created = h
        .client
        .post(format!("{}/api/snippets", h.control_base))
        .bearer_auth(named)
        .json(&json!({ "content": "hello" }))
        .send()
        .await
        .expect("create");
    assert!(created.status().is_success());

    for table in ["routes", "content_blocks", "pointer_history"] {
        let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT t::text FROM {table} t"
        )))
        .fetch_all(&h.pool)
        .await
        .expect(table);
        assert!(!rows.is_empty(), "{table}");
        assert!(
            !rows.iter().any(|row| row.contains("ann@example")),
            "{table}: {rows:?}"
        );
    }
}
