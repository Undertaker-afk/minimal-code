use crate::audit::{AuditAction, AuditActor, AuditFilter, AuditLog, AuditOutcome};
use crate::password::{hash_password, verify_password, Pbkdf2Params};
use crate::rate_limiting::{FixedWindowLimiter, RateLimitDecision, RateLimitKey, TokenBucketLimiter};
use crate::rbac::{check_permit, Permission, PermissionDecision, Rbac, Role};
use crate::sessions::{self, Session, SessionId, SessionPolicy, SessionStore};
use crate::tokens::{generate_token, hash_raw_token, ApiToken, GeneratedToken, TokenId, TokenScope};
use crate::users::{normalize_email, validate_display_name, validate_email, User, UserId, UserStatus};
use depot_core::{DomainError, DomainResult, Page, PageRequest, Timestamp};
use std::collections::HashMap;

/// Configuration for `AuthService` password hashing.
#[derive(Debug, Clone, Copy)]
pub struct AuthConfig {
    pub pbkdf2: Pbkdf2Params,
}

impl Default for AuthConfig {
    fn default() -> Self {
        AuthConfig {
            pbkdf2: Pbkdf2Params {
                iterations: 10_000,
                dk_len: 32,
            },
        }
    }
}

/// Cohesive authentication/authorization service.
#[derive(Debug)]
pub struct AuthService {
    config: AuthConfig,
    users: HashMap<String, User>,
    email_index: HashMap<String, String>,
    tokens: HashMap<String, ApiToken>,
    token_hash_index: HashMap<[u8; 32], String>,
    sessions: SessionStore,
    rbac: Rbac,
    audit: AuditLog,
    token_buckets: HashMap<String, TokenBucketLimiter>,
    fixed_windows: HashMap<String, FixedWindowLimiter>,
}

impl Default for AuthService {
    fn default() -> Self {
        Self::new(AuthConfig::default())
    }
}

impl AuthService {
    pub fn new(config: AuthConfig) -> Self {
        AuthService {
            config,
            users: HashMap::new(),
            email_index: HashMap::new(),
            tokens: HashMap::new(),
            token_hash_index: HashMap::new(),
            sessions: SessionStore::new(),
            rbac: Rbac::new(),
            audit: AuditLog::new(),
            token_buckets: HashMap::new(),
            fixed_windows: HashMap::new(),
        }
    }

    pub fn config(&self) -> &AuthConfig {
        &self.config
    }

    // -- Users --

    pub fn register_user(
        &mut self,
        id: UserId,
        email: &str,
        display_name: &str,
        password: &str,
        salt: &[u8],
        now: Timestamp,
    ) -> DomainResult<&User> {
        let normalized = normalize_email(email);
        validate_email(&normalized)?;
        validate_display_name(display_name)?;
        if self.users.contains_key(id.as_str()) {
            return Err(DomainError::Conflict(format!("user {} already exists", id.as_str())));
        }
        if self.email_index.contains_key(&normalized) {
            return Err(DomainError::Conflict(format!("email {normalized} already registered")));
        }
        if password.is_empty() {
            return Err(DomainError::invalid("password", "must not be empty"));
        }
        if salt.is_empty() {
            return Err(DomainError::invalid("salt", "must not be empty"));
        }
        let password_hash = hash_password(password, salt, self.config.pbkdf2);
        let user = User::new(id.clone(), &normalized, display_name, password_hash, now)?;
        self.email_index.insert(normalized.clone(), id.as_str().to_string());
        self.users.insert(id.as_str().to_string(), user);
        self.audit.append(now, AuditActor::System, AuditAction::UserCreated, AuditOutcome::Success, id.as_str(), format!("email={normalized}"));
        Ok(self.users.get(id.as_str()).expect("just inserted"))
    }

    pub fn get_user(&self, id: &str) -> Option<&User> {
        self.users.get(id)
    }

    pub fn get_user_by_email(&self, email: &str) -> Option<&User> {
        let norm = normalize_email(email);
        self.email_index.get(&norm).and_then(|id| self.users.get(id))
    }

    pub fn list_users(&self) -> Vec<&User> {
        let mut v: Vec<&User> = self.users.values().collect();
        v.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        v
    }

    pub fn authenticate_password(&mut self, email: &str, password: &str, now: Timestamp) -> DomainResult<UserId> {
        let norm = normalize_email(email);
        let user_id = match self.email_index.get(&norm) {
            Some(id) => id.clone(),
            None => {
                self.audit.append(now, AuditActor::Anonymous, AuditAction::LoginFailed, AuditOutcome::Failure, &norm, "unknown email");
                return Err(DomainError::not_found("user", norm));
            }
        };
        let (status, hash, uid) = {
            let u = self.users.get(&user_id).expect("index consistent");
            (u.status, u.password_hash.clone(), u.id.clone())
        };
        if !status.can_authenticate() {
            self.audit.append(now, AuditActor::User(user_id.clone()), AuditAction::LoginFailed, AuditOutcome::Denied, &user_id, format!("status={status}"));
            return Err(DomainError::Conflict(format!("user {user_id} cannot authenticate (status={status})")));
        }
        let ok = verify_password(password, &hash)?;
        if !ok {
            self.audit.append(now, AuditActor::User(user_id.clone()), AuditAction::LoginFailed, AuditOutcome::Failure, &user_id, "bad password");
            return Err(DomainError::invalid("credentials", "invalid email or password"));
        }
        let u = self.users.get_mut(&user_id).expect("exists");
        u.record_login(now);
        self.audit.append(now, AuditActor::User(user_id.clone()), AuditAction::LoginSucceeded, AuditOutcome::Success, &user_id, "password");
        Ok(uid)
    }

    pub fn change_password(&mut self, user_id: &str, old_password: &str, new_password: &str, new_salt: &[u8], now: Timestamp) -> DomainResult<()> {
        let user = self.users.get(user_id).ok_or_else(|| DomainError::not_found("user", user_id.to_string()))?;
        if !user.status.can_authenticate() {
            return Err(DomainError::Conflict(format!("user {user_id} cannot authenticate")));
        }
        let ok = verify_password(old_password, &user.password_hash)?;
        if !ok {
            self.audit.append(now, AuditActor::User(user_id.to_string()), AuditAction::PasswordChanged, AuditOutcome::Failure, user_id, "old password mismatch");
            return Err(DomainError::invalid("credentials", "invalid old password"));
        }
        if new_password.is_empty() {
            return Err(DomainError::invalid("new_password", "must not be empty"));
        }
        if new_salt.is_empty() {
            return Err(DomainError::invalid("salt", "must not be empty"));
        }
        let new_hash = hash_password(new_password, new_salt, self.config.pbkdf2);
        let user = self.users.get_mut(user_id).expect("exists");
        user.set_password_hash(new_hash, now);
        self.audit.append(now, AuditActor::User(user_id.to_string()), AuditAction::PasswordChanged, AuditOutcome::Success, user_id, "password updated");
        Ok(())
    }

    pub fn set_user_status(&mut self, user_id: &str, status: UserStatus, actor: AuditActor, now: Timestamp) -> DomainResult<()> {
        let user = self.users.get_mut(user_id).ok_or_else(|| DomainError::not_found("user", user_id.to_string()))?;
        let old = user.status;
        user.set_status(status, now);
        self.audit.append(now, actor, AuditAction::UserStatusChanged, AuditOutcome::Success, user_id, format!("{old} -> {status}"));
        Ok(())
    }

    // -- Tokens --

    pub fn create_api_token(
        &mut self,
        seed: &[u8],
        counter: u64,
        id: TokenId,
        user_id: &str,
        name: &str,
        scopes: Vec<TokenScope>,
        now: Timestamp,
        expires_at: Option<Timestamp>,
    ) -> DomainResult<GeneratedToken> {
        if !self.users.contains_key(user_id) {
            return Err(DomainError::not_found("user", user_id.to_string()));
        }
        if self.tokens.contains_key(id.as_str()) {
            return Err(DomainError::Conflict(format!("token {} already exists", id.as_str())));
        }
        let gen = generate_token(seed, counter, id.clone(), UserId::new(user_id), name, scopes.clone(), now, expires_at)?;
        let hash = gen.record.token_hash;
        if self.token_hash_index.contains_key(&hash) {
            return Err(DomainError::Conflict("token hash collision".to_string()));
        }
        self.token_hash_index.insert(hash, id.as_str().to_string());
        self.tokens.insert(id.as_str().to_string(), gen.record.clone());
        self.audit.append(now, AuditActor::User(user_id.to_string()), AuditAction::TokenCreated, AuditOutcome::Success, id.as_str(), format!("name={name} scopes={}", scopes.len()));
        Ok(gen)
    }

    pub fn authenticate_token(&mut self, raw: &str, now: Timestamp) -> DomainResult<&ApiToken> {
        let hash = hash_raw_token(raw);
        let token_id = match self.token_hash_index.get(&hash) {
            Some(id) => id.clone(),
            None => {
                self.audit.append(now, AuditActor::Anonymous, AuditAction::TokenUsed, AuditOutcome::Failure, "unknown", "token not found");
                return Err(DomainError::not_found("token", "hash"));
            }
        };
        let (valid, user_id, revoked, expired) = {
            let t = self.tokens.get(&token_id).expect("index consistent");
            (t.is_valid(now), t.user_id.as_str().to_string(), t.revoked_at.is_some(), t.expires_at.map(|e| now >= e).unwrap_or(false))
        };
        if !valid {
            let reason = if revoked { "revoked" } else if expired { "expired" } else { "invalid" };
            self.audit.append(now, AuditActor::Token(token_id.clone()), AuditAction::TokenUsed, AuditOutcome::Denied, &token_id, reason);
            return Err(DomainError::Conflict(format!("token {token_id} is not valid")));
        }
        let owner_active = self.users.get(&user_id).map(|u| u.status.can_authenticate()).unwrap_or(false);
        if !owner_active {
            self.audit.append(now, AuditActor::Token(token_id.clone()), AuditAction::TokenUsed, AuditOutcome::Denied, &token_id, "owner not active");
            return Err(DomainError::Conflict(format!("token owner {user_id} is not active")));
        }
        let t = self.tokens.get_mut(&token_id).expect("exists");
        t.touch(now);
        self.audit.append(now, AuditActor::Token(token_id.clone()), AuditAction::TokenUsed, AuditOutcome::Success, &token_id, format!("user={user_id}"));
        Ok(self.tokens.get(&token_id).expect("exists"))
    }

    pub fn revoke_token(&mut self, token_id: &str, actor: AuditActor, now: Timestamp) -> DomainResult<()> {
        let t = self.tokens.get_mut(token_id).ok_or_else(|| DomainError::not_found("token", token_id.to_string()))?;
        t.revoke(now);
        self.audit.append(now, actor, AuditAction::TokenRevoked, AuditOutcome::Success, token_id, "revoked");
        Ok(())
    }

    pub fn get_token(&self, token_id: &str) -> Option<&ApiToken> {
        self.tokens.get(token_id)
    }

    pub fn tokens_for_user(&self, user_id: &str) -> Vec<&ApiToken> {
        let mut v: Vec<&ApiToken> = self.tokens.values().filter(|t| t.user_id.as_str() == user_id).collect();
        v.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        v
    }

    // -- Sessions --

    pub fn create_session(&mut self, seed: &[u8], counter: u64, user_id: &str, now: Timestamp, policy: SessionPolicy, metadata: &str) -> DomainResult<Session> {
        if !self.users.contains_key(user_id) {
            return Err(DomainError::not_found("user", user_id.to_string()));
        }
        let session = sessions::create_session(seed, counter, UserId::new(user_id), now, policy, metadata)?;
        self.sessions.insert(session.clone());
        self.audit.append(now, AuditActor::User(user_id.to_string()), AuditAction::SessionCreated, AuditOutcome::Success, session.id.as_str(), format!("user={user_id}"));
        Ok(session)
    }

    pub fn get_session(&self, id: &str) -> Option<&Session> {
        self.sessions.get(&SessionId::new(id))
    }

    pub fn validate_session(&self, id: &str, now: Timestamp) -> DomainResult<&Session> {
        let s = self.sessions.get(&SessionId::new(id)).ok_or_else(|| DomainError::not_found("session", id.to_string()))?;
        if s.is_active(now) { Ok(s) } else { Err(DomainError::Conflict(format!("session {id} is {}", s.status_at(now)))) }
    }

    pub fn refresh_session(&mut self, id: &str, now: Timestamp, policy: SessionPolicy) -> DomainResult<()> {
        let sid = SessionId::new(id);
        let s = self.sessions.get_mut(&sid).ok_or_else(|| DomainError::not_found("session", id.to_string()))?;
        sessions::refresh_session(s, now, policy)?;
        self.audit.append(now, AuditActor::User(s.user_id.as_str().to_string()), AuditAction::SessionRefreshed, AuditOutcome::Success, id, "refreshed");
        Ok(())
    }

    pub fn revoke_session(&mut self, id: &str, actor: AuditActor, now: Timestamp) -> DomainResult<()> {
        let sid = SessionId::new(id);
        let s = self.sessions.get_mut(&sid).ok_or_else(|| DomainError::not_found("session", id.to_string()))?;
        sessions::revoke_session(s, now);
        self.audit.append(now, actor, AuditAction::SessionRevoked, AuditOutcome::Success, id, "revoked");
        Ok(())
    }

    pub fn revoke_all_user_sessions(&mut self, user_id: &str, actor: AuditActor, now: Timestamp) -> usize {
        let count = self.sessions.revoke_all_for_user(user_id, now);
        if count > 0 {
            self.audit.append(now, actor, AuditAction::SessionRevoked, AuditOutcome::Success, user_id, format!("revoked_all count={count}"));
        }
        count
    }

    pub fn active_sessions_for_user(&self, user_id: &str, now: Timestamp) -> Vec<&Session> {
        self.sessions.active_sessions_for_user(user_id, now)
    }

    // -- RBAC --

    pub fn upsert_role(&mut self, role: Role, actor: AuditActor, now: Timestamp) {
        let name = role.name.clone();
        let existed = self.rbac.get_role(&name).is_some();
        self.rbac.upsert_role(role);
        self.audit.append(now, actor, if existed { AuditAction::RoleUpdated } else { AuditAction::RoleCreated }, AuditOutcome::Success, &name, if existed { "updated" } else { "created" });
    }

    pub fn remove_role(&mut self, name: &str, actor: AuditActor, now: Timestamp) -> bool {
        let removed = self.rbac.remove_role(name);
        if removed {
            self.audit.append(now, actor, AuditAction::RoleDeleted, AuditOutcome::Success, name, "deleted");
        }
        removed
    }

    pub fn get_role(&self, name: &str) -> Option<&Role> { self.rbac.get_role(name) }
    pub fn role_names(&self) -> Vec<String> { self.rbac.role_names() }
    pub fn effective_permissions(&self, role_name: &str) -> DomainResult<Vec<Permission>> { self.rbac.effective_permissions(role_name) }

    pub fn check_permission(&mut self, granted_roles: &[String], denied_permissions: &[Permission], target: &str, actor: AuditActor, now: Timestamp) -> DomainResult<PermissionDecision> {
        let decision = check_permit(&self.rbac, granted_roles, denied_permissions, target)?;
        let action = if decision.allowed { AuditAction::PermissionGranted } else { AuditAction::PermissionDenied };
        let outcome = if decision.allowed { AuditOutcome::Success } else { AuditOutcome::Denied };
        self.audit.append(now, actor, action, outcome, target, format!("matched={:?} role={:?}", decision.matched_permission, decision.matched_role));
        Ok(decision)
    }

    // -- Rate limiting --

    pub fn register_token_bucket(&mut self, name: impl Into<String>, limiter: TokenBucketLimiter) {
        self.token_buckets.insert(name.into(), limiter);
    }

    pub fn register_fixed_window(&mut self, name: impl Into<String>, limiter: FixedWindowLimiter) {
        self.fixed_windows.insert(name.into(), limiter);
    }

    pub fn check_token_bucket(&mut self, limiter_name: &str, key: &RateLimitKey, now: Timestamp) -> DomainResult<RateLimitDecision> {
        let lim = self.token_buckets.get_mut(limiter_name).ok_or_else(|| DomainError::not_found("rate_limiter", limiter_name.to_string()))?;
        let decision = lim.check(key, now);
        if !decision.allowed {
            self.audit.append(now, AuditActor::System, AuditAction::RateLimitExceeded, AuditOutcome::Denied, key.as_str(), format!("limiter={limiter_name} retry_after_ms={}", decision.retry_after_ms));
        }
        Ok(decision)
    }

    pub fn check_fixed_window(&mut self, limiter_name: &str, key: &RateLimitKey, now: Timestamp) -> DomainResult<RateLimitDecision> {
        let lim = self.fixed_windows.get_mut(limiter_name).ok_or_else(|| DomainError::not_found("rate_limiter", limiter_name.to_string()))?;
        let decision = lim.check(key, now);
        if !decision.allowed {
            self.audit.append(now, AuditActor::System, AuditAction::RateLimitExceeded, AuditOutcome::Denied, key.as_str(), format!("limiter={limiter_name} retry_after_ms={}", decision.retry_after_ms));
        }
        Ok(decision)
    }

    // -- Audit --

    pub fn audit_log(&self) -> &AuditLog { &self.audit }
    pub fn audit_log_mut(&mut self) -> &mut AuditLog { &mut self.audit }

    pub fn query_audit(&self, filter: &AuditFilter, page: PageRequest) -> Page<crate::audit::AuditEntry> {
        self.audit.query_page(filter, page)
    }

    pub fn record_audit(&mut self, timestamp: Timestamp, actor: AuditActor, action: AuditAction, outcome: AuditOutcome, target: impl Into<String>, detail: impl Into<String>) -> u64 {
        self.audit.append(timestamp, actor, action, outcome, target, detail)
    }
}
