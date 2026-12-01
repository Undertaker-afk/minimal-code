use crate::hashing::{hmac_sha256, sha256};
use crate::password::hex_encode;
use depot_core::{DomainError, DomainResult, Id, Timestamp};
use std::fmt;

/// Marker type for API token IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TokenTag;

/// Strongly-typed token identifier.
pub type TokenId = Id<TokenTag>;

/// Scope attached to an API token.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TokenScope(pub String);

impl TokenScope {
    pub fn new(s: impl Into<String>) -> DomainResult<Self> {
        let s = s.into();
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(DomainError::invalid("token_scope", "must not be empty"));
        }
        if trimmed.len() > 128 {
            return Err(DomainError::invalid("token_scope", "too long"));
        }
        if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(DomainError::invalid(
                "token_scope",
                "must not contain whitespace or control characters",
            ));
        }
        Ok(TokenScope(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TokenScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An API token record as stored in the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiToken {
    pub id: TokenId,
    pub user_id: Id<crate::users::UserTag>,
    pub name: String,
    pub prefix: String,
    pub token_hash: [u8; 32],
    pub scopes: Vec<TokenScope>,
    pub created_at: Timestamp,
    pub expires_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
}

impl ApiToken {
    pub fn is_valid(&self, now: Timestamp) -> bool {
        if self.revoked_at.is_some() {
            return false;
        }
        if let Some(exp) = self.expires_at {
            if now >= exp {
                return false;
            }
        }
        true
    }

    pub fn revoke(&mut self, now: Timestamp) {
        if self.revoked_at.is_none() {
            self.revoked_at = Some(now);
        }
    }

    pub fn touch(&mut self, now: Timestamp) {
        self.last_used_at = Some(now);
    }

    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s.as_str() == scope)
    }
}

/// Result of generating a new token: the record (hash-only) and the raw secret.
#[derive(Debug, Clone)]
pub struct GeneratedToken {
    pub record: ApiToken,
    pub raw_token: String,
}

/// Deterministically generate a raw API token from seed + counter.
pub fn generate_raw_token(seed: &[u8], counter: u64, user_id: &str, name: &str) -> String {
    let mut msg = Vec::new();
    msg.extend_from_slice(user_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(name.as_bytes());
    msg.push(0);
    msg.extend_from_slice(&counter.to_be_bytes());
    let mac = hmac_sha256(seed, &msg);
    let secret_hex = hex_encode(&mac);
    let prefix8 = &secret_hex[..8];
    format!("dpt_{prefix8}_{secret_hex}")
}

/// Hash a raw token for storage. Uses SHA-256.
pub fn hash_raw_token(raw: &str) -> [u8; 32] {
    sha256(raw.as_bytes())
}

/// Extract the display prefix from a raw token.
pub fn token_display_prefix(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let take = chars.len().min(12);
    chars[..take].iter().collect()
}

/// Generate an API token record and its raw secret.
pub fn generate_token(
    seed: &[u8],
    counter: u64,
    id: TokenId,
    user_id: Id<crate::users::UserTag>,
    name: impl Into<String>,
    scopes: Vec<TokenScope>,
    created_at: Timestamp,
    expires_at: Option<Timestamp>,
) -> DomainResult<GeneratedToken> {
    let name = name.into();
    validate_token_name(&name)?;
    if let Some(exp) = expires_at {
        if exp <= created_at {
            return Err(DomainError::invalid(
                "expires_at",
                "expiry must be after creation time",
            ));
        }
    }

    let raw_token = generate_raw_token(seed, counter, user_id.as_str(), &name);
    let token_hash = hash_raw_token(&raw_token);
    let prefix = token_display_prefix(&raw_token);

    let record = ApiToken {
        id,
        user_id,
        name,
        prefix,
        token_hash,
        scopes,
        created_at,
        expires_at,
        revoked_at: None,
        last_used_at: None,
    };

    Ok(GeneratedToken { record, raw_token })
}

/// Verify a raw token against a stored hash using constant-time comparison.
pub fn verify_token_hash(raw: &str, expected_hash: &[u8; 32]) -> bool {
    let actual = hash_raw_token(raw);
    crate::password::constant_time_eq(&actual, expected_hash)
}

/// Validate a token name label.
pub fn validate_token_name(name: &str) -> DomainResult<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(DomainError::invalid("token_name", "must not be empty"));
    }
    if trimmed.chars().count() > 128 {
        return Err(DomainError::invalid("token_name", "too long (max 128 chars)"));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(DomainError::invalid(
            "token_name",
            "must not contain control characters",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::UserTag;
    use depot_core::Timestamp;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn generate_is_deterministic() {
        let seed = b"seed";
        let scopes = vec![TokenScope::new("orders:read").unwrap()];
        let a = generate_token(seed, 1, TokenId::new("T-1"), Id::<UserTag>::new("U-1"), "ci", scopes.clone(), ts(1000), None).unwrap();
        let b = generate_token(seed, 1, TokenId::new("T-1"), Id::<UserTag>::new("U-1"), "ci", scopes, ts(1000), None).unwrap();
        assert_eq!(a.raw_token, b.raw_token);
        assert_eq!(a.record.token_hash, b.record.token_hash);
    }

    #[test]
    fn verify_hash_matches() {
        let g = generate_token(b"seed", 7, TokenId::new("T-1"), Id::<UserTag>::new("U-1"), "t", vec![], ts(0), None).unwrap();
        assert!(verify_token_hash(&g.raw_token, &g.record.token_hash));
        assert!(!verify_token_hash("dpt_deadbeef_wrong", &g.record.token_hash));
    }

    #[test]
    fn token_validity_and_revocation() {
        let mut g = generate_token(b"s", 1, TokenId::new("T-1"), Id::<UserTag>::new("U-1"), "t", vec![], ts(100), Some(ts(200))).unwrap();
        assert!(g.record.is_valid(ts(150)));
        assert!(!g.record.is_valid(ts(200)));
        g.record.revoke(ts(150));
        assert!(!g.record.is_valid(ts(150)));
    }
}
