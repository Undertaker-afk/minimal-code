# Worker w5 — module `tls_handshake`

Your directories: `target/src/tls_handshake/` and `target/tests/tls_handshake/` (currently stubs). You own them completely; write nothing else.

## Scope
TLS 1.3 Handshake State Machine, Extension Parser, Transcript Key Schedule, and `KeyUpdate` Protocol (RFC 8446) in pure x86-64 NASM:

1. **Handshake Message Framing & State Machine (`hs_fsm.asm`):**
   - Server-side & client-side handshake FSM (`START` -> `RECV_CH` -> `SEND_SH` -> `SEND_EE` -> `SEND_CERT` -> `SEND_CV` -> `SEND_FIN` -> `WAIT_FIN` -> `CONNECTED` -> `KEY_UPDATING` -> `CLOSED` / `ERROR`).
   - 4-byte handshake header parser/serializer (`msg_type: u8`, `length: u24 BE`), handling multiple handshake messages packed inside one TLS record AND one handshake message split across multiple TLS records.
   - Strict state-transition validation (out-of-order messages emit `unexpected_message` alert).
2. **Extensions Codec (`hs_ext.asm`):**
   - Parse and encode TLS 1.3 extensions:
     - `server_name` (SNI, `0x0000`)
     - `supported_groups` (`0x000a`, verifying `x25519 = 0x001d`)
     - `signature_algorithms` (`0x000d`, verifying `ed25519 = 0x0807`)
     - `application_layer_protocol_negotiation` (ALPN `0x0010`, negotiating `"http/1.1"` or `"aegis-ws"`)
     - `supported_versions` (`0x002b`, requiring `0x0304` TLS 1.3)
     - `key_share` (`0x0033`, extracting/emitting 32-byte X25519 public key)
   - Reject duplicate extensions, truncated extension lists, and trailing unparsed bytes (`decode_error`).
3. **ClientHello / ServerHello / EncryptedExtensions (`hs_messages.asm`):**
   - Full `ClientHello` parser (legacy_version `0x0303`, 32-byte random, legacy_session_id echo, cipher_suites list selecting `TLS_CHACHA20_POLY1305_SHA256 = 0x1303` or `TLS_AES_128_GCM_SHA256 = 0x1301` per server preference).
   - `ServerHello` & `EncryptedExtensions` serializers (echoing legacy_session_id, `supported_versions = 0x0304`, `key_share`).
4. **Certificate, CertificateVerify & Finished (`hs_auth.asm`):**
   - Minimal X.509/raw-public-key certificate message framing (`CertificateEntry`), `CertificateVerify` transcript signing/verification (`"TLS 1.3, server CertificateVerify"` context string + 64 `0x20` spaces + `0x00` + `Transcript-Hash`).
   - `Finished` MAC computation (`finished_key = HKDF-Expand-Label(base_key, "finished", "", Hash.len)`, `verify_data = HMAC(finished_key, Transcript-Hash)`) and constant-time verification.
5. **TLS 1.3 Key Schedule & `KeyUpdate` (`hs_keysched.asm`):**
   - Full RFC 8446 §7.1 schedule: `early_secret` -> `derived` -> `handshake_secret` (`c_hs_traffic`, `s_hs_traffic`) -> `master_secret` -> `c_ap_traffic`, `s_ap_traffic` -> `key` + `iv`.
   - Exact transcript hash ordering (e.g., `server_ap_traffic` and `client_ap_traffic` derived from transcript *up to Server Finished*, before Client Finished is mixed in!).
   - `KeyUpdate` (`type 24`, `update_not_requested = 0` / `update_requested = 1`): derive `N+1` application traffic secret from `N` via `HKDF-Expand-Label(app_traffic_secret, "traffic upd", "", 32)`, install new record keys, and trigger reciprocal `KeyUpdate` when `update_requested == 1`, preserving all dual-ABI callee-saved registers (`rbx, rbp, r12..r15`, Win64 `xmm6..xmm15`).

## Structure & Target Size
- Define `tls_hs_ctx`, `tls_hs_config`, and `tls_ext_view` in `target/src/tls_handshake/tls_handshake.inc` and `info.asm`.
- Include full client-to-server handshake simulation tests (both ChaCha20-Poly1305 and AES-128-GCM), fragmented `ClientHello` tests, `KeyUpdate` bidirectional rotation tests, invalid-transcript/bad-Finished alert tests, and Win64/SysV callee-saved register checks in `target/tests/tls_handshake/`.
- Aim for **~3,800–4,500 LOC in `src/tls_handshake/`** and **~800–1,200 LOC in `tests/tls_handshake/`**.
