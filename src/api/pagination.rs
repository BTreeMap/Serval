//! Keyset pages, never `OFFSET`. Cursor = signed position, not capability: ownership is checked again.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::crypto::{CURSOR_MAC_LEN, IdSigner};

use super::error::ApiError;

pub const MAX_PAGE_LIMIT: u32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLimit(u32);

impl PageLimit {
    /// Answer says which limit it took.
    #[must_use]
    pub fn of(asked: Option<u32>) -> Self {
        Self(asked.unwrap_or(MAX_PAGE_LIMIT).clamp(1, MAX_PAGE_LIMIT))
    }

    #[must_use]
    pub fn get(self) -> usize {
        self.0 as usize
    }

    #[must_use]
    pub fn as_i64(self) -> i64 {
        i64::from(self.0)
    }

    #[must_use]
    pub fn as_u32(self) -> u32 {
        self.0
    }
}

/// One row more than page says that another page follows.
#[must_use]
pub fn take_page<T>(mut rows: Vec<T>, limit: PageLimit) -> (Vec<T>, bool) {
    let has_more = rows.len() > limit.get();
    rows.truncate(limit.get());
    (rows, has_more)
}

/// Kind is signed too: cursor of one list fails on other.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
enum CursorPayload {
    #[serde(rename = "snippets_v1")]
    Snippets {
        updated_at: chrono::DateTime<chrono::Utc>,
        id: String,
    },
    /// `snapshot_total`, `loaded_count` come from first page, so `version_number` holds while ledger grows.
    #[serde(rename = "history_v1")]
    History {
        changed_at: chrono::DateTime<chrono::Utc>,
        id: i64,
        snapshot_total: i64,
        loaded_count: i64,
    },
}

fn encode(payload: &CursorPayload, signer: &IdSigner) -> String {
    let json = serde_json::to_vec(payload).expect("cursor payload always serializes");
    let mac = signer.sign_cursor(&json);
    let mut bytes = Vec::with_capacity(json.len() + mac.len());
    bytes.extend_from_slice(&json);
    bytes.extend_from_slice(&mac);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// One error for all: client never learns which check failed.
fn decode(raw: &str, signer: &IdSigner) -> Result<CursorPayload, ApiError> {
    const INVALID: &str = "This list is out of date. Reload the page.";

    let bytes = URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| ApiError::BadRequest(INVALID.to_owned()))?;
    if bytes.len() <= CURSOR_MAC_LEN {
        return Err(ApiError::BadRequest(INVALID.to_owned()));
    }
    let (json, mac) = bytes.split_at(bytes.len() - CURSOR_MAC_LEN);
    if !signer.verify_cursor(json, mac) {
        return Err(ApiError::BadRequest(INVALID.to_owned()));
    }
    serde_json::from_slice(json).map_err(|_| ApiError::BadRequest(INVALID.to_owned()))
}

#[derive(Debug, Clone)]
pub struct SnippetsCursor {
    pub updated_at: chrono::DateTime<chrono::Utc>,
    pub id: String,
}

impl SnippetsCursor {
    #[must_use]
    pub fn encode(&self, signer: &IdSigner) -> String {
        encode(
            &CursorPayload::Snippets {
                updated_at: self.updated_at,
                id: self.id.clone(),
            },
            signer,
        )
    }

    pub fn parse(raw: Option<&str>, signer: &IdSigner) -> Result<Option<Self>, ApiError> {
        let Some(raw) = raw else {
            return Ok(None);
        };
        match decode(raw, signer)? {
            CursorPayload::Snippets { updated_at, id } => Ok(Some(Self { updated_at, id })),
            CursorPayload::History { .. } => Err(ApiError::BadRequest(
                "cursor was not minted for this endpoint".to_owned(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HistoryCursor {
    pub changed_at: chrono::DateTime<chrono::Utc>,
    pub id: i64,
    pub snapshot_total: i64,
    pub loaded_count: i64,
}

impl HistoryCursor {
    #[must_use]
    pub fn encode(&self, signer: &IdSigner) -> String {
        encode(
            &CursorPayload::History {
                changed_at: self.changed_at,
                id: self.id,
                snapshot_total: self.snapshot_total,
                loaded_count: self.loaded_count,
            },
            signer,
        )
    }

    pub fn parse(raw: Option<&str>, signer: &IdSigner) -> Result<Option<Self>, ApiError> {
        let Some(raw) = raw else {
            return Ok(None);
        };
        match decode(raw, signer)? {
            CursorPayload::History {
                changed_at,
                id,
                snapshot_total,
                loaded_count,
            } => Ok(Some(Self {
                changed_at,
                id,
                snapshot_total,
                loaded_count,
            })),
            CursorPayload::Snippets { .. } => Err(ApiError::BadRequest(
                "cursor was not minted for this endpoint".to_owned(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "test-deployment-secret-please-change";

    fn signer() -> IdSigner {
        IdSigner::new(SECRET)
    }

    #[test]
    fn page_limit_defaults_to_max() {
        assert_eq!(PageLimit::of(None).as_u32(), MAX_PAGE_LIMIT);
    }

    #[test]
    fn page_limit_is_brought_into_range() {
        for (asked, given) in [(0, 1), (10, 10), (MAX_PAGE_LIMIT + 1, MAX_PAGE_LIMIT)] {
            assert_eq!(PageLimit::of(Some(asked)).as_u32(), given);
        }
    }

    #[test]
    fn take_page_reports_has_more_from_extra_row() {
        let limit = PageLimit::of(Some(2));
        let (page, has_more) = take_page(vec![1, 2, 3], limit);
        assert_eq!(page, vec![1, 2]);
        assert!(has_more);
    }

    #[test]
    fn take_page_reports_no_more_when_exact() {
        let limit = PageLimit::of(Some(3));
        let (page, has_more) = take_page(vec![1, 2, 3], limit);
        assert_eq!(page, vec![1, 2, 3]);
        assert!(!has_more);
    }

    #[test]
    fn snippets_cursor_round_trips() {
        let s = signer();
        let cursor = SnippetsCursor {
            updated_at: chrono::Utc::now(),
            id: "route-id".to_owned(),
        };
        let token = cursor.encode(&s);
        let parsed = SnippetsCursor::parse(Some(&token), &s)
            .expect("parse")
            .expect("present");
        assert_eq!(parsed.id, cursor.id);
        assert_eq!(parsed.updated_at, cursor.updated_at);
    }

    #[test]
    fn snippets_cursor_absent_is_none() {
        let s = signer();
        assert!(SnippetsCursor::parse(None, &s).expect("parse").is_none());
    }

    #[test]
    fn history_cursor_round_trips() {
        let s = signer();
        let cursor = HistoryCursor {
            changed_at: chrono::Utc::now(),
            id: 42,
            snapshot_total: 101,
            loaded_count: 50,
        };
        let token = cursor.encode(&s);
        let parsed = HistoryCursor::parse(Some(&token), &s)
            .expect("parse")
            .expect("present");
        assert_eq!(parsed.id, cursor.id);
        assert_eq!(parsed.snapshot_total, cursor.snapshot_total);
        assert_eq!(parsed.loaded_count, cursor.loaded_count);
    }

    #[test]
    fn cursor_kind_mismatch_is_rejected() {
        let s = signer();
        let history_token = HistoryCursor {
            changed_at: chrono::Utc::now(),
            id: 1,
            snapshot_total: 1,
            loaded_count: 0,
        }
        .encode(&s);
        assert!(SnippetsCursor::parse(Some(&history_token), &s).is_err());
    }

    #[test]
    fn tampered_cursor_is_rejected() {
        let s = signer();
        let token = SnippetsCursor {
            updated_at: chrono::Utc::now(),
            id: "route-id".to_owned(),
        }
        .encode(&s);
        let mut tampered = token.clone();
        let mid = tampered.len() / 2;
        let mut chars: Vec<char> = tampered.chars().collect();
        chars[mid] = if chars[mid] == 'A' { 'B' } else { 'A' };
        tampered = chars.into_iter().collect();
        assert_ne!(tampered, token);
        assert!(SnippetsCursor::parse(Some(&tampered), &s).is_err());
    }

    #[test]
    fn cursor_from_another_secret_is_rejected() {
        let mint = IdSigner::new("attacker-does-not-know-this");
        let guard = signer();
        let token = SnippetsCursor {
            updated_at: chrono::Utc::now(),
            id: "route-id".to_owned(),
        }
        .encode(&mint);
        assert!(SnippetsCursor::parse(Some(&token), &guard).is_err());
    }

    #[test]
    fn malformed_cursor_is_rejected() {
        let s = signer();
        assert!(SnippetsCursor::parse(Some("not valid base64 !!!"), &s).is_err());
        assert!(SnippetsCursor::parse(Some(""), &s).is_err());
    }
}
