# Worker w3 — module `crypto_aead`

Your directories: `target/src/crypto_aead/` and `target/tests/crypto_aead/` (currently stubs). You own them completely; write nothing else.

## Scope
Authenticated Encryption with Associated Data (AEAD) cipher suites for TLS 1.3 (`ChaCha20-Poly1305` and `AES-128-GCM`) in baseline x86-64 + SSE2 NASM (no AES-NI / AVX2 instructions):

1. **ChaCha20 Stream Cipher (`chacha20.asm`):**
   - Quarter-round (`ARX`: `add`, `xor`, `rol`), 20-round block function (`"expand 32-byte k"`), both scalar x86-64 and SSE2 `paddd`/`pxor`/`pslld`/`psrld` 4-lane helpers.
   - 32-bit block counter + 96-bit nonce (`chacha20_block`, `chacha20_xor_stream`) with counter overflow check ($2^{32}$ blocks) and unaligned tail XOR handling.
2. **Poly1305 One-Time Authenticator (`poly1305.asm`):**
   - Streaming `init(otk32)` / `update(data, len)` / `final(tag16)` + RFC 8439 §2.8 AEAD padding helper (`pad16` for AAD and ciphertext + 64-bit LE lengths).
   - 130-bit arithmetic modulo $2^{130} - 5$ (radix-$2^{26}$ or radix-$2^{44}$ / 3×64-bit limbs with `mul`/`adc`), clamping `r`, and **branchless constant-time final reduction** (`h - (2^130 - 5)` conditional select, handling values in `[2^130 - 5, 2^130 - 1]`).
   - `chacha20_poly1305_seal` and `chacha20_poly1305_open` (zeroizing plaintext on tag mismatch before returning `AEGIS_ERR_BAD_MAC`).
3. **Software AES-128 (`aes128.asm`):**
   - Standard S-box / Rcon key expansion (`aes128_expand_key`, 11 round keys = 176 bytes), `SubBytes`, `ShiftRows`, `MixColumns`, `AddRoundKey` (T-tables or bit-sliced / byte-oriented x86-64 implementation with constant-time option).
   - `aes128_encrypt_block` and `aes128_ctr_xor` (big-endian 32-bit `inc32` on the rightmost 4 bytes of the 16-byte counter block).
4. **GHASH & AES-128-GCM (`aes128_gcm.asm`):**
   - Multiplication in $GF(2^{128})$ modulo $x^{128} + x^7 + x^2 + x + 1$ (MSB-first bit/4-bit table reflection carefully matching NIST SP 800-38D).
   - Full `J0` computation: fast path for 12-byte (96-bit) IV (`IV || 0x00000001`), AND general `GHASH_H(IV || pad || [len_bits]_64)` path for any `iv_len != 12`!
   - `aes128_gcm_seal` and `aes128_gcm_open` (supporting arbitrary AAD and unaligned partial-block tails, constant-time tag verification, plaintext zeroize on failure).
5. **Unified AEAD Dispatch (`aead_dispatch.asm`):**
   - Cipher-agnostic `aead_seal(key_ctx, nonce, aad, pt, ct_out, tag_out)` and `aead_open(...)` dispatching on `aegis_cipher_id` (`CHACHA20_POLY1305` vs `AES_128_GCM`).

## Structure & Target Size
- Document struct layouts (`chacha_ctx`, `poly_ctx`, `aes_gcm_ctx`) in `target/src/crypto_aead/crypto_aead.inc` and `info.asm`.
- Include RFC 8439 (ChaCha20, Poly1305, AEAD), NIST SP 800-38D (AES-128-GCM with 12-byte IV, 8-byte IV, 16-byte IV, empty AAD/PT, corrupted tag), and register-preservation tests in `target/tests/crypto_aead/`.
- Aim for **~3,800–4,500 LOC in `src/crypto_aead/`** and **~800–1,200 LOC in `tests/crypto_aead/`**.
