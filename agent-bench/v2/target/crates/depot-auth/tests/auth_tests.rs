use depot_auth::{
    check_permit, constant_time_eq, generate_token, hash_password, hex_decode, hex_encode,
    hmac_sha256, pbkdf2_hmac_sha256, verify_password, verify_token_hash, Pbkdf2Params,
    Permission, PermissionDecision, Rbac, Role, SessionPolicy, SessionStore, TokenId, TokenScope,
    User, UserId, UserStatus,
};
use depot_auth::sessions::{self, create_session, derive_session_id, refresh_session, revoke_session, SessionStatus};
use depot_auth::rate_limiting::{FixedWindowLimiter, RateLimitKey, TokenBucketLimiter};
use depot_core::{Id, Timestamp};

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_millis(ms)
}

// ---------------------------------------------------------------------------
// Hashing (NIST / RFC 4231 vectors)
// ---------------------------------------------------------------------------

#[test]
fn sha256_nist_empty() {
    let hash = depot_auth::sha256(b"");
    assert_eq!(
        hex_encode(&hash),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn sha256_nist_abc() {
    let hash = depot_auth::sha256(b"abc");
    assert_eq!(
        hex_encode(&hash),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn hmac_sha256_rfc4231_case1() {
    // RFC 4231 Test Case 1: key = 0x0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b, data = "Hi There"
    let key = hex_decode("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b").unwrap();
    let data = b"Hi There";
    let mac = depot_auth::hmac_sha256(&key, data);
    assert_eq!(
        hex_encode(&mac),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
}

#[test]
fn hmac_sha256_rfc4231_case2() {
    // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
    let key = b"Jefe";
    let data = b"what do ya want for nothing?";
    let mac = depot_auth::hmac_sha256(key, data);
    assert_eq!(
        hex_encode(&mac),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

// ---------------------------------------------------------------------------
// Password / PBKDF2 / constant-time
// ---------------------------------------------------------------------------

#[test]
fn pbkdf2_default_params() {
    let _params = Pbkdf2Params::default();
    assert_eq!(Pbkdf2Params::default().iterations, 10_000);
    assert_eq!(Pbkdf2Params::default().dk_len, 32);
}

#[test]
fn password_hash_and_verify_roundtrip() {
    let params = Pbkdf2Params { iterations: 1000, dk_len: 32 };
    let stored = hash_password("correct horse battery staple", b"saltsalt", params);
    assert!(verify_password("correct horse battery staple", &stored).unwrap());
    assert!(!verify_password("wrong password", &stored).unwrap());
}

#[test]
fn password_verify_rejects_malformed() {
    assert!(verify_password("pw", "not-a-hash").is_err());
    assert!(verify_password("pw", "pbkdf2$0$aa$bb").is_err());
}

#[test]
fn constant_time_eq_basics() {
    assert!(constant_time_eq(b"abc", b"abc"));
    assert!(!constant_time_eq(b"abc", b"abd"));
    assert!(!constant_time_eq(b"abc", b"ab"));
}

// ---------------------------------------------------------------------------
// Tokens (deterministic, hash-only storage, prefix, expiry)
// ---------------------------------------------------------------------------

#[test]
fn token_deterministic_same_seed_counter() {
    let seed = b"deterministic-seed";
    let scopes = vec![TokenScope::new("orders:read").unwrap()];
    let a = generate_token(seed, 1, TokenId::new("T-1"), Id::new("U-1"), "ci", scopes.clone(), ts(1000), None).unwrap();
    let b = generate_token(seed, 1, TokenId::new("T-1"), Id::new("U-1"), "ci", scopes, ts(1000), None).unwrap();
    assert_eq!(a.raw_token, b.raw_token);
    assert_eq!(a.record.token_hash, b.record.token_hash);
    assert_eq!(a.record.prefix, b.record.prefix);
}

#[test]
fn token_different_counter_different_token() {
    let seed = b"deterministic-seed";
    let a = generate_token(seed, 1, TokenId::new("T-1"), Id::new("U-1"), "ci", vec![], ts(1000), None).unwrap();
    let b = generate_token(seed, 2, TokenId::new("T-2"), Id::new("U-1"), "ci", vec![], ts(1000), None).unwrap();
    assert_ne!(a.raw_token, b.raw_token);
    assert_ne!(a.record.token_hash, b.record.token_hash);
}

#[test]
fn token_hash_only_verify() {
    let g = generate_token(b"seed", 7, TokenId::new("T-1"), Id::new("U-1"), "t", vec![], ts(0), None).unwrap();
    assert!(verify_token_hash(&g.raw_token, &g.record.token_hash));
    assert!(!verify_token_hash("dpt_00000000_deadbeef", &g.record.token_hash));
}

#[test]
fn token_prefix_and_format() {
    let g = generate_token(b"seed", 1, TokenId::new("T-1"), Id::new("U-1"), "t", vec![], ts(0), None).unwrap();
    assert!(g.raw_token.starts_with("dpt_"));
    assert!(g.record.prefix.starts_with("dpt_"));
    assert_eq!(g.record.prefix.len(), 12);
}

#[test]
fn token_expiry_and_revocation() {
    let mut g = generate_token(b"s", 1, TokenId::new("T-1"), Id::new("U-1"), "t", vec![], ts(100), Some(ts(200))).unwrap();
    assert!(g.record.is_valid(ts(150)));
    assert!(!g.record.is_valid(ts(200)));
    assert!(!g.record.is_valid(ts(250)));
    let mut g2 = generate_token(b"s", 2, TokenId::new("T-2"), Id::new("U-1"), "t", vec![], ts(100), None).unwrap();
    assert!(g2.record.is_valid(ts(9999)));
    g2.record.revoke(ts(500));
    assert!(!g2.record.is_valid(ts(500)));
}

// ---------------------------------------------------------------------------
// Sessions (sliding window, expiry, revocation)
// ---------------------------------------------------------------------------

#[test]
fn session_create_and_status() {
    let policy = SessionPolicy { idle_ttl_ms: 1000, absolute_ttl_ms: 5000, refresh_window_ms: 500 };
    let s = create_session(b"seed", 1, Id::new("U-1"), ts(100), policy, "m").unwrap();
    assert_eq!(s.status_at(ts(100)), SessionStatus::Active);
    assert_eq!(s.status_at(ts(1100)), SessionStatus::Expired);
}

#[test]
fn session_sliding_window_refresh() {
    let policy = SessionPolicy { idle_ttl_ms: 1000, absolute_ttl_ms: 5000, refresh_window_ms: 500 };
    let mut s = create_session(b"seed", 1, Id::new("U-1"), ts(0), policy, "").unwrap();
    refresh_session(&mut s, ts(400), policy).unwrap();
    assert_eq!(s.expires_at, ts(1000));
    refresh_session(&mut s, ts(600), policy).unwrap();
    assert_eq!(s.expires_at, ts(1600));
    assert!(s.is_active(ts(1500)));
}

#[test]
fn session_absolute_cap() {
    let policy = SessionPolicy { idle_ttl_ms: 1000, absolute_ttl_ms: 1500, refresh_window_ms: 1000 };
    let mut s = create_session(b"seed", 1, Id::new("U-1"), ts(0), policy, "").unwrap();
    refresh_session(&mut s, ts(800), policy).unwrap();
    assert_eq!(s.expires_at, ts(1500));
    assert!(!s.is_active(ts(1500)));
}

#[test]
fn session_revoke_idempotent() {
    let policy = SessionPolicy::default();
    let mut s = create_session(b"seed", 1, Id::new("U-1"), ts(0), policy, "").unwrap();
    revoke_session(&mut s, ts(10));
    revoke_session(&mut s, ts(20));
    assert_eq!(s.revoked_at, Some(ts(10)));
    assert_eq!(s.status_at(ts(15)), SessionStatus::Revoked);
}

#[test]
fn session_store_ops() {
    let policy = SessionPolicy { idle_ttl_ms: 1000, absolute_ttl_ms: 5000, refresh_window_ms: 0 };
    let mut store = SessionStore::new();
    let s1 = create_session(b"seed", 1, Id::new("U-1"), ts(0), policy, "").unwrap();
    let s2 = create_session(b"seed", 2, Id::new("U-1"), ts(10), policy, "").unwrap();
    let s3 = create_session(b"seed", 3, Id::new("U-2"), ts(20), policy, "").unwrap();
    store.insert(s1.clone());
    store.insert(s2.clone());
    store.insert(s3.clone());
    assert_eq!(store.len(), 3);
    assert_eq!(store.sessions_for_user("U-1").len(), 2);
    assert_eq!(store.active_sessions_for_user("U-1", ts(500)).len(), 2);
    let revoked = store.revoke_all_for_user("U-1", ts(600));
    assert_eq!(revoked, 2);
    assert_eq!(store.active_sessions_for_user("U-1", ts(700)).len(), 0);
    assert_eq!(store.active_sessions_for_user("U-2", ts(700)).len(), 1);
}

// ---------------------------------------------------------------------------
// RBAC (wildcards, inheritance, deny-overrides)
// ---------------------------------------------------------------------------

#[test]
fn rbac_exact_and_wildcard() {
    let mut rbac = Rbac::new();
    let mut role = Role::new("reader").unwrap();
    role.add_permission(Permission::new("orders:read").unwrap());
    role.add_permission(Permission::new("inventory:*").unwrap());
    rbac.upsert_role(role);
    assert!(rbac.role_grants("reader", "orders:read").unwrap());
    assert!(!rbac.role_grants("reader", "orders:write").unwrap());
    assert!(rbac.role_grants("reader", "inventory:read").unwrap());
    assert!(rbac.role_grants("reader", "inventory:adjust:warehouse-1").unwrap());
}

#[test]
fn rbac_star_everything() {
    let mut rbac = Rbac::new();
    let mut role = Role::new("super").unwrap();
    role.add_permission(Permission::new("*").unwrap());
    rbac.upsert_role(role);
    assert!(rbac.role_grants("super", "anything:at:all").unwrap());
}

#[test]
fn rbac_inheritance() {
    let mut rbac = Rbac::new();
    let mut base = Role::new("base").unwrap();
    base.add_permission(Permission::new("audit:read").unwrap());
    rbac.upsert_role(base);

    let mut admin = Role::new("admin").unwrap();
    admin.add_permission(Permission::new("orders:*").unwrap());
    admin.add_parent("base").unwrap();
    rbac.upsert_role(admin);

    assert!(rbac.role_grants("admin", "orders:read").unwrap());
    assert!(rbac.role_grants("admin", "audit:read").unwrap());
    assert!(!rbac.role_grants("admin", "users:delete").unwrap());
}

#[test]
fn rbac_cycle_detected() {
    let mut rbac = Rbac::new();
    let mut a = Role::new("a").unwrap();
    a.add_parent("b").unwrap();
    let mut b = Role::new("b").unwrap();
    b.add_parent("a").unwrap();
    rbac.upsert_role(a);
    rbac.upsert_role(b);
    let err = rbac.role_grants("a", "x").unwrap_err();
    let msg = format!("{err}");
    assert!(msg.contains("cycle") || msg.contains("Conflict") || msg.contains("conflict"));
}

#[test]
fn rbac_deny_overrides() {
    let mut rbac = Rbac::new();
    let mut r = Role::new("ops").unwrap();
    r.add_permission(Permission::new("orders:*").unwrap());
    rbac.upsert_role(r);
    let roles = vec!["ops".to_string()];
    let denies = vec![Permission::new("orders:delete").unwrap()];
    let d = check_permit(&rbac, &roles, &denies, "orders:delete").unwrap();
    assert!(!d.allowed);
    assert_eq!(d.matched_permission.as_deref(), Some("orders:delete"));
    let d2 = check_permit(&rbac, &roles, &denies, "orders:read").unwrap();
    assert!(d2.allowed);
    assert_eq!(d2.matched_role.as_deref(), Some("ops"));
}

// ---------------------------------------------------------------------------
// Rate limiting (token bucket, fixed window)
// ---------------------------------------------------------------------------

#[test]
fn token_bucket_basic() {
    let mut lim = TokenBucketLimiter::new(2, 1).unwrap();
    let k = RateLimitKey::new("u1").unwrap();
    assert!(lim.check(&k, ts(0)).allowed);
    assert!(lim.check(&k, ts(0)).allowed);
    let d = lim.check(&k, ts(0));
    assert!(!d.allowed);
    assert!(d.retry_after_ms > 0);
    assert!(lim.check(&k, ts(1000)).allowed);
}

#[test]
fn fixed_window_basic() {
    let mut lim = FixedWindowLimiter::new(2, 1000).unwrap();
    let k = RateLimitKey::new("ip").unwrap();
    assert!(lim.check(&k, ts(0)).allowed);
    assert!(lim.check(&k, ts(10)).allowed);
    let d = lim.check(&k, ts(20));
    assert!(!d.allowed);
    assert!(d.retry_after_ms <= 1000);
    assert!(lim.check(&k, ts(1000)).allowed);
}

#[test]
fn fixed_window_remaining_and_reset() {
    let mut lim = FixedWindowLimiter::new(3, 1000).unwrap();
    let k = RateLimitKey::new("k").unwrap();
    assert_eq!(lim.remaining(&k, ts(0)), 3);
    lim.check(&k, ts(0));
    assert_eq!(lim.remaining(&k, ts(0)), 2);
    lim.reset(&k);
    assert_eq!(lim.remaining(&k, ts(0)), 3);
}

// ---------------------------------------------------------------------------
// Users (email normalization/validation)
// ---------------------------------------------------------------------------

#[test]
fn email_normalization_and_validation() {
    assert_eq!(depot_auth::normalize_email("  Alice@Example.COM  "), "alice@example.com");
    assert!(depot_auth::validate_email("alice@example.com").is_ok());
    assert!(depot_auth::validate_email("bad@localhost").is_err());
    assert!(depot_auth::validate_email("no-at-sign").is_err());
}

#[test]
fn user_status_controls_auth() {
    let mut u = User::new(UserId::new("U-1"), "a@b.co", "A", "hash", ts(0)).unwrap();
    assert!(u.can_authenticate());
    u.set_status(UserStatus::Disabled, ts(1));
    assert!(!u.can_authenticate());
    u.set_status(UserStatus::Locked, ts(2));
    assert!(!u.can_authenticate());
    u.set_status(UserStatus::Active, ts(3));
    assert!(u.can_authenticate());
}
