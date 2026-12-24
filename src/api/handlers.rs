use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode};
use serde::{Deserialize, Serialize};

use super::error::ApiError;
use super::extract::Caller;
use super::finish::finish;
use super::pagination::{HistoryCursor, PageLimit, SnippetsCursor, take_page};
use super::sent::Sent;
use crate::crypto::IdSigner;
use crate::db::models::{ContentHash, HistoryEntry, RouteAnnotations, RouteId};
use crate::db::{CreateRoute, RouteFilter, RouteMetadataPatch};
use crate::state::ControlState;

const DEFAULT_CONTENT_TYPE: &str = "text/plain; charset=utf-8";
/// Bytes. Page allows a quarter, in UTF-16 units of 3 bytes at most.
const MAX_LINE: usize = 1 << 10;
const MAX_NOTE: usize = 16 << 10;
const MAX_TEXT: usize = 8 << 20;

#[derive(Debug, Deserialize)]
pub struct CreateRequest {
    pub content: String,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateRequest {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub content_type: Option<String>,
    /// Empty clears it.
    #[serde(default)]
    pub title: Option<String>,
    /// Empty clears it.
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RestoreRequest {
    pub target_hash: String,
}

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    #[serde(default)]
    pub limit: Option<String>,
    #[serde(default)]
    pub cursor: Option<String>,
}

impl PageQuery {
    fn parsed_limit(&self) -> Result<Option<u32>, ApiError> {
        self.limit
            .as_deref()
            .map(|raw| {
                raw.parse::<u32>().map_err(|_| {
                    ApiError::BadRequest("limit must be a positive integer".to_owned())
                })
            })
            .transpose()
    }
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    #[serde(flatten)]
    pub page: PageQuery,
    #[serde(default)]
    pub q: String,
    pub owner_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SnippetResponse {
    pub id: String,
    #[serde(flatten)]
    pub annotations: RouteAnnotations,
    pub owner_id: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct SnippetSummary {
    pub id: String,
    #[serde(flatten)]
    pub annotations: RouteAnnotations,
    pub owner_id: Option<String>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Serialize)]
pub struct SnippetListResponse {
    pub snippets: Vec<SnippetSummary>,
    pub next_cursor: Option<String>,
    pub limit: u32,
}

/// `version_number` counts from total at first page: stays right while ledger grows.
#[derive(Debug, Serialize)]
pub struct HistoryItem {
    pub target_hash: String,
    pub editor_id: String,
    pub changed_at: chrono::DateTime<chrono::Utc>,
    pub version_number: i64,
    pub is_current: bool,
}

#[derive(Debug, Serialize)]
pub struct HistoryPageResponse {
    pub history: Vec<HistoryItem>,
    pub next_cursor: Option<String>,
    pub limit: u32,
}

/// `history_count` = whole ledger, `history` = newest page.
#[derive(Debug, Serialize)]
pub struct SnippetDetail {
    pub id: String,
    #[serde(flatten)]
    pub annotations: RouteAnnotations,
    pub owner_id: Option<String>,
    pub history_count: i64,
    pub history: Vec<HistoryItem>,
    pub history_next_cursor: Option<String>,
    pub history_limit: u32,
}

#[derive(Debug, Serialize)]
pub struct VersionContent {
    pub target_hash: String,
    pub content: String,
}

#[derive(Debug, Serialize)]
pub struct MeResponse {
    pub user_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub is_admin: bool,
}

#[derive(Debug, Serialize)]
pub struct AuthInfoResponse {
    pub mode: &'static str,
    /// `null`: dashboard guesses from its own origin.
    pub data_plane_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth: Option<OAuthFrontendConfig>,
}

#[derive(Debug, Serialize)]
pub struct OAuthFrontendConfig {
    pub issuer_url: String,
    pub client_id: String,
    pub scopes: String,
    pub redirect_uri: String,
}

/// No sign-in: dashboard reads it to know how to sign in.
pub async fn auth_info(State(state): State<ControlState>) -> Json<AuthInfoResponse> {
    Json(AuthInfoResponse {
        mode: state.auth.mode().as_str(),
        data_plane_url: state.data_plane_url.as_deref().map(str::to_owned),
        oauth: state
            .auth
            .oauth_frontend()
            .map(|oauth| OAuthFrontendConfig {
                issuer_url: oauth.issuer_url.clone(),
                client_id: oauth.client_id.clone(),
                scopes: oauth.scopes.clone(),
                redirect_uri: oauth.redirect_uri.clone(),
            }),
    })
}

pub async fn me(
    State(state): State<ControlState>,
    caller: Caller,
) -> Result<Json<MeResponse>, ApiError> {
    Ok(Json(MeResponse {
        is_admin: is_admin(&state, &caller).await?,
        user_id: caller.user_id,
        email: caller.email,
    }))
}

/// Admin sees everyone's snippets, others only their own. What query asks for narrows that.
pub async fn list_snippets(
    State(state): State<ControlState>,
    caller: Caller,
    Query(query): Query<ListQuery>,
) -> Result<Json<SnippetListResponse>, ApiError> {
    let limit = PageLimit::of(query.page.parsed_limit()?);
    let cursor = SnippetsCursor::parse(query.page.cursor.as_deref(), &state.signer)?;
    let text = query.q.trim();
    fits(text, "search", MAX_LINE)?;

    let admin = is_admin(&state, &caller).await?;
    let filter = RouteFilter {
        visible_to: (!admin).then_some(&caller.user_id),
        owner: query.owner_id.as_deref(),
        text: (!text.is_empty()).then_some(text),
        after: cursor.as_ref().map(|c| (c.updated_at, c.id.as_str())),
    };
    let rows = state.repo.list_routes(&filter, limit.as_i64() + 1).await?;
    let (page, has_more) = take_page(rows, limit);

    let next_cursor = has_more.then(|| {
        let last = page.last().expect("has_more implies a non-empty page");
        SnippetsCursor {
            updated_at: last.updated_at,
            id: last.id.clone(),
        }
        .encode(&state.signer)
    });

    let snippets = page
        .into_iter()
        .map(|r| SnippetSummary {
            id: r.id,
            annotations: r.annotations,
            owner_id: r.owner_id,
            updated_at: r.updated_at,
        })
        .collect();

    Ok(Json(SnippetListResponse {
        snippets,
        next_cursor,
        limit: limit.as_u32(),
    }))
}

pub async fn create_snippet(
    State(state): State<ControlState>,
    caller: Caller,
    Sent(req): Sent<CreateRequest>,
) -> Result<(StatusCode, Json<SnippetResponse>), ApiError> {
    fits(&req.content, "text", MAX_TEXT)?;
    let content_type = normalize_content_type(req.content_type)?;
    let title = normalize_annotation(req.title, "title", MAX_LINE)?;
    let description = normalize_annotation(req.description, "description", MAX_NOTE)?;

    let hash = ContentHash::from_signed(state.signer.content_id(&req.content));
    let id = RouteId::from_signed(state.signer.random_id());

    let inserted = state
        .repo
        .create_route(CreateRoute {
            id,
            hash: hash.clone(),
            content: &req.content,
            content_type: &content_type,
            title: title.as_deref(),
            description: description.as_deref(),
            owner_id: Some(&caller.user_id),
            editor_id: &caller.user_id,
        })
        .await?;

    if !inserted {
        // Random ids collided. Client can retry.
        return Err(ApiError::Conflict(
            "Serval could not create the link. Try again.".to_owned(),
        ));
    }

    state.cache.invalidate(&id).await;

    let owner_id = Some(caller.user_id);

    Ok((
        StatusCode::CREATED,
        Json(SnippetResponse {
            id: id.into_inner(),
            annotations: RouteAnnotations {
                content_type,
                title,
                description,
            },
            owner_id,
        }),
    ))
}

pub async fn update_snippet(
    State(state): State<ControlState>,
    caller: Caller,
    Path(raw_id): Path<String>,
    Sent(req): Sent<UpdateRequest>,
) -> Result<Json<SnippetResponse>, ApiError> {
    let id = RouteId::parse(&raw_id).map_err(|e| ApiError::BadRequest(e.to_string()))?;

    let meta = state
        .repo
        .fetch_route_meta(&id)
        .await?
        .ok_or(ApiError::NotFound)?;

    authorize(&state, &caller, meta.owner_id.as_deref()).await?;

    if req.content.is_none()
        && req.content_type.is_none()
        && req.title.is_none()
        && req.description.is_none()
    {
        return Err(ApiError::BadRequest(
            "update must set at least one field".to_owned(),
        ));
    }

    if let Some(content) = &req.content {
        fits(content, "text", MAX_TEXT)?;
    }
    let content_type_patch = req
        .content_type
        .map(|requested| normalize_content_type(Some(requested)))
        .transpose()?;
    let title_patch = req
        .title
        .map(|raw| normalize_annotation(Some(raw), "title", MAX_LINE))
        .transpose()?;
    let description_patch = req
        .description
        .map(|raw| normalize_annotation(Some(raw), "description", MAX_NOTE))
        .transpose()?;

    let content = req.content;
    let annotations = finish(async move {
        let hash = content
            .as_deref()
            .map(|content| ContentHash::from_signed(state.signer.content_id(content)));
        let edited = state
            .repo
            .update_route(
                &id,
                hash.as_ref().zip(content.as_deref()),
                RouteMetadataPatch {
                    content_type: content_type_patch.as_deref(),
                    title: title_patch.as_ref().map(|v| v.as_deref()),
                    description: description_patch.as_ref().map(|v| v.as_deref()),
                },
                &caller.user_id,
            )
            .await;
        // After error too: edit may be saved.
        state.cache.invalidate(&id).await;
        edited
    })
    .await?
    .ok_or(ApiError::NotFound)?;

    Ok(Json(SnippetResponse {
        id: id.into_inner(),
        annotations,
        owner_id: meta.owner_id,
    }))
}

pub async fn get_snippet(
    State(state): State<ControlState>,
    caller: Caller,
    Path(raw_id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Result<Json<SnippetDetail>, ApiError> {
    let id = RouteId::parse(&raw_id).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let limit = PageLimit::of(query.parsed_limit()?);

    let detail_page = state
        .repo
        .fetch_route_detail_page(&id, limit.as_i64() + 1)
        .await?
        .ok_or(ApiError::NotFound)?;
    let meta = detail_page.meta;

    authorize(&state, &caller, meta.owner_id.as_deref()).await?;

    let (history, history_next_cursor) = build_history_page(
        detail_page.history,
        limit,
        detail_page.history_count,
        0,
        &state.signer,
    );

    Ok(Json(SnippetDetail {
        id: id.into_inner(),
        annotations: meta.annotations,
        owner_id: meta.owner_id,
        history_count: detail_page.history_count,
        history,
        history_next_cursor,
        history_limit: limit.as_u32(),
    }))
}

pub async fn get_snippet_history(
    State(state): State<ControlState>,
    caller: Caller,
    Path(raw_id): Path<String>,
    Query(query): Query<PageQuery>,
) -> Result<Json<HistoryPageResponse>, ApiError> {
    let id = RouteId::parse(&raw_id).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let limit = PageLimit::of(query.parsed_limit()?);
    let cursor = HistoryCursor::parse(query.cursor.as_deref(), &state.signer)?;

    let meta = state
        .repo
        .fetch_route_meta(&id)
        .await?
        .ok_or(ApiError::NotFound)?;

    authorize(&state, &caller, meta.owner_id.as_deref()).await?;

    // Cursor carries total from first page, else version numbers shift when ledger grows.
    let (after, snapshot_total, loaded_count_before) = match cursor {
        Some(c) => (Some((c.changed_at, c.id)), c.snapshot_total, c.loaded_count),
        None => (None, state.repo.history_count(&id).await?, 0),
    };

    let rows = state
        .repo
        .list_history_page(&id, after, limit.as_i64() + 1)
        .await?;
    let (history, next_cursor) = build_history_page(
        rows,
        limit,
        snapshot_total,
        loaded_count_before,
        &state.signer,
    );

    Ok(Json(HistoryPageResponse {
        history,
        next_cursor,
        limit: limit.as_u32(),
    }))
}

fn build_history_page(
    rows: Vec<HistoryEntry>,
    limit: PageLimit,
    snapshot_total: i64,
    loaded_count_before: i64,
    signer: &IdSigner,
) -> (Vec<HistoryItem>, Option<String>) {
    let (page, has_more) = take_page(rows, limit);

    let items: Vec<HistoryItem> = page
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let global_index = loaded_count_before + i as i64;
            HistoryItem {
                target_hash: h.target_hash.clone(),
                editor_id: h.editor_id.clone(),
                changed_at: h.changed_at,
                version_number: snapshot_total - global_index,
                is_current: global_index == 0,
            }
        })
        .collect();

    let next_cursor = has_more.then(|| {
        let last = page.last().expect("has_more implies a non-empty page");
        HistoryCursor {
            changed_at: last.changed_at,
            id: last.id,
            snapshot_total,
            loaded_count: loaded_count_before + page.len() as i64,
        }
        .encode(signer)
    });

    (items, next_cursor)
}

/// Hash must be in this route's ledger, else any stored text could be read.
pub async fn get_version(
    State(state): State<ControlState>,
    caller: Caller,
    Path((raw_id, raw_hash)): Path<(String, String)>,
) -> Result<Json<VersionContent>, ApiError> {
    let id = RouteId::parse(&raw_id).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let hash = ContentHash::parse(&raw_hash).map_err(|e| ApiError::BadRequest(e.to_string()))?;

    let meta = state
        .repo
        .fetch_route_meta(&id)
        .await?
        .ok_or(ApiError::NotFound)?;

    authorize(&state, &caller, meta.owner_id.as_deref()).await?;

    let content = state
        .repo
        .fetch_version_content(&id, &hash)
        .await?
        .ok_or(ApiError::NotFound)?;

    Ok(Json(VersionContent {
        target_hash: hash.into_inner(),
        content,
    }))
}

pub async fn restore_snippet(
    State(state): State<ControlState>,
    caller: Caller,
    Path(raw_id): Path<String>,
    Sent(req): Sent<RestoreRequest>,
) -> Result<Json<SnippetResponse>, ApiError> {
    let id = RouteId::parse(&raw_id).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let hash =
        ContentHash::parse(&req.target_hash).map_err(|e| ApiError::BadRequest(e.to_string()))?;

    let meta = state
        .repo
        .fetch_route_meta(&id)
        .await?
        .ok_or(ApiError::NotFound)?;

    authorize(&state, &caller, meta.owner_id.as_deref()).await?;

    let restored = finish(async move {
        let restored = state
            .repo
            .restore_version(&id, &hash, &caller.user_id)
            .await;
        // After error too: edit may be saved.
        state.cache.invalidate(&id).await;
        restored
    })
    .await?;
    if !restored {
        return Err(ApiError::BadRequest(
            "This version belongs to another snippet. Reload the page and try again.".to_owned(),
        ));
    }

    Ok(Json(SnippetResponse {
        id: id.into_inner(),
        annotations: meta.annotations,
        owner_id: meta.owner_id,
    }))
}

async fn is_admin(state: &ControlState, caller: &Caller) -> Result<bool, ApiError> {
    Ok(caller.superuser || state.repo.is_admin(&caller.user_id).await?)
}

/// Owner first: database is asked only about someone else's snippet.
async fn authorize(
    state: &ControlState,
    caller: &Caller,
    owner_id: Option<&str>,
) -> Result<(), ApiError> {
    if owner_id == Some(&caller.user_id) || is_admin(state, caller).await? {
        Ok(())
    } else {
        Err(ApiError::Forbidden)
    }
}

fn fits(text: &str, what: &str, most: usize) -> Result<(), ApiError> {
    if text.len() <= most {
        return Ok(());
    }
    Err(ApiError::BadRequest(format!(
        "The {what} is longer than {most} bytes. Shorten it."
    )))
}

fn normalize_annotation(
    value: Option<String>,
    field: &str,
    max_len: usize,
) -> Result<Option<String>, ApiError> {
    match value {
        None => Ok(None),
        Some(v) => {
            let trimmed = v.trim().to_owned();
            fits(&trimmed, field, max_len)?;
            Ok((!trimmed.is_empty()).then_some(trimmed))
        }
    }
}

fn normalize_content_type(requested: Option<String>) -> Result<String, ApiError> {
    let value = requested
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_CONTENT_TYPE.to_owned());

    fits(&value, "content type", MAX_LINE)?;
    if HeaderValue::from_str(&value).is_err() {
        return Err(ApiError::BadRequest(
            "Enter a content type, like text/plain.".to_owned(),
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn content_type_defaults_when_absent() {
        assert_eq!(normalize_content_type(None).unwrap(), DEFAULT_CONTENT_TYPE);
        assert_eq!(
            normalize_content_type(Some("   ".to_owned())).unwrap(),
            DEFAULT_CONTENT_TYPE
        );
    }

    #[test]
    fn content_type_rejects_overlong() {
        let long = "a".repeat(MAX_LINE + 1);
        assert!(matches!(
            normalize_content_type(Some(long)),
            Err(ApiError::BadRequest(_))
        ));
    }

    #[test]
    fn content_type_rejects_illegal_header() {
        assert!(matches!(
            normalize_content_type(Some("bad\nvalue".to_owned())),
            Err(ApiError::BadRequest(_))
        ));
    }

    #[test]
    fn auth_info_serializes_oauth_config_when_present() {
        let response = AuthInfoResponse {
            mode: "oauth",
            data_plane_url: Some("https://cdn.example.com".to_owned()),
            oauth: Some(OAuthFrontendConfig {
                issuer_url: "https://issuer.example.com".to_owned(),
                client_id: "serval-web".to_owned(),
                scopes: "openid profile email".to_owned(),
                redirect_uri: "https://app.example.com/auth/callback".to_owned(),
            }),
        };

        assert_eq!(
            serde_json::to_value(response).unwrap(),
            json!({
                "mode": "oauth",
                "data_plane_url": "https://cdn.example.com",
                "oauth": {
                    "issuer_url": "https://issuer.example.com",
                    "client_id": "serval-web",
                    "scopes": "openid profile email",
                    "redirect_uri": "https://app.example.com/auth/callback"
                }
            })
        );
    }

    #[test]
    fn auth_info_omits_oauth_config_when_absent() {
        let response = AuthInfoResponse {
            mode: "cloudflare",
            data_plane_url: None,
            oauth: None,
        };

        assert_eq!(
            serde_json::to_value(response).unwrap(),
            json!({
                "mode": "cloudflare",
                "data_plane_url": null
            })
        );
    }

    #[test]
    fn annotation_absent_yields_none() {
        assert_eq!(normalize_annotation(None, "title", MAX_LINE).unwrap(), None);
    }

    #[test]
    fn annotation_empty_or_whitespace_yields_none() {
        assert_eq!(
            normalize_annotation(Some(String::new()), "title", MAX_LINE).unwrap(),
            None
        );
        assert_eq!(
            normalize_annotation(Some("   ".to_owned()), "title", MAX_LINE).unwrap(),
            None
        );
    }

    #[test]
    fn annotation_trims_whitespace() {
        assert_eq!(
            normalize_annotation(Some("  hello  ".to_owned()), "title", MAX_LINE).unwrap(),
            Some("hello".to_owned())
        );
    }

    #[test]
    fn annotation_rejects_overlong() {
        let long = "a".repeat(MAX_LINE + 1);
        assert!(matches!(
            normalize_annotation(Some(long), "title", MAX_LINE),
            Err(ApiError::BadRequest(_))
        ));
    }
}
