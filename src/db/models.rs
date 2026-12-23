use crate::crypto::ID_LEN;

/// Inline, not on heap: `Copy`, no allocation per request. Content hash has same shape and is valid id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RouteId(arrayvec::ArrayString<ID_LEN>);

#[derive(Debug, thiserror::Error)]
pub enum RouteIdError {
    #[error("route id must be {ID_LEN} characters, got {0}")]
    WrongLength(usize),
    #[error("route id contains a non URL-safe-Base64 character")]
    InvalidCharacter,
}

impl RouteId {
    pub fn parse(raw: &str) -> Result<Self, RouteIdError> {
        if raw.len() != ID_LEN {
            return Err(RouteIdError::WrongLength(raw.len()));
        }
        if !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(RouteIdError::InvalidCharacter);
        }
        // Length was checked above.
        Ok(Self(
            arrayvec::ArrayString::from(raw).expect("len == ID_LEN"),
        ))
    }

    /// For [`crate::crypto::IdSigner`] output only.
    #[must_use]
    pub fn from_signed(id: String) -> Self {
        debug_assert_eq!(id.len(), ID_LEN, "signer must emit {ID_LEN}-char ids");
        Self(arrayvec::ArrayString::from(&id).expect("signer emits ID_LEN-char ids"))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Known length: compared and copied in place, no call into libc.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; ID_LEN] {
        self.0
            .as_bytes()
            .try_into()
            .expect("a parsed id is ID_LEN bytes")
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0.as_str().to_owned()
    }
}

impl std::fmt::Display for RouteId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.as_str())
    }
}

/// Key of `content_blocks`, and signed id that Data Plane serves as it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ContentHash(String);

#[derive(Debug, thiserror::Error)]
pub enum ContentHashError {
    #[error("content hash must be {ID_LEN} characters, got {0}")]
    WrongLength(usize),
    #[error("content hash contains a non URL-safe-Base64 character")]
    InvalidCharacter,
}

impl ContentHash {
    pub fn parse(raw: &str) -> Result<Self, ContentHashError> {
        if raw.len() != ID_LEN {
            return Err(ContentHashError::WrongLength(raw.len()));
        }
        if !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ContentHashError::InvalidCharacter);
        }
        Ok(Self(raw.to_owned()))
    }

    /// For [`crate::crypto::IdSigner::content_id`] output only.
    #[must_use]
    pub fn from_signed(id: String) -> Self {
        debug_assert_eq!(id.len(), ID_LEN, "signer must emit {ID_LEN}-char ids");
        Self(id)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl std::fmt::Display for ContentHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheMode {
    /// Can change: caches must ask.
    Mutable,
    /// Never changes: caches keep it.
    Immutable,
}

#[derive(Debug, Clone)]
pub struct DeliveryRecord {
    pub content: String,
    pub content_type: String,
    pub cache_mode: CacheMode,
    pub target_hash: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RouteAnnotations {
    pub content_type: String,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RouteMeta {
    pub target_hash: String,
    pub annotations: RouteAnnotations,
    pub owner_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    /// Breaks ties of `changed_at`, so cursor has total order.
    pub id: i64,
    pub target_hash: String,
    pub editor_id: String,
    pub changed_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone)]
pub struct RouteDetailPage {
    pub meta: RouteMeta,
    pub history_count: i64,
    pub history: Vec<HistoryEntry>,
}

#[derive(Debug, Clone)]
pub struct RouteSummary {
    pub id: String,
    pub annotations: RouteAnnotations,
    pub owner_id: Option<String>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// Many providers cannot say who is admin, so table does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub is_admin: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub last_seen_at: chrono::DateTime<chrono::Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto;

    #[test]
    fn route_id_rejects_wrong_length() {
        assert!(matches!(
            RouteId::parse("too-short"),
            Err(RouteIdError::WrongLength(9))
        ));
    }

    #[test]
    fn route_id_rejects_bad_characters() {
        let bad = "!".repeat(ID_LEN);
        assert!(matches!(
            RouteId::parse(&bad),
            Err(RouteIdError::InvalidCharacter)
        ));
    }

    #[test]
    fn route_id_accepts_signed_id() {
        let signer = crypto::IdSigner::new("test-secret");
        let signed = signer.random_id();
        let reparsed = RouteId::parse(&signed).expect("signed id must reparse");
        assert_eq!(reparsed.as_str(), signed);
    }

    #[test]
    fn from_signed_adopts_minted_id() {
        let signer = crypto::IdSigner::new("test-secret");
        let signed = signer.content_id("some content");
        let id = RouteId::from_signed(signed.clone());
        assert_eq!(id.as_str(), signed);
    }

    #[test]
    fn content_hash_is_64_chars() {
        let signer = crypto::IdSigner::new("test-secret");
        let hash = ContentHash::from_signed(signer.content_id("some content"));
        assert_eq!(hash.as_str().len(), ID_LEN);
    }

    #[test]
    fn content_hash_parses_a_signed_id() {
        let signer = crypto::IdSigner::new("test-secret");
        let signed = signer.content_id("some content");
        let hash = ContentHash::parse(&signed).expect("signed content id must parse");
        assert_eq!(hash.as_str(), signed);
    }

    #[test]
    fn content_hash_rejects_wrong_length() {
        assert!(matches!(
            ContentHash::parse("too-short"),
            Err(ContentHashError::WrongLength(9))
        ));
    }

    #[test]
    fn content_id_is_a_valid_route_id() {
        let signer = crypto::IdSigner::new("test-secret");
        let content_id = signer.content_id("some content");
        let hash = ContentHash::from_signed(content_id.clone());
        let route = RouteId::from_signed(content_id);
        assert_eq!(route.as_str(), hash.as_str());
    }
}
