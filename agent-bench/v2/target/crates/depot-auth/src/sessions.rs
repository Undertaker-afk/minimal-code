use depot_core::{DomainError, DomainResult, Id, Timestamp};
use std::collections::HashMap;
use std::fmt;

/// Marker type for session IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionTag;

/// Strongly-typed session identifier.
pub type SessionId = Id<SessionTag>;

/// Session lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionStatus {
    Active,
    Revoked,
    Expired,
}

impl SessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionStatus::Active => "active",
            SessionStatus::Revoked => "revoked",
            SessionStatus::Expired => "expired",
        }
    }
}

impl fmt::Display for SessionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A user session with sliding-window expiry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    pub user_id: Id<crate::users::UserTag>,
    pub created_at: Timestamp,
    pub last_seen_at: Timestamp,
    pub expires_at: Timestamp,
    pub absolute_expires_at: Timestamp,
    pub revoked_at: Option<Timestamp>,
    pub metadata: String,
}

impl Session {
    pub fn status_at(&self, now: Timestamp) -> SessionStatus {
        if self.revoked_at.is_some() {
            return SessionStatus::Revoked;
        }
        if now >= self.expires_at || now >= self.absolute_expires_at {
            return SessionStatus::Expired;
        }
        SessionStatus::Active
    }

    pub fn is_active(&self, now: Timestamp) -> bool {
        self.status_at(now) == SessionStatus::Active
    }
}

/// Session policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPolicy {
    pub idle_ttl_ms: i64,
    pub absolute_ttl_ms: i64,
    pub refresh_window_ms: i64,
}

impl SessionPolicy {
    pub fn validate(&self) -> DomainResult<()> {
        if self.idle_ttl_ms <= 0 {
            return Err(DomainError::invalid("idle_ttl_ms", "must be > 0"));
        }
        if self.absolute_ttl_ms <= 0 {
            return Err(DomainError::invalid("absolute_ttl_ms", "must be > 0"));
        }
        if self.absolute_ttl_ms < self.idle_ttl_ms {
            return Err(DomainError::invalid("absolute_ttl_ms", "must be >= idle_ttl_ms"));
        }
        if self.refresh_window_ms < 0 {
            return Err(DomainError::invalid("refresh_window_ms", "must be >= 0"));
        }
        Ok(())
    }
}

impl Default for SessionPolicy {
    fn default() -> Self {
        SessionPolicy {
            idle_ttl_ms: 30 * 60 * 1000,
            absolute_ttl_ms: 24 * 60 * 60 * 1000,
            refresh_window_ms: 10 * 60 * 1000,
        }
    }
}

/// Deterministic session ID generator.
pub fn derive_session_id(seed: &[u8], user_id: &str, counter: u64) -> SessionId {
    let mut msg = Vec::new();
    msg.extend_from_slice(user_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(&counter.to_be_bytes());
    let mac = crate::hashing::hmac_sha256(seed, &msg);
    let hex = crate::password::hex_encode(&mac[..16]);
    SessionId::new(format!("ses_{hex}"))
}

/// Create a new session.
pub fn create_session(
    seed: &[u8],
    counter: u64,
    user_id: Id<crate::users::UserTag>,
    now: Timestamp,
    policy: SessionPolicy,
    metadata: impl Into<String>,
) -> DomainResult<Session> {
    policy.validate()?;
    let id = derive_session_id(seed, user_id.as_str(), counter);
    let expires_at = now.plus_millis(policy.idle_ttl_ms);
    let absolute_expires_at = now.plus_millis(policy.absolute_ttl_ms);
    Ok(Session {
        id,
        user_id,
        created_at: now,
        last_seen_at: now,
        expires_at,
        absolute_expires_at,
        revoked_at: None,
        metadata: metadata.into(),
    })
}

/// Refresh a session.
pub fn refresh_session(session: &mut Session, now: Timestamp, policy: SessionPolicy) -> DomainResult<()> {
    policy.validate()?;
    match session.status_at(now) {
        SessionStatus::Revoked => return Err(DomainError::Conflict("session revoked".to_string())),
        SessionStatus::Expired => return Err(DomainError::Conflict("session expired".to_string())),
        SessionStatus::Active => {}
    }
    session.last_seen_at = now;
    let remaining = session.expires_at.since(now);
    if remaining <= policy.refresh_window_ms {
        let new_expiry = now.plus_millis(policy.idle_ttl_ms);
        session.expires_at = if new_expiry.0 < session.absolute_expires_at.0 {
            new_expiry
        } else {
            session.absolute_expires_at
        };
    }
    Ok(())
}

/// Revoke a session.
pub fn revoke_session(session: &mut Session, now: Timestamp) {
    if session.revoked_at.is_none() {
        session.revoked_at = Some(now);
    }
}

/// In-memory session store.
#[derive(Debug, Clone, Default)]
pub struct SessionStore {
    sessions: HashMap<String, Session>,
}

impl SessionStore {
    pub fn new() -> Self {
        SessionStore { sessions: HashMap::new() }
    }

    pub fn insert(&mut self, session: Session) {
        self.sessions.insert(session.id.to_string(), session);
    }

    pub fn get(&self, id: &SessionId) -> Option<&Session> {
        self.sessions.get(id.as_str())
    }

    pub fn get_mut(&mut self, id: &SessionId) -> Option<&mut Session> {
        self.sessions.get_mut(id.as_str())
    }

    pub fn remove(&mut self, id: &SessionId) -> Option<Session> {
        self.sessions.remove(id.as_str())
    }

    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    pub fn sessions_for_user(&self, user_id: &str) -> Vec<&Session> {
        let mut v: Vec<&Session> = self.sessions.values().filter(|s| s.user_id.as_str() == user_id).collect();
        v.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.as_str().cmp(b.id.as_str())));
        v
    }

    pub fn active_sessions_for_user(&self, user_id: &str, now: Timestamp) -> Vec<&Session> {
        self.sessions_for_user(user_id).into_iter().filter(|s| s.is_active(now)).collect()
    }

    pub fn revoke_all_for_user(&mut self, user_id: &str, now: Timestamp) -> usize {
        let mut count = 0usize;
        for s in self.sessions.values_mut() {
            if s.user_id.as_str() == user_id && s.revoked_at.is_none() {
                s.revoked_at = Some(now);
                count += 1;
            }
        }
        count
    }

    pub fn purge(&mut self, now: Timestamp, retain_before: Timestamp) -> usize {
        let before = self.sessions.len();
        self.sessions.retain(|_, s| {
            let status = s.status_at(now);
            match status {
                SessionStatus::Active => true,
                SessionStatus::Revoked | SessionStatus::Expired => {
                    let ref_time = s.revoked_at.unwrap_or(s.expires_at);
                    ref_time >= retain_before
                }
            }
        });
        before - self.sessions.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::UserTag;
    use depot_core::Timestamp;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }
    fn uid() -> Id<UserTag> {
        Id::new("U-1")
    }

    #[test]
    fn create_and_refresh() {
        let policy = SessionPolicy {
            idle_ttl_ms: 1000,
            absolute_ttl_ms: 5000,
            refresh_window_ms: 500,
        };
        let mut s = create_session(b"seed", 1, uid(), ts(0), policy, "test").unwrap();
        assert!(s.is_active(ts(500)));
        refresh_session(&mut s, ts(400), policy).unwrap();
        assert_eq!(s.expires_at, ts(1000));
        refresh_session(&mut s, ts(600), policy).unwrap();
        assert_eq!(s.expires_at, ts(1600));
    }

    #[test]
    fn absolute_cap() {
        let policy = SessionPolicy { idle_ttl_ms: 1000, absolute_ttl_ms: 1500, refresh_window_ms: 1000 };
        let mut s = create_session(b"seed", 1, uid(), ts(0), policy, "").unwrap();
        refresh_session(&mut s, ts(800), policy).unwrap();
        assert_eq!(s.expires_at, ts(1500));
        assert!(!s.is_active(ts(1500)));
    }

    #[test]
    fn revoke_idempotent() {
        let policy = SessionPolicy::default();
        let mut s = create_session(b"seed", 1, uid(), ts(0), policy, "").unwrap();
        revoke_session(&mut s, ts(10));
        revoke_session(&mut s, ts(20));
        assert_eq!(s.revoked_at, Some(ts(10)));
        assert_eq!(s.status_at(ts(10)), SessionStatus::Revoked);
    }
}
