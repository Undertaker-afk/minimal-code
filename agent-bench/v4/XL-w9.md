# Worker w9 — module `reencrypt`

Your directories: `target/src/reencrypt/` and `target/tests/reencrypt/` (currently stubs). You own them completely; write nothing else.

## Scope
On-the-Fly Streaming Re-Encryption & Cipher/Epoch Transcryptor Engine in pure x86-64 NASM. This is the core differentiating engine of **AegisWS**, supporting two complementary re-encryption modes:

1. **Streaming Relay Transcryptor (`transcrypt.asm`):**
   - Bridges an inbound `Session A` (TLS 1.3 record stream + WebSocket masked/optionally-compressed frames, e.g. `ChaCha20-Poly1305`) directly to an outbound `Session B` (different TLS 1.3 keys/epoch/cipher suite, e.g. `AES-128-GCM`, with configurable outbound masking & payload policy) **without buffering entire multi-megabyte messages in heap**.
   - **Zero-copy scatter/gather slice pipeline (`reenc_iov`):** decrypts an inbound TLS record in place or into a bounded staging ring, strips/transforms WebSocket masking (`ws_frame`) and optional payload inspection/redaction hook, re-wraps WebSocket headers, and encrypts immediately into outbound TLS 1.3 records under Session B's active key material.
   - Handles asymmetric record boundaries (e.g. small inbound TLS records coalesced into fewer outbound records, or large WebSocket frame split cleanly across outbound TLS 16 KiB max-record limits).
2. **In-Flight Outbound Ring Re-Encryption on `KeyUpdate` / Cipher Switch (`epoch_migrate.asm`):**
   - Maintains a structured **outbound frame queue / metadata descriptor ring** (`reenc_tx_queue`) tracking `(plain_slice_ref, epoch_id, seq_assigned, state)` alongside the raw wire `aegis_ring`!
   - When an outbound session receives or triggers a **`KeyUpdate` epoch rotation** OR a **live cipher-suite switch** (`ChaCha20-Poly1305 <-> AES-128-GCM`) while previously-sealed records or queued frames are still waiting for socket drain:
     - Already-flushed bytes stay committed;
     - Unsent queued records sealed under the *superseded* epoch (or staged plaintext descriptors) are atomically rolled back / re-encrypted on the fly under the **new epoch key and `seq = 0, 1, 2...`** in strict FIFO order without skipping sequence numbers, duplicating frames, or corrupting ring-buffer wraparound!
3. **Header-Aware Policy & Redaction Filter (`policy_transform.asm`):**
   - Optional streaming payload transform callbacks (e.g. frame-header rewrite, bearer-token header stripping on relay, compression toggle `deflate <-> raw` via `ws_compress` vtable) applied mid-stream during re-encryption.
4. **Epoch Audit & Key-Wrap Accounting (`reenc_audit.asm`):**
   - Tracks per-session bytes/frames decrypted, re-encrypted, epoch transitions, `KeyUpdate` triggers at configurable byte/record thresholds (`auto_rekey_bytes`, `auto_rekey_records`), and zeroizes retired key slots after drain completes.

## Structure & Target Size
- Define `reenc_bridge`, `reenc_tx_slot`, `reenc_tx_queue`, and `reenc_stats` in `target/src/reencrypt/reencrypt.inc` and `info.asm`.
- Note: for standalone `python3 build.py test reencrypt`, use `core/` + clean mock/vtable AEAD & record callbacks (and real integration tests in `tests/integration/` wire `crypto_*`, `tls_*`, `ws_*`, and `reencrypt` together).
- Include tests for ChaCha20->AES-128-GCM relay streaming, ring-buffer wraparound during mid-queue `KeyUpdate`, sequence-number continuity across epoch migration, partial-drain backpressure recovery, and memory/register hygiene in `target/tests/reencrypt/`.
- Aim for **~3,500–4,300 LOC in `src/reencrypt/`** and **~800–1,200 LOC in `tests/reencrypt/`**.
