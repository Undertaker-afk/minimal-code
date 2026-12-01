//! # depot-auth
//!
//! Identity and access control for the depot warehouse & fulfillment service.
//!
//! ## Modules
//!
//! - [`users`] — `User` model, email normalization/validation, account status lifecycle.
//! - [`hashing`] — Hand-written SHA-256 and HMAC-SHA256 implementations.
//! - [`password`] — Password hashing via PBKDF2-HMAC-SHA256 with configurable iterations,
//!   constant-time verification, and hex-encoded storage format.
//! - [`tokens`] — API tokens generated deterministically from a caller-supplied seed/counter,
//!   stored only as SHA-256 hashes, with prefix display, scopes, and expiry.
//! - [`rbac`] — Role-based access control with role inheritance and wildcard permissions
//!   (e.g. `orders:*`), permission checks with deny-overrides.
//! - [`sessions`] — Session create/refresh/revoke with Clock-driven expiry and sliding window.
//! - [`rate_limiting`] — Token bucket and fixed window rate limiters per key, driven by Clock.
//! - [`audit`] — Audit log (who did what), filtering, and paging.
//! - [`service`] — `AuthService`: cohesive facade wiring users, tokens, sessions, RBAC,
//!   rate limiting, and audit.
//!
//! ## Re-exports
//!
//! - `depot_core` primitives: `Timestamp`, `Clock`, `Money`, `Currency`, `Id`, `Page`, `PageRequest`.
//! - `AuthService`: top-level authentication/authorization service.
//! - `User`, `UserId`, `UserStatus`: user model types.
//! - `Email`: normalized/validated email type.
//! - `TokenId`, `TokenScope`, `ApiToken`, `GeneratedToken`: token types.
//! - `Permission`, `PermissionDecision`, `Rbac`, `Role`: RBAC types.
//! - `RateLimitKey`, `RateLimitDecision`, `TokenBucketLimiter`, `FixedWindowLimiter`: rate-limit types.
//! - `SessionId`, `Session`, `SessionPolicy`, `SessionStore`: session types.
//! - `AuditEntry`, `AuditFilter`, `AuditLog`, `AuditAction`, `AuditOutcome`: audit types.

pub mod audit;
pub mod hashing;
pub mod password;
pub mod rate_limiting;
pub mod rbac;
pub mod service;
pub mod sessions;
pub mod tokens;
pub mod users;

pub use audit::{AuditAction, AuditEntry, AuditFilter, AuditLog};
pub use hashing::{hmac_sha256, sha256};
pub use password::{
    constant_time_eq, hash_password, hex_decode, hex_encode, pbkdf2_hmac_sha256, verify_password, Pbkdf2Params,
};
pub use rate_limiting::{FixedWindowLimiter, RateLimitDecision, RateLimitKey, TokenBucketLimiter};
pub use rbac::{check_permit, Permission, PermissionDecision, Rbac, Role, Wildcard};
pub use service::AuthService;
pub use sessions::{Session, SessionId, SessionPolicy, SessionStore};
pub use tokens::{
    generate_raw_token, generate_token, hash_raw_token, verify_token_hash, ApiToken,
    GeneratedToken, TokenId, TokenScope,
};
pub use users::{normalize_email, validate_display_name, validate_email, User, UserId, UserStatus};
