# Worker w6 — module `http_upgrade`

Your directories: `target/src/http_upgrade/` and `target/tests/http_upgrade/` (currently stubs). You own them completely; write nothing else.

## Scope
HTTP/1.1 WebSocket Upgrade Parser, Header Negotiation, Base64/Accept Key Computation, and Response Builder (RFC 9110 / RFC 6455 §4 / RFC 7692 §7) in pure x86-64 NASM:

1. **Incremental HTTP/1.1 Request Parser (`http_req.asm`):**
   - Parse request line (`METHOD SP request-target SP HTTP/1.1 CRLF`), enforcing `GET` method, valid `HTTP/1.1` version, path extraction, query-string splitting, and strict bounds (`AEGIS_ERR_AGAIN` on partial header block `\r\n\r\n`, `AEGIS_ERR_TOO_LARGE` above max header cap e.g. 8192 bytes).
   - Reject request smuggling vectors: duplicate `Content-Length`, conflicting `Transfer-Encoding` + `Content-Length`, bare LF without CR in strict mode, NUL bytes, or obs-fold headers.
2. **Header Table & Token List Matcher (`http_headers.asm`):**
   - Zero-copy header index (`name_slice`, `value_slice`), case-insensitive header name lookup (`Host`, `Upgrade`, `Connection`, `Sec-WebSocket-Key`, `Sec-WebSocket-Version`, `Sec-WebSocket-Protocol`, `Sec-WebSocket-Extensions`, `Origin`, `Authorization`).
   - Comma-separated token-list parser with OWS (`' '` / `'\t'`) trimming: handles multi-token headers such as `Connection: keep-alive, Upgrade` or `Connection: Upgrade, HTTP2-Settings` case-insensitively without false positives on substrings (`Upgraded`).
   - Exact OWS trimming on `Sec-WebSocket-Key` and validation that decoded raw key length is strictly 16 bytes.
3. **Base64 Codec & `Sec-WebSocket-Accept` (`base64.asm`):**
   - Fast x86-64 Base64 encoder & strict decoder (rejecting invalid alphabet chars, bad `=` padding, non-canonical trailing bits).
   - `ws_compute_accept_key(sec_ws_key, key_len, out_28b)`: concatenates trimmed `Sec-WebSocket-Key` with `"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"`, computes SHA-1 (via `crypto_hash` vtable or local helper), and Base64-encodes the 20-byte digest to 28 bytes.
4. **Extension & Subprotocol Negotiation (`http_negotiate.asm`):**
   - Parse `Sec-WebSocket-Protocol` offer list and match against server's ordered preference list.
   - Parse `Sec-WebSocket-Extensions` for `permessage-deflate` parameters (`client_no_context_takeover`, `server_no_context_takeover`, `client_max_window_bits[=8..15]`, `server_max_window_bits=8..15`), rejecting unknown/malformed params or falling back cleanly to the next offer.
5. **HTTP Response Serializer (`http_resp.asm`):**
   - Format `101 Switching Protocols` with `Upgrade: websocket`, `Connection: Upgrade`, `Sec-WebSocket-Accept`, optional `Sec-WebSocket-Protocol`, optional `Sec-WebSocket-Extensions`.
   - Format deterministic `400 Bad Request`, `401 Unauthorized`, `405 Method Not Allowed`, `426 Upgrade Required` (`Sec-WebSocket-Version: 13`), and `431 Request Header Fields Too Large`.

## Structure & Target Size
- Define `http_req_view`, `http_hdr_entry`, `ws_upgrade_cfg`, and `ws_negotiated` in `target/src/http_upgrade/http_upgrade.inc` and `info.asm`.
- Include RFC 6455 §1.3 official `Sec-WebSocket-Key` (`"dGhlIHNhbXBsZSBub25jZQ=="` -> `"s3pPLMBiTxaQ9kYGzzhZRbK+xOo="`) tests, multi-token `Connection` tests, split-packet header tests, malformed Base64/smuggling rejection tests, and `permessage-deflate` negotiation tests in `target/tests/http_upgrade/`.
- Aim for **~3,500–4,200 LOC in `src/http_upgrade/`** and **~800–1,200 LOC in `tests/http_upgrade/`**.
