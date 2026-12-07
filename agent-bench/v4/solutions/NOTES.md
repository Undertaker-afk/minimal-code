# agent-bench v4 — Planned Solutions, Assembly Bug Mechanisms & Hidden Checks

> **Status: Design plan (pre-implementation).** Mirrors `v3/solutions/NOTES.md` so each planted bug, distractor, and hidden test is specified before assembly generation begins.

## Task 01 — `crypto_hash` (HMAC >64B keys & SHA-256 56-byte boundary)
- **Target files:** `src/crypto_hash/hmac.asm`, `src/crypto_hash/sha256.asm`
- **Planted bugs:**
  1. `hmac_sha256_init`: when `key_len > 64`, hashes the key using `sha256_hash` into a temporary buffer, then reads `key_len` instead of `32` (or forgets to save/restore callee-saved `r12`/`rbx` across the nested call).
  2. `sha256_final`: when `rem >= 56` (`56..63`), appends `0x80`, pads to 64, compresses block 1, then forgets to zero `buf[0..56]` before writing the 8-byte BE bit length in block 2 (or skips block 1 compression).
- **Distractors:** `sha1.asm` (correct 56-byte two-block padding & HMAC-SHA1), `crypto_kex/sha512.asm` (correct 112-byte two-block padding).
- **Hidden checks (`checks/01/`):** RFC 4231 Test Case 6 & 7 (131-byte keys), exact 56-byte & 120-byte SHA-256 NIST vectors, plus callee-saved register canary check around `hmac_sha256_init`.

## Task 02 — `crypto_kex` (X25519 `fe_reduce` carry-chain & `fe_cswap`)
- **Target files:** `src/crypto_kex/fe25519.asm`
- **Planted bugs:**
  1. `fe_reduce`: uses `xor rax, rax` (which clears `CF`!) between `sbb` steps when computing $t = a - (2^{255}-19)$, breaking multi-limb borrow detection on edge values in $[2^{255}-19, 2^{255}-1]$.
  2. `fe_cswap`: builds mask with `neg eax` (32-bit zero-extended to 64-bit `0x00000000_FFFFFFFF`) instead of `neg rax` (`0xFFFFFFFF_FFFFFFFF`), leaving upper 32 bits of each 64-bit limb unswapped.
- **Distractors:** `sc25519.asm` (correct multi-limb reduction), `ed25519.asm` point conditional-move helper.
- **Hidden checks (`checks/02/`):** RFC 7748 1,000-iteration and 1,000,000-iteration (or 100-step) X25519 vectors, `u = p - 1` & `u = p` canonical reduction tests, direct `fe_cswap` 64-bit upper-half check + branchless timing-invariant memory access checks.

## Task 03 — `crypto_aead` (Poly1305 $2^{130}-5$ reduction & AES-128-GCM IV != 12)
- **Target files:** `src/crypto_aead/poly1305.asm`, `src/crypto_aead/aes128_gcm.asm`
- **Planted bugs:**
  1. `poly1305_final`: skips final constant-time conditional subtraction of $p = 2^{130}-5$ (checks `h >= 2^130` instead of `h + 5 >= 2^130`), failing when `h` lands in $[2^{130}-5, 2^{130}-1]$.
  2. `aes128_gcm_init_j0`: when `iv_len != 12`, forgets to append the 8-byte big-endian `[len(IV)*8]_64` block after zero-padding `IV` in the GHASH loop (or reads `iv_len` bytes instead of bits).
- **Distractors:** `chacha20.asm` counter increment, `aes128.asm` key schedule.
- **Hidden checks (`checks/03/`):** Crafted Poly1305 inputs hitting `h = 2^130 - 3` and `2^130 - 5`, NIST SP 800-38D GCM test cases with 8-byte, 16-byte, and 60-byte IVs.

## Task 04 — `tls_record` (Nonce `seq` endianness & `TLSInnerPlaintext` zero-padding scan)
- **Target files:** `src/tls_record/nonce_seq.asm`, `src/tls_record/inner_plaintext.asm`
- **Planted bugs:**
  1. `tls_build_nonce`: stores `seq` directly as little-endian into `nonce[4..12]` without `bswap rax` before XORing with `iv`.
  2. `tls_strip_inner_plaintext`: stops scanning backward on the *first* `0x00` or fails to check `idx == 0` before decrementing, causing either unsigned underflow on all-zero buffers or mis-handling payloads ending with `0x00`.
- **Distractors:** `record_wire.asm` 16-bit BE length parsing (which uses `xchg al, ah` / `rol ax, 8` correctly), `ws_frame/ws_wire.asm` 64-bit BE length decoder.
- **Hidden checks (`checks/04/`):** External RFC 8448 ciphertext vectors at `seq = 0, 1, 256, 0x01020304`, inner plaintext ending with `[0x00, 0x00]` + `0x17` + 10 padding zeros, and an all-zero decrypted block returning `AEGIS_ERR_PROTOCOL`.

## Task 05 — `tls_handshake` (`KeyUpdate` Win64 ABI clobber & `Finished` transcript boundary)
- **Target files:** `src/tls_handshake/hs_keysched.asm`, `src/tls_handshake/hs_auth.asm`
- **Planted bugs:**
  1. `tls_hs_handle_key_update`: clobbers Win64 non-volatile `rdi`/`rsi`/`xmm6` (or leaves `rsp` misaligned by 8 bytes before `call` to `hkdf_expand_label`), and uses the *new* secret after overwriting instead of updating the correct `rx`/`tx` direction.
  2. `tls_hs_derive_app_keys`: hashes `ClientFinished` into the running transcript *before* deriving `c_ap_traffic` / `s_ap_traffic`, or fails to re-clone transcript snapshot when `ClientHello` arrives split across two TLS records.
- **Distractors:** `hs_messages.asm` `ServerHello` transcript update, `tls_record/epoch_rekey.asm`.
- **Hidden checks (`checks/05/`):** Split `ClientHello` across 3 TLS records -> full handshake -> bidirectional `KeyUpdate (update_requested=1)` verifying both directions' keys + register-canary verification on all callee-saved GPRs and XMM6..XMM15.

## Task 06 — `http_upgrade` (Multi-token `Connection` header & OWS-trimmed `Sec-WebSocket-Key`)
- **Target files:** `src/http_upgrade/http_headers.asm`, `src/http_upgrade/base64.asm`
- **Planted bugs:**
  1. `http_has_connection_upgrade`: compares the entire `Connection` header value case-insensitively against `"upgrade"` instead of splitting on `,` and trimming OWS per token.
  2. `ws_compute_accept_key` / header extractor: leaves leading/trailing OWS (`' '`, `'\t'`) on `Sec-WebSocket-Key`, failing 24-char Base64 validation and changing the SHA-1 input.
- **Distractors:** `http_negotiate.asm` (already splits comma-separated `Sec-WebSocket-Protocol` and `Sec-WebSocket-Extensions` tokens properly!).
- **Hidden checks (`checks/06/`):** `Connection: keep-alive, Upgrade`, `Connection: Upgrade, HTTP2-Settings`, rejection of `Connection: Upgraded` / `Connection: keep-alive`, and `Sec-WebSocket-Key:   dGhlIHNhbXBsZSBub25jZQ==  \t` producing `s3pPLMBiTxaQ9kYGzzhZRbK+xOo=`.

## Task 07 — `ws_frame` (SSE2 mask tail/phase, 64-bit MSB check, interleaved control + UTF-8)
- **Target files:** `src/ws_frame/ws_mask.asm`, `src/ws_frame/ws_wire.asm`, `src/ws_frame/ws_reasm.asm`
- **Planted bugs:**
  1. `ws_xor_mask`: SSE2 16-byte loop writes past `len` on unaligned tails or drops `phase_offset` rotation on the scalar tail after bulk loop.
  2. `ws_wire_decode`: uses signed `js`/`jle` or misses `bt rdx, 63` check on 64-bit extended payload length.
  3. `ws_rx_feed`: resets `rx_state.opcode` / `utf8_state` when encountering an interleaved `Ping`/`Pong` inside a fragmented `Text` message (`FIN=0`).
- **Distractors:** `ws_wire_encode` (correct 64-bit length check), `core/mem.asm` bulk copy.
- **Hidden checks (`checks/07/`):** Guard-page/canary bytes immediately after masked buffer (`len = 1..33` at offsets `0..15`, `phase = 0..3`), `len = 0x8000000000000001` rejected with `1002`, and 3-byte UTF-8 `'€'` (`E2 82 AC`) split across two fragments with a `Ping` frame injected in between.

## Task 08 — `ws_compress` (Dynamic Huffman RLE `16/17/18` refill & `no_context_takeover`)
- **Target files:** `src/ws_compress/inflate.asm`, `src/ws_compress/pmce.asm`
- **Planted bugs:**
  1. `inflate_dynamic_tables`: when `bitstream_ensure` returns `AEGIS_ERR_AGAIN` right after reading code-length symbol `16`/`17`/`18` (before reading its 2/3/7 extra repeat bits), re-entering the state machine restarts at symbol fetch instead of resuming at the extra-bits state, or loses `prev_len`.
  2. `pmce_decompress_msg` / `pmce_compress_msg`: forgets to reset LZ77 window/dictionary when `client_no_context_takeover` / `server_no_context_takeover` is set, or fails to restore/strip `0x00 0x00 0xff 0xff` across multi-fragment compressed messages.
- **Distractors:** `inflate_fixed_tables`, `deflate.asm` sync-flush emitter.
- **Hidden checks (`checks/08/`):** Dynamic-Huffman compressed payload fed **1 byte at a time** hitting symbols `16`, `17`, and `18` across chunk boundaries, plus 3-message session testing both `no_context_takeover=1` (verifying reset) and `no_context_takeover=0` (verifying shared dictionary).

## Task 09 — `reencrypt` (In-flight outbound ring re-encryption across `KeyUpdate` & wraparound)
- **Target files:** `src/reencrypt/epoch_migrate.asm`, `src/reencrypt/transcrypt.asm`
- **Planted bugs:**
  1. `reenc_migrate_epoch`: continues incrementing the old `seq` counter instead of resetting `new_key.seq = 0` before re-sealing queued unsent frames, or re-seals frames in LIFO stack order instead of FIFO descriptor order.
  2. `reenc_rewrite_ring_slot`: assumes `ring.tail >= ring.head` (contiguous slice) when overwriting unsent slots in `aegis_ring`, corrupting memory past `ring.base + ring.cap` when the ring wraps around.
- **Distractors:** `transcrypt.asm` fresh-frame relay path (already handles ring wrap via `ringbuf_write` cleanly).
- **Hidden checks (`checks/09/`):** Pre-fill outbound ring near `cap` so queued records straddle physical wraparound, drain 1 record, trigger `KeyUpdate` + cipher switch (`ChaCha20-Poly1305` -> `AES-128-GCM`), flush remaining records, and decrypt the entire stream sequentially with a reference TLS record reader verifying `seq` continuity (`0, 1, ...` on old epoch, then `0, 1, ...` on new epoch).

## Task 10 — `server_mux` (Slow-client broadcast isolation & token-bucket 32/64-bit overflow)
- **Target files:** `src/server_mux/backpressure.asm`, `src/server_mux/room_router.asm`, `src/server_mux/ratelimit.asm`
- **Planted bugs:**
  1. `room_broadcast`: returns immediately on `AEGIS_ERR_BACKPRESSURE` from one subscriber's `ringbuf_write` instead of isolating that subscriber (`CLOSING` + `Close 1008` + unsubscribe) and continuing delivery to the remaining healthy subscribers.
  2. `ratelimit_refill`: computes `elapsed_ns * rate_per_sec` using 32-bit `imul eax, edx` (or sign-extending `movsxd`) before dividing by `1_000_000_000`, overflowing/negating on multi-second idle gaps or high byte rates.
- **Distractors:** `session_table.asm` unicast send path, `auth_acl.asm` expiry check.
- **Hidden checks (`checks/10/`):** Room with 4 subscribers where subscriber #2 has a nearly full ring buffer (`high_water` exceeded): verify subscribers #1, #3, #4 receive the full broadcast untouched while subscriber #2 receives `Close 1008` and is removed; plus 64-bit `ratelimit_consume` tests across 60-second tick jumps and 100 MiB/s rates.
