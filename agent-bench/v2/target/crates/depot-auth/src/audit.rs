use depot_core::{Page, PageRequest, Timestamp};
use std::fmt;

/// Who performed an audited action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditActor {
    User(String),
    Token(String),
    System,
    Anonymous,
}

impl AuditActor {
    pub fn as_str(&self) -> &str {
        match self {
            AuditActor::User(id) => id.as_str(),
            AuditActor::Token(id) => id.as_str(),
            AuditActor::System => "system",
            AuditActor::Anonymous => "anonymous",
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            AuditActor::User(_) => "user",
            AuditActor::Token(_) => "token",
            AuditActor::System => "system",
            AuditActor::Anonymous => "anonymous",
        }
    }
}

impl fmt::Display for AuditActor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuditActor::User(id) => write!(f, "user:{id}"),
            AuditActor::Token(id) => write!(f, "token:{id}"),
            AuditActor::System => write!(f, "system"),
            AuditActor::Anonymous => write!(f, "anonymous"),
        }
    }
}

/// The kind of action that was audited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditAction {
    UserCreated,
    UserUpdated,
    UserStatusChanged,
    LoginSucceeded,
    LoginFailed,
    PasswordChanged,
    TokenCreated,
    TokenRevoked,
    TokenUsed,
    SessionCreated,
    SessionRefreshed,
    SessionRevoked,
    RoleCreated,
    RoleUpdated,
    RoleDeleted,
    PermissionGranted,
    PermissionDenied,
    RateLimitExceeded,
    Custom(String),
}

impl AuditAction {
    pub fn as_str(&self) -> &str {
        match self {
            AuditAction::UserCreated => "user.created",
            AuditAction::UserUpdated => "user.updated",
            AuditAction::UserStatusChanged => "user.status_changed",
            AuditAction::LoginSucceeded => "auth.login_succeeded",
            AuditAction::LoginFailed => "auth.login_failed",
            AuditAction::PasswordChanged => "auth.password_changed",
            AuditAction::TokenCreated => "token.created",
            AuditAction::TokenRevoked => "token.revoked",
            AuditAction::TokenUsed => "token.used",
            AuditAction::SessionCreated => "session.created",
            AuditAction::SessionRefreshed => "session.refreshed",
            AuditAction::SessionRevoked => "session.revoked",
            AuditAction::RoleCreated => "rbac.role_created",
            AuditAction::RoleUpdated => "rbac.role_updated",
            AuditAction::RoleDeleted => "rbac.role_deleted",
            AuditAction::PermissionGranted => "rbac.permission_granted",
            AuditAction::PermissionDenied => "rbac.permission_denied",
            AuditAction::RateLimitExceeded => "rate_limit.exceeded",
            AuditAction::Custom(s) => s.as_str(),
        }
    }
}

impl fmt::Display for AuditAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Outcome of an audited action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOutcome {
    Success,
    Failure,
    Denied,
}

impl AuditOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            AuditOutcome::Success => "success",
            AuditOutcome::Failure => "failure",
            AuditOutcome::Denied => "denied",
        }
    }
}

impl fmt::Display for AuditOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A single audit log entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub seq: u64,
    pub timestamp: Timestamp,
    pub actor: AuditActor,
    pub action: AuditAction,
    pub outcome: AuditOutcome,
    pub target: String,
    pub detail: String,
}

impl AuditEntry {
    pub fn new(
        seq: u64,
        timestamp: Timestamp,
        actor: AuditActor,
        action: AuditAction,
        outcome: AuditOutcome,
        target: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        AuditEntry {
            seq,
            timestamp,
            actor,
            action,
            outcome,
            target: target.into(),
            detail: detail.into(),
        }
    }
}

/// Filter criteria for querying audit entries.
#[derive(Debug, Clone, Default)]
pub struct AuditFilter {
    pub actor_kind: Option<String>,
    pub actor_id: Option<String>,
    pub action_prefix: Option<String>,
    pub outcome: Option<AuditOutcome>,
    pub target: Option<String>,
    pub since: Option<Timestamp>,
    pub until: Option<Timestamp>,
}

impl AuditFilter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn actor_kind(mut self, kind: impl Into<String>) -> Self {
        self.actor_kind = Some(kind.into());
        self
    }
    pub fn actor_id(mut self, id: impl Into<String>) -> Self {
        self.actor_id = Some(id.into());
        self
    }
    pub fn action_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.action_prefix = Some(prefix.into());
        self
    }
    pub fn outcome(mut self, outcome: AuditOutcome) -> Self {
        self.outcome = Some(outcome);
        self
    }
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
    pub fn since(mut self, ts: Timestamp) -> Self {
        self.since = Some(ts);
        self
    }
    pub fn until(mut self, ts: Timestamp) -> Self {
        self.until = Some(ts);
        self
    }

    pub fn matches(&self, e: &AuditEntry) -> bool {
        if let Some(ref kind) = self.actor_kind {
            if e.actor.kind() != kind.as_str() {
                return false;
            }
        }
        if let Some(ref id) = self.actor_id {
            if e.actor.as_str() != id.as_str() {
                return false;
            }
        }
        if let Some(ref prefix) = self.action_prefix {
            if !e.action.as_str().starts_with(prefix.as_str()) {
                return false;
            }
        }
        if let Some(outcome) = self.outcome {
            if e.outcome != outcome {
                return false;
            }
        }
        if let Some(ref target) = self.target {
            if e.target != *target {
                return false;
            }
        }
        if let Some(since) = self.since {
            if e.timestamp < since {
                return false;
            }
        }
        if let Some(until) = self.until {
            if e.timestamp > until {
                return false;
            }
        }
        true
    }
}

/// Append-only in-memory audit log.
#[derive(Debug, Clone, Default)]
pub struct AuditLog {
    entries: Vec<AuditEntry>,
    next_seq: u64,
}

impl AuditLog {
    pub fn new() -> Self {
        AuditLog {
            entries: Vec::new(),
            next_seq: 1,
        }
    }

    pub fn append(
        &mut self,
        timestamp: Timestamp,
        actor: AuditActor,
        action: AuditAction,
        outcome: AuditOutcome,
        target: impl Into<String>,
        detail: impl Into<String>,
    ) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.entries.push(AuditEntry::new(
            seq, timestamp, actor, action, outcome, target, detail,
        ));
        seq
    }

    pub fn push(&mut self, mut entry: AuditEntry) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        entry.seq = seq;
        self.entries.push(entry);
        seq
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &AuditEntry> {
        self.entries.iter()
    }

    pub fn query(&self, filter: &AuditFilter) -> Vec<&AuditEntry> {
        self.entries.iter().filter(|e| filter.matches(e)).collect()
    }

    pub fn query_page(&self, filter: &AuditFilter, req: PageRequest) -> Page<AuditEntry> {
        let matched: Vec<AuditEntry> = self
            .entries
            .iter()
            .filter(|e| filter.matches(e))
            .cloned()
            .collect();
        Page::from_vec(matched, req)
    }

    pub fn recent(&self, n: usize) -> Vec<&AuditEntry> {
        let len = self.entries.len();
        let start = len.saturating_sub(n);
        self.entries[start..].iter().collect()
    }

    pub fn drain_before(&mut self, cutoff: Timestamp) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| e.timestamp >= cutoff);
        before - self.entries.len()
    }

    pub fn get_by_seq(&self, seq: u64) -> Option<&AuditEntry> {
        self.entries.iter().find(|e| e.seq == seq)
    }
}

pub fn filter_entries<'a>(entries: &'a [AuditEntry], filter: &AuditFilter) -> Vec<&'a AuditEntry> {
    entries.iter().filter(|e| filter.matches(e)).collect()
}

pub fn paginate_entries(entries: &[AuditEntry], filter: &AuditFilter, req: PageRequest) -> Page<AuditEntry> {
    let matched: Vec<AuditEntry> = entries
        .iter()
        .filter(|e| filter.matches(e))
        .cloned()
        .collect();
    Page::from_vec(matched, req)
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::Timestamp;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn append_and_query() {
        let mut log = AuditLog::new();
        log.append(ts(10), AuditActor::User("U-1".into()), AuditAction::LoginSucceeded, AuditOutcome::Success, "U-1", "ok");
        log.append(ts(20), AuditActor::User("U-2".into()), AuditAction::LoginFailed, AuditOutcome::Failure, "U-2", "bad pw");
        let f = AuditFilter::new().action_prefix("auth.login_").outcome(AuditOutcome::Failure);
        let hits = log.query(&f);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].target, "U-2");
    }

    #[test]
    fn pagination() {
        let mut log = AuditLog::new();
        for i in 0..25 {
            log.append(ts(i), AuditActor::System, AuditAction::Custom("tick".into()), AuditOutcome::Success, "sys", format!("i={i}"));
        }
        let page = log.query_page(&AuditFilter::new(), PageRequest::new(2, 10));
        assert_eq!(page.items.len(), 10);
        assert_eq!(page.total, 25);
        assert_eq!(page.page, 2);
        assert_eq!(page.items[0].seq, 11);
    }
}
