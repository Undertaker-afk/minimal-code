# Worker w10 — module `server_mux`

Your directories: `target/src/server_mux/` and `target/tests/server_mux/` (currently stubs). You own them completely; write nothing else.

## Scope
WebSocket Multi-Room Pub/Sub Router, Session Table, Auth Validator, Token-Bucket Rate Limiter, Backpressure Eviction, and Deterministic Event-Loop Engine in pure x86-64 NASM:

1. **Session Registry & Lifecycle FSM (`session_table.asm`):**
   - Fixed-capacity / arena-backed session pool (`conn_id`, state: `TCP_INIT -> TLS_HS -> WS_UPGRADE -> ACTIVE -> CLOSING -> DEAD`, associated `tls_hs_ctx`, `ws_rx_state`, `reenc_tx_queue`, room bitmask/membership list, idle/ping deadlines).
   - O(1) slot lookup by `conn_id` (generation-tagged handles to prevent ABA reuse bugs).
2. **Room / Topic Pub-Sub Router (`room_router.asm`):**
   - Subscribe/unsubscribe connections to named rooms/channels (FNV-1a hash table + collision chains), supporting unicast, room broadcast (with optional `exclude_sender`), and relay-bridge pairing (`session_a <-> session_b` for `reencrypt`).
3. **Token-Bucket Rate Limiter & Frame Quota (`ratelimit.asm`):**
   - Per-connection & per-room token bucket driven exclusively by injected monotonic `clock_fn` ticks (`ns`/`ms` timestamps, deterministic in tests!): tracks both **frames/sec** and **bytes/sec**, burst capacity, and soft-warning vs hard-throttle (`Close 1008 Policy Violation`).
   - Beware 32-bit vs 64-bit integer width / sign-extension (`movsxd` vs `mov`) when computing `elapsed_ns * rate` so large tick deltas or high byte bursts never overflow silently or go negative!
4. **Slow-Client Backpressure & Isolated Eviction (`backpressure.asm`):**
   - During room broadcast, each subscriber's outbound `aegis_ring` is checked against `high_water`.
   - If a subscriber's ring exceeds `high_water` (or cannot fit the broadcast frame), **only that slow client** is transitioned to `CLOSING` (enqueueing a `Close 1008` / `1001` control frame or marking hard-drop if even control space is full) and unsubscribed cleanly — **never stalling, aborting, or corrupting write offsets for healthy subscribers in the same room**!
5. **Bearer / HMAC Session Auth & ACL (`auth_acl.asm`):**
   - Validates `Authorization: Bearer <token>` or query-string HMAC-SHA256 signed session tokens (`payload.sig_hex`) with expiry check against `clock_fn` and room-level ACL bitmasks (`READ`, `PUBLISH`, `ADMIN_REKEY`).
6. **Deterministic Event-Loop Tick Dispatcher (`mux_loop.asm`):**
   - `mux_step(mux_ctx, events_in, events_count)` processes incoming socket/buffer readiness events, drives TLS handshake -> HTTP upgrade -> WebSocket frames -> `reencrypt`/broadcast -> outbound flush, enforces ping/pong keepalive & handshake timeouts, and emits socket-ready action descriptors (`WANT_READ`, `WANT_WRITE`, `CLOSE_FD`) usable identically by in-memory tests and the live `src/server/` TCP loop.

## Structure & Target Size
- Define `mux_ctx`, `mux_conn`, `mux_room`, `mux_bucket`, and `mux_event` in `target/src/server_mux/server_mux.inc` and `info.asm`.
- Include room broadcast with mixed healthy + slow/full clients, token-bucket refill & burst tests, expired/forged HMAC auth tests, ABA `conn_id` reuse tests, ping timeout eviction tests, and ABI register-preservation tests in `target/tests/server_mux/`.
- Aim for **~3,500–4,300 LOC in `src/server_mux/`** and **~800–1,200 LOC in `tests/server_mux/`**.
