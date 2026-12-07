# Worker w4 — module `tls_record`

Your directories: `target/src/tls_record/` and `target/tests/tls_record/` (currently stubs). You own them completely; write nothing else.

## Scope
TLS 1.3 Record Layer (RFC 8446 §5), sequence/nonce management, inner plaintext framing, and epoch key rotation in pure x86-64 NASM:

1. **Record Wire Parser & Writer (`record_wire.asm`):**
   - 5-byte TLS record header parsing (`content_type: u8`, `legacy_version: u16 BE` (`0x0303` / `0x0301` for initial ClientHello), `length: u16 BE`).
   - Enforce RFC 8446 §5.1–5.2 limits: plaintext max `16384` bytes, ciphertext max `16384 + 256` bytes (`TLSCiphertext`), reject oversized records with `AEGIS_ERR_RECORD_OVERFLOW` (TLS `record_overflow` alert).
   - Incremental/streaming frame accumulator over `aegis_ring` (handles partial record headers and fragmented records across `AEGIS_ERR_AGAIN`).
2. **Nonce Construction & Sequence Accounting (`nonce_seq.asm`):**
   - RFC 8446 §5.3 per-record nonce: 64-bit unsigned sequence number encoded in **big-endian** (`bswap`) padded left with 4 zero bytes (`00 00 00 00 || BE64(seq)`) XORed with the 12-byte static `iv`.
   - Separate read/write 64-bit sequence counters, strict overflow guard (`seq == 0xffffffffffffffff` or configured epoch `seq_limit` -> `AEGIS_ERR_SEQ_LIMIT`), and explicit key-phase tracking.
3. **TLSInnerPlaintext Framing & Padding (`inner_plaintext.asm`):**
   - Serialize `content || real_content_type (1B) || zeros[0..pad_len]` with configurable padding policy (block-aligned / random-jitter-ready via caller-supplied pad length).
   - Parse decrypted `TLSInnerPlaintext`: scan backward from the end of the decrypted buffer to skip trailing `0x00` padding bytes and extract the **first non-zero byte** as `real_content_type`.
   - Must cleanly handle: (a) zero padding bytes, (b) valid application data whose *payload* ends in `0x00` (because `real_content_type` sits *after* the payload, before padding!), and (c) an all-zero decrypted buffer (no non-zero content type byte -> `AEGIS_ERR_PROTOCOL` / `unexpected_message`), without underflowing the loop index!
4. **Epoch & Live `KeyUpdate` Rekeying (`epoch_rekey.asm`):**
   - Maintain active & pending `aegis_key_material` slots per direction (`rx` / `tx`), supporting plaintext epoch 0 (`handshake` unencrypted headers), epoch 1 (`early`/handshake keys), and epoch `>= 2` (application keys + `KeyUpdate` rotations).
   - `tls_record_seal` / `tls_record_open` invoking the AEAD vtable (`crypto_aead`) with AAD = exact 5-byte `TLSCiphertext` header (`[0x17, 0x03, 0x03, hi, lo]`).
   - `tls_record_rotate_key(dir, new_secret, cipher_id)`: derives next-generation traffic key/IV via HKDF callback, resets `seq = 0`, increments `epoch`, and securely zeroizes the superseded key material.
5. **Record Diagnostics & Alert Framing (`record_alert.asm`):**
   - Plaintext & encrypted TLS alert builders (`close_notify`, `unexpected_message`, `bad_record_mac`, `record_overflow`, `decode_error`), plus middlebox compatibility `change_cipher_spec` (`0x14 0x03 0x03 0x00 0x01 0x01`) skip rule in TLS 1.3.

## Structure & Target Size
- Define `tls_record_ctx`, `tls_record_hdr`, and `tls_epoch_state` in `target/src/tls_record/tls_record.inc` and `info.asm`.
- Include streaming split-record tests, multi-sequence nonce vector tests, inner-padding edge cases (all-zero buffer, payload ending in `0x00`, max padding), sequence-limit tests, and epoch rotation tests in `target/tests/tls_record/`.
- Aim for **~3,500–4,200 LOC in `src/tls_record/`** and **~800–1,200 LOC in `tests/tls_record/`**.
