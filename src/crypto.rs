//! Id = base64url(prefix ‖ MAC), 32 + 16 bytes, 64 characters.
//! Content id: prefix = BLAKE3 of content. Route id: random prefix.
//! Own key per purpose, all derived from server secret.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use subtle::ConstantTimeEq;

pub const ID_LEN: usize = 64;

const PREFIX_LEN: usize = 32;

const MAC_LEN: usize = 16;

const ID_BYTE_LEN: usize = PREFIX_LEN + MAC_LEN;

/// Permanent: other text kills every issued id.
const KEY_DERIVATION_CONTEXT: &str = "serval route-id mac v1";

const ETAG_KEY_DERIVATION_CONTEXT: &str = "serval delivery etag v1";

const CURSOR_KEY_DERIVATION_CONTEXT: &str = "serval pagination cursor mac v1";

/// Position, not capability: 128 bits do.
pub const CURSOR_MAC_LEN: usize = 16;

const ETAG_ENCODED_LEN: usize = match base64::encoded_len(blake3::OUT_LEN, false) {
    Some(len) => len,
    None => panic!("BLAKE3 digest encoded length must fit in usize"),
};

pub const ETAG_HEADER_LEN: usize = ETAG_ENCODED_LEN + 2;

#[derive(Clone)]
pub struct IdSigner {
    key: [u8; blake3::KEY_LEN],
    /// ETag must not give away content id.
    etag_key: [u8; blake3::KEY_LEN],
    cursor_key: [u8; blake3::KEY_LEN],
}

impl IdSigner {
    #[must_use]
    pub fn new(secret: &str) -> Self {
        let key = blake3::derive_key(KEY_DERIVATION_CONTEXT, secret.as_bytes());
        let etag_key = blake3::derive_key(ETAG_KEY_DERIVATION_CONTEXT, secret.as_bytes());
        let cursor_key = blake3::derive_key(CURSOR_KEY_DERIVATION_CONTEXT, secret.as_bytes());
        Self {
            key,
            etag_key,
            cursor_key,
        }
    }

    fn mac(&self, prefix: &[u8]) -> [u8; MAC_LEN] {
        let tag = blake3::keyed_hash(&self.key, prefix);
        let mut mac = [0u8; MAC_LEN];
        mac.copy_from_slice(&tag.as_bytes()[..MAC_LEN]);
        mac
    }

    fn assemble(&self, prefix: [u8; PREFIX_LEN]) -> String {
        let mut bytes = [0u8; ID_BYTE_LEN];
        bytes[..PREFIX_LEN].copy_from_slice(&prefix);
        bytes[PREFIX_LEN..].copy_from_slice(&self.mac(&prefix));
        URL_SAFE_NO_PAD.encode(bytes)
    }

    #[must_use]
    pub fn content_id(&self, content: &str) -> String {
        let digest = blake3::hash(content.as_bytes());
        self.assemble(*digest.as_bytes())
    }

    #[must_use]
    pub fn random_id(&self) -> String {
        let mut prefix = [0u8; PREFIX_LEN];
        rand::rng().fill_bytes(&mut prefix);
        self.assemble(prefix)
    }

    #[must_use]
    pub fn etag(&self, target_hash: &str, raw_query: &[u8]) -> String {
        String::from_utf8(self.etag_bytes(target_hash, raw_query).to_vec())
            .expect("ETag bytes are ASCII")
    }

    /// Array, not `String`: hot path allocates nothing.
    #[must_use]
    pub fn etag_bytes(&self, target_hash: &str, raw_query: &[u8]) -> [u8; ETAG_HEADER_LEN] {
        let mut hasher = blake3::Hasher::new_keyed(&self.etag_key);
        hasher.update(target_hash.as_bytes());
        hasher.update(raw_query);
        let tag = hasher.finalize();
        let mut etag = [0u8; ETAG_HEADER_LEN];
        etag[0] = b'"';
        let written = URL_SAFE_NO_PAD
            .encode_slice(tag.as_bytes(), &mut etag[1..ETAG_HEADER_LEN - 1])
            .expect("32-byte BLAKE3 digest encodes to 43 base64url bytes");
        debug_assert_eq!(written, ETAG_ENCODED_LEN);
        etag[ETAG_HEADER_LEN - 1] = b'"';
        etag
    }

    /// Constant time. Array on stack: forged ids come in floods.
    #[must_use]
    pub fn verify(&self, id: &str) -> bool {
        let mut buf = [0u8; ID_BYTE_LEN];
        let Ok(n) = URL_SAFE_NO_PAD.decode_slice(id, &mut buf) else {
            return false;
        };
        if n != ID_BYTE_LEN {
            return false;
        }
        let (prefix, mac) = buf.split_at(PREFIX_LEN);
        let expected = self.mac(prefix);
        expected.ct_eq(mac).into()
    }

    #[must_use]
    pub fn sign_cursor(&self, payload: &[u8]) -> [u8; CURSOR_MAC_LEN] {
        let tag = blake3::keyed_hash(&self.cursor_key, payload);
        let mut mac = [0u8; CURSOR_MAC_LEN];
        mac.copy_from_slice(&tag.as_bytes()[..CURSOR_MAC_LEN]);
        mac
    }

    #[must_use]
    pub fn verify_cursor(&self, payload: &[u8], mac: &[u8]) -> bool {
        if mac.len() != CURSOR_MAC_LEN {
            return false;
        }
        let expected = self.sign_cursor(payload);
        expected.ct_eq(mac).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "test-deployment-secret-please-change";

    fn signer() -> IdSigner {
        IdSigner::new(SECRET)
    }

    fn is_url_safe(id: &str) -> bool {
        id.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }

    #[test]
    fn content_id_is_64_url_safe_chars() {
        let id = signer().content_id("hello world");
        assert_eq!(id.len(), ID_LEN);
        assert!(is_url_safe(&id), "id must be URL-safe Base64: {id}");
    }

    #[test]
    fn random_id_is_64_url_safe_chars() {
        let id = signer().random_id();
        assert_eq!(id.len(), ID_LEN);
        assert!(is_url_safe(&id), "id must be URL-safe Base64: {id}");
    }

    #[test]
    fn content_id_is_deterministic_under_a_fixed_secret() {
        let s = signer();
        assert_eq!(s.content_id("same bytes"), s.content_id("same bytes"));
    }

    #[test]
    fn content_id_differs_for_different_content() {
        let s = signer();
        assert_ne!(s.content_id("a"), s.content_id("b"));
    }

    #[test]
    fn content_id_and_random_id_share_one_format() {
        let s = signer();
        let content = s.content_id("payload");
        let random = s.random_id();
        assert_eq!(content.len(), ID_LEN);
        assert_eq!(random.len(), ID_LEN);
        assert!(is_url_safe(&content) && is_url_safe(&random));
        assert!(s.verify(&content) && s.verify(&random));
    }

    #[test]
    fn random_ids_are_unique() {
        let s = signer();
        assert_ne!(s.random_id(), s.random_id());
    }

    #[test]
    fn fresh_ids_verify() {
        let s = signer();
        assert!(s.verify(&s.content_id("verify me")));
        assert!(s.verify(&s.random_id()));
    }

    #[test]
    fn tampered_mac_is_rejected() {
        let s = signer();
        let id = s.random_id();
        let mut chars: Vec<char> = id.chars().collect();
        let last = chars.len() - 1;
        chars[last] = if chars[last] == 'A' { 'B' } else { 'A' };
        let forged: String = chars.into_iter().collect();
        assert_eq!(forged.len(), ID_LEN);
        assert!(!s.verify(&forged), "a tampered MAC must not verify");
    }

    #[test]
    fn tampered_prefix_is_rejected() {
        let s = signer();
        let id = s.content_id("original");
        let mut chars: Vec<char> = id.chars().collect();
        chars[0] = if chars[0] == 'A' { 'B' } else { 'A' };
        let forged: String = chars.into_iter().collect();
        assert!(!s.verify(&forged), "a tampered prefix must not verify");
    }

    #[test]
    fn malformed_and_wrong_length_ids_are_rejected() {
        let s = signer();
        assert!(!s.verify("too-short"));
        assert!(!s.verify(&"A".repeat(ID_LEN + 4)));
        assert!(!s.verify("not base64 !!!!"));
    }

    #[test]
    fn ids_from_another_secret_are_rejected() {
        let mint = IdSigner::new("attacker-does-not-know-this");
        let guard = signer();
        assert!(!guard.verify(&mint.random_id()));
        assert!(!guard.verify(&mint.content_id("same content")));
    }

    #[test]
    fn key_derivation_separates_secrets() {
        let a = IdSigner::new("secretA-aaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let b = IdSigner::new("secretB-bbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        let id = a.random_id();
        assert!(a.verify(&id));
        assert!(!b.verify(&id));
    }

    #[test]
    fn etag_is_deterministic() {
        let s = signer();
        let hash = s.content_id("payload");
        assert_eq!(s.etag(&hash, b"port=8080"), s.etag(&hash, b"port=8080"));
    }

    #[test]
    fn etag_differs_by_query() {
        let s = signer();
        let hash = s.content_id("payload");
        assert_ne!(s.etag(&hash, b"port=8080"), s.etag(&hash, b"port=9090"));
    }

    #[test]
    fn etag_differs_by_hash() {
        let s = signer();
        let h1 = s.content_id("v1");
        let h2 = s.content_id("v2");
        assert_ne!(s.etag(&h1, b""), s.etag(&h2, b""));
    }

    #[test]
    fn etag_is_double_quoted_string() {
        let s = signer();
        let hash = s.content_id("payload");
        let tag = s.etag(&hash, b"");
        assert!(
            tag.starts_with('"') && tag.ends_with('"'),
            "ETag must be double-quoted: {tag}"
        );
    }

    #[test]
    fn etag_bytes_match_string_api() {
        let s = signer();
        let hash = s.content_id("payload");
        let bytes = s.etag_bytes(&hash, b"port=8080");
        assert_eq!(bytes.len(), ETAG_HEADER_LEN);
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap(),
            s.etag(&hash, b"port=8080")
        );
    }

    #[test]
    fn etag_does_not_equal_content_id() {
        let s = signer();
        let hash = s.content_id("payload");
        let tag_inner = s.etag(&hash, b"").trim_matches('"').to_owned();
        assert_ne!(tag_inner, hash, "ETag inner must not equal the content id");
    }

    #[test]
    fn cursor_mac_is_deterministic() {
        let s = signer();
        assert_eq!(s.sign_cursor(b"payload"), s.sign_cursor(b"payload"));
    }

    #[test]
    fn cursor_mac_differs_by_payload() {
        let s = signer();
        assert_ne!(s.sign_cursor(b"page-a"), s.sign_cursor(b"page-b"));
    }

    #[test]
    fn cursor_mac_verifies_matching_payload() {
        let s = signer();
        let mac = s.sign_cursor(b"payload");
        assert!(s.verify_cursor(b"payload", &mac));
    }

    #[test]
    fn cursor_mac_rejects_tampered_payload() {
        let s = signer();
        let mac = s.sign_cursor(b"payload");
        assert!(!s.verify_cursor(b"other payload", &mac));
    }

    #[test]
    fn cursor_mac_rejects_wrong_length() {
        let s = signer();
        assert!(!s.verify_cursor(b"payload", b"short"));
    }

    #[test]
    fn cursor_mac_rejects_another_secret() {
        let mint = IdSigner::new("attacker-does-not-know-this");
        let guard = signer();
        let mac = mint.sign_cursor(b"payload");
        assert!(!guard.verify_cursor(b"payload", &mac));
    }

    #[test]
    fn cursor_key_is_distinct_from_id_and_etag_keys() {
        let s = signer();
        let payload = b"same-bytes";
        let cursor_mac = s.sign_cursor(payload);
        let id_mac = s.mac(payload);
        assert_ne!(cursor_mac, id_mac);
    }
}
