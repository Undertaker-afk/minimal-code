# Worker w7 — crate `depot-auth`

Your crate: `target/crates/depot-auth/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Identity & access. Modules: users (User, email normalization/validation, status), a hand-written SHA-256 and HMAC-SHA256 implementation (with the standard NIST test vectors in tests), password hashing via iterated salted HMAC (PBKDF2-HMAC-SHA256 with configurable iterations; constant-time compare), API tokens (generate from a caller-supplied seed/counter deterministically, store only hashes, prefix display, scopes, expiry), roles & permissions (RBAC with role inheritance and wildcard permissions like 'orders:*', permission check with deny-overrides), sessions (create/refresh/revoke with Clock-driven expiry and sliding window), rate limiting (token bucket and fixed window per key, driven by Clock), audit log (who did what, filter/paging), and an AuthService facade.

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
