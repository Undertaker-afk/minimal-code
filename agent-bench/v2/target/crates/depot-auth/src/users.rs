use depot_core::{DomainError, DomainResult, Id, Timestamp};
use std::fmt;

/// Marker type for user IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserTag;

/// Strongly-typed user identifier.
pub type UserId = Id<UserTag>;

/// User account status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UserStatus {
    Active,
    Disabled,
    Locked,
    Pending,
}

impl UserStatus {
    pub fn can_authenticate(self) -> bool {
        matches!(self, UserStatus::Active)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            UserStatus::Active => "active",
            UserStatus::Disabled => "disabled",
            UserStatus::Locked => "locked",
            UserStatus::Pending => "pending",
        }
    }

    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "active" => Ok(UserStatus::Active),
            "disabled" => Ok(UserStatus::Disabled),
            "locked" => Ok(UserStatus::Locked),
            "pending" => Ok(UserStatus::Pending),
            other => Err(DomainError::invalid(
                "user_status",
                format!("unknown status {other:?}"),
            )),
        }
    }
}

impl fmt::Display for UserStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A user account record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub email: String,
    pub display_name: String,
    pub password_hash: String,
    pub status: UserStatus,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub last_login_at: Option<Timestamp>,
}

impl User {
    pub fn new(
        id: UserId,
        email: &str,
        display_name: impl Into<String>,
        password_hash: impl Into<String>,
        now: Timestamp,
    ) -> DomainResult<Self> {
        let email = normalize_email(email);
        validate_email(&email)?;
        let display_name = display_name.into();
        validate_display_name(&display_name)?;
        Ok(User {
            id,
            email,
            display_name,
            password_hash: password_hash.into(),
            status: UserStatus::Active,
            created_at: now,
            updated_at: now,
            last_login_at: None,
        })
    }

    pub fn can_authenticate(&self) -> bool {
        self.status.can_authenticate()
    }

    pub fn record_login(&mut self, now: Timestamp) {
        self.last_login_at = Some(now);
        self.updated_at = now;
    }

    pub fn set_password_hash(&mut self, hash: impl Into<String>, now: Timestamp) {
        self.password_hash = hash.into();
        self.updated_at = now;
    }

    pub fn set_status(&mut self, status: UserStatus, now: Timestamp) {
        self.status = status;
        self.updated_at = now;
    }

    pub fn set_display_name(&mut self, name: impl Into<String>, now: Timestamp) -> DomainResult<()> {
        let name = name.into();
        validate_display_name(&name)?;
        self.display_name = name;
        self.updated_at = now;
        Ok(())
    }

    pub fn set_email(&mut self, email: &str, now: Timestamp) -> DomainResult<()> {
        let email = normalize_email(email);
        validate_email(&email)?;
        self.email = email;
        self.updated_at = now;
        Ok(())
    }
}

/// Normalize an email address: trim and lowercase.
pub fn normalize_email(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// Validate a normalized email address.
pub fn validate_email(email: &str) -> DomainResult<()> {
    if email.is_empty() {
        return Err(DomainError::invalid("email", "must not be empty"));
    }
    if email.len() > 320 {
        return Err(DomainError::invalid("email", "too long"));
    }
    let parts: Vec<&str> = email.split('@').collect();
    if parts.len() != 2 {
        return Err(DomainError::invalid("email", "must contain exactly one '@'"));
    }
    let local = parts[0];
    let domain = parts[1];
    validate_local_part(local)?;
    validate_domain(domain)?;
    Ok(())
}

fn validate_local_part(local: &str) -> DomainResult<()> {
    if local.is_empty() {
        return Err(DomainError::invalid("email", "local part must not be empty"));
    }
    if local.len() > 64 {
        return Err(DomainError::invalid("email", "local part too long"));
    }
    if local.starts_with('.') || local.ends_with('.') {
        return Err(DomainError::invalid("email", "local part must not start or end with '.'"));
    }
    if local.contains("..") {
        return Err(DomainError::invalid("email", "local part must not contain '..'"));
    }
    for ch in local.bytes() {
        let ok = ch.is_ascii_alphanumeric() || matches!(ch, b'.' | b'_' | b'%' | b'+' | b'-');
        if !ok {
            return Err(DomainError::invalid(
                "email",
                format!("invalid character '{}' in local part", ch as char),
            ));
        }
    }
    Ok(())
}

fn validate_domain(domain: &str) -> DomainResult<()> {
    if domain.is_empty() {
        return Err(DomainError::invalid("email", "domain must not be empty"));
    }
    if domain.len() > 255 {
        return Err(DomainError::invalid("email", "domain too long"));
    }
    if !domain.contains('.') {
        return Err(DomainError::invalid("email", "domain must contain at least one '.'"));
    }
    if domain.starts_with('.') || domain.ends_with('.') {
        return Err(DomainError::invalid("email", "domain must not start or end with '.'"));
    }
    for label in domain.split('.') {
        validate_domain_label(label)?;
    }
    Ok(())
}

fn validate_domain_label(label: &str) -> DomainResult<()> {
    if label.is_empty() {
        return Err(DomainError::invalid("email", "domain label must not be empty"));
    }
    if label.len() > 63 {
        return Err(DomainError::invalid("email", "domain label too long"));
    }
    if label.starts_with('-') || label.ends_with('-') {
        return Err(DomainError::invalid(
            "email",
            "domain label must not start or end with '-'",
        ));
    }
    for ch in label.bytes() {
        let ok = ch.is_ascii_alphanumeric() || ch == b'-';
        if !ok {
            return Err(DomainError::invalid(
                "email",
                format!("invalid character '{}' in domain", ch as char),
            ));
        }
    }
    Ok(())
}

/// Validate a display name.
pub fn validate_display_name(name: &str) -> DomainResult<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(DomainError::invalid("display_name", "must not be empty"));
    }
    let char_count = trimmed.chars().count();
    if char_count > 128 {
        return Err(DomainError::invalid("display_name", "must be at most 128 characters"));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(DomainError::invalid("display_name", "must not contain control characters"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::Timestamp;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn normalize_trims_and_lowercases() {
        assert_eq!(normalize_email("  Alice@Example.COM  "), "alice@example.com");
    }

    #[test]
    fn validate_email_accepts_good() {
        assert!(validate_email("alice@example.com").is_ok());
        assert!(validate_email("a.b+c_d%z@example.co.uk").is_ok());
    }

    #[test]
    fn validate_email_rejects_bad() {
        assert!(validate_email("").is_err());
        assert!(validate_email("no-at").is_err());
        assert!(validate_email("a@@b.com").is_err());
        assert!(validate_email("@example.com").is_err());
        assert!(validate_email("alice@").is_err());
        assert!(validate_email("alice@localhost").is_err());
        assert!(validate_email(".alice@example.com").is_err());
        assert!(validate_email("alice..b@example.com").is_err());
        assert!(validate_email("alice@-example.com").is_err());
        assert!(validate_email("alice@example-.com").is_err());
    }

    #[test]
    fn user_new_normalizes_email() {
        let u = User::new(UserId::new("U-1"), "  Bob@EXAMPLE.com ", "Bob", "hash", ts(1000)).unwrap();
        assert_eq!(u.email, "bob@example.com");
        assert!(u.can_authenticate());
    }

    #[test]
    fn user_status_transitions() {
        let mut u = User::new(UserId::new("U-1"), "a@b.co", "A", "h", ts(0)).unwrap();
        assert!(u.can_authenticate());
        u.set_status(UserStatus::Locked, ts(10));
        assert!(!u.can_authenticate());
        assert_eq!(u.updated_at, ts(10));
    }
}
