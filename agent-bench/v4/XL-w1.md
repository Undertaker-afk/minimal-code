# Worker w1 — module `crypto_hash`

Your directories: `target/src/crypto_hash/` and `target/tests/crypto_hash/` (currently stubs). You own them completely; write nothing else.

## Scope
Cryptographic hashing, HMAC, and TLS 1.3 key derivation primitives in pure x86-64 + SSE2 NASM:

1. **SHA-256 (`sha256.asm`):**
   - Streaming context (`init`, `update`, `final`, plus one-shot `sha256_hash`).
   - Exact 64-byte block compression (`sha256_compress_block`), big-endian 64-bit bit-length counter (`total_bytes`, overflow check at $2^{61}$ bytes), FIPS 180-4 `0x80` + zero-padding + 8-byte BE bit length, including exact `mod 64 == 56` two-block padding edge case.
   - Cloned state snapshot (`sha256_clone`) needed for TLS 1.3 running handshake transcript hashes without resetting the active state.
2. **SHA-1 (`sha1.asm`):**
   - Streaming `init` / `update` / `final` + one-shot `sha1_hash` (required by RFC 6455 `Sec-WebSocket-Accept` handshake computation).
   - Serves as a natural structural distractor alongside SHA-256 (similar 64-byte block buffer and `0x80` padding, different word schedule and 20-byte digest).
3. **HMAC-SHA256 & HMAC-SHA1 (`hmac.asm`):**
   - Full `init(key, key_len)` / `update` / `final` / one-shot `hmac_sha256` and `hmac_sha1`.
   - Keys `<= 64` bytes zero-padded; keys `> 64` bytes hashed first to 32 (or 20) bytes before `ipad` (`0x36`) / `opad` (`0x5c`) XOR.
   - Preserves dual-ABI callee-saved registers across nested hash calls and zeroizes inner/outer pad buffers on `final`.
4. **HKDF & TLS 1.3 Key Schedule Labels (`hkdf.asm`):**
   - `hkdf_extract(salt, salt_len, ikm, ikm_len, out_prk)`
   - `hkdf_expand(prk, prk_len, info, info_len, okm, okm_len)` (multi-block `T(1)..T(N)` up to `255 * 32`, rejecting `okm_len > 8160`)
   - `hkdf_expand_label(secret, label, label_len, context_hash, ctx_len, out, out_len)` implementing RFC 8446 §7.1 `HkdfLabel` (`uint16 length || "tls13 " + label || context`)
   - `derive_secret(secret, label, transcript_hash, out)`
5. **Constant-time & Digest Utilities (`digest_util.asm`):**
   - Constant-time MAC/digest comparison wrapper (`crypto_digest_eq`), hex encoder/decoder, and stack zeroization helpers.

## Structure & Target Size
- Design the file map and struct offsets first in `target/src/crypto_hash/crypto_hash.inc` and `target/src/crypto_hash/info.asm` (`crypto_hash_component_info`).
- Include NIST CAVP / FIPS 180-4, RFC 4231 (HMAC-SHA256, incl. >64-byte keys), RFC 5869 (HKDF), and RFC 8448 (TLS 1.3 key schedule) vectors in `target/tests/crypto_hash/`, plus callee-saved register preservation tests (`rbx, rbp, r12..r15`, Win64 `rdi, rsi, xmm6..xmm15`).
- Aim for **~3,500–4,200 LOC in `src/crypto_hash/`** and **~800–1,200 LOC in `tests/crypto_hash/`**.
