; ============================================================================
; http_upgrade/info.asm — Module Metadata, Defaults & Diagnostic Lookups
; ============================================================================
; File Map for src/http_upgrade/:
;   - http_upgrade.inc : Shared structs (http_req_view, http_hdr_entry,
;                        ws_upgrade_cfg, ws_negotiated, http_sha1_ctx),
;                        status codes, rejection codes, limits & prototypes.
;   - info.asm         : Component descriptor (http_upgrade_component_info),
;                        default config initializer, HTTP status reason phrase
;                        lookup, and rejection reason string lookup.
;   - http_req.asm     : Incremental HTTP/1.1 request line + header parser,
;                        query-string splitting, bounds enforcement, and
;                        request-smuggling rejection (CL+TE, dup CL, bare LF,
;                        NUL bytes, obs-fold, whitespace before colon).
;   - http_headers.asm : Zero-copy case-insensitive header lookup (with SSE2
;                        fast path), OWS trimmer, comma-separated token-list
;                        matcher, Sec-WebSocket-Key / Version validators, and
;                        high-level upgrade header validation.
;   - base64.asm       : Standard Base64 encoder, strict RFC 4648 decoder,
;                        self-contained SHA-1 fallback (FIPS 180-4), and
;                        ws_compute_accept_key / ws_compute_accept_key_vtable.
;   - http_negotiate.asm: Sec-WebSocket-Protocol preference negotiation,
;                        RFC 7692 permessage-deflate parameter negotiation,
;                        and full ws_upgrade_handshake orchestrator.
;   - http_resp.asm    : Deterministic 101 Switching Protocols serializer and
;                        400 / 401 / 405 / 426 / 431 HTTP error builders.
;
; Register & ABI Contract:
;   - Canonical System V AMD64 calling convention across all exported APIs:
;     args: rdi, rsi, rdx, rcx, r8, r9; return: rax (optional 2nd in rdx).
;   - Callee-saved: rbx, rbp, r12, r13, r14, r15 (and xmm6..xmm15 untouched).
;   - ISA: pure x86-64 + SSE2 only; RIP-relative addressing (`default rel`).
; ============================================================================
default rel

%include "http_upgrade.inc"

section .bss
alignb 8
_http_upgrade_info_struct: resb AEGIS_COMPONENT_INFO_SIZE

section .rodata
_mod_name:      db "http_upgrade", 0
_mod_version:   db "4.0.0-aegisws", 0

; HTTP status reason phrases (RFC 9110)
_rsn_101: db "Switching Protocols", 0
%define _RSN_101_LEN 19
_rsn_400: db "Bad Request", 0
%define _RSN_400_LEN 11
_rsn_401: db "Unauthorized", 0
%define _RSN_401_LEN 12
_rsn_403: db "Forbidden", 0
%define _RSN_403_LEN 9
_rsn_404: db "Not Found", 0
%define _RSN_404_LEN 9
_rsn_405: db "Method Not Allowed", 0
%define _RSN_405_LEN 18
_rsn_426: db "Upgrade Required", 0
%define _RSN_426_LEN 16
_rsn_431: db "Request Header Fields Too Large", 0
%define _RSN_431_LEN 31
_rsn_unk: db "Internal Error", 0
%define _RSN_UNK_LEN 14

; Diagnostic rejection reason strings (indexed by HTTP_REJ_*)
_rej_0:  db "none", 0
_rej_1:  db "invalid argument", 0
_rej_2:  db "malformed request line", 0
_rej_3:  db "unsupported HTTP method (GET required)", 0
_rej_4:  db "invalid request-target", 0
_rej_5:  db "unsupported HTTP version (HTTP/1.1 required)", 0
_rej_6:  db "bare LF without CR in strict mode", 0
_rej_7:  db "illegal NUL byte in header block", 0
_rej_8:  db "obsolete line folding (obs-fold) rejected", 0
_rej_9:  db "duplicate Content-Length header rejected", 0
_rej_10: db "conflicting Transfer-Encoding and Content-Length", 0
_rej_11: db "malformed Content-Length header", 0
_rej_12: db "malformed Transfer-Encoding header", 0
_rej_13: db "invalid header field name", 0
_rej_14: db "invalid character in header value", 0
_rej_15: db "header block exceeds maximum size", 0
_rej_16: db "too many header fields", 0
_rej_17: db "missing required Host header", 0
_rej_18: db "duplicate Host header", 0
_rej_19: db "missing or invalid Upgrade: websocket header", 0
_rej_20: db "missing or invalid Connection: Upgrade token", 0
_rej_21: db "missing or invalid Sec-WebSocket-Key", 0
_rej_22: db "missing or malformed Sec-WebSocket-Version", 0
_rej_23: db "unsupported Sec-WebSocket-Version (13 required)", 0
_rej_24: db "Origin not permitted", 0
_rej_25: db "authentication failed", 0
_rej_26: db "request path not permitted", 0
_rej_27: db "malformed Sec-WebSocket-Protocol header", 0
_rej_28: db "non-zero request body not allowed on WebSocket upgrade", 0

align 4
_rej_str_table:
    dd (_rej_0  - _rej_str_table)
    dd (_rej_1  - _rej_str_table)
    dd (_rej_2  - _rej_str_table)
    dd (_rej_3  - _rej_str_table)
    dd (_rej_4  - _rej_str_table)
    dd (_rej_5  - _rej_str_table)
    dd (_rej_6  - _rej_str_table)
    dd (_rej_7  - _rej_str_table)
    dd (_rej_8  - _rej_str_table)
    dd (_rej_9  - _rej_str_table)
    dd (_rej_10 - _rej_str_table)
    dd (_rej_11 - _rej_str_table)
    dd (_rej_12 - _rej_str_table)
    dd (_rej_13 - _rej_str_table)
    dd (_rej_14 - _rej_str_table)
    dd (_rej_15 - _rej_str_table)
    dd (_rej_16 - _rej_str_table)
    dd (_rej_17 - _rej_str_table)
    dd (_rej_18 - _rej_str_table)
    dd (_rej_19 - _rej_str_table)
    dd (_rej_20 - _rej_str_table)
    dd (_rej_21 - _rej_str_table)
    dd (_rej_22 - _rej_str_table)
    dd (_rej_23 - _rej_str_table)
    dd (_rej_24 - _rej_str_table)
    dd (_rej_25 - _rej_str_table)
    dd (_rej_26 - _rej_str_table)
    dd (_rej_27 - _rej_str_table)
    dd (_rej_28 - _rej_str_table)

section .text
global http_upgrade_component_info
global http_upgrade_version
global http_upgrade_default_cfg
global http_upgrade_status_reason
global http_upgrade_rej_reason_str

; ============================================================================
; http_upgrade_component_info() -> rax = aegis_component_info*
; ----------------------------------------------------------------------------
; Purpose : Return static module descriptor for registration & inspection.
; Inputs  : None.
; Return  : rax = pointer to read-only aegis_component_info struct.
; Clobbers: rax.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_upgrade_component_info:
    lea rax, [rel _http_upgrade_info_struct]
    lea rcx, [rel _mod_name]
    mov [rax + aegis_component_info.name_ptr], rcx
    lea rcx, [rel _mod_version]
    mov [rax + aegis_component_info.version_ptr], rcx
    mov qword [rax + aegis_component_info.loc_hint], 3900
    mov qword [rax + aegis_component_info.flags], 0
    ret

; ============================================================================
; http_upgrade_version() -> rax = const char*
; ----------------------------------------------------------------------------
; Purpose : Return NUL-terminated module version string.
; Inputs  : None.
; Return  : rax = pointer to version C-string.
; Clobbers: rax.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_upgrade_version:
    lea rax, [rel _mod_version]
    ret

; ============================================================================
; http_upgrade_default_cfg(rdi=ws_upgrade_cfg* cfg) -> rax = AEGIS_OK or err
; ----------------------------------------------------------------------------
; Purpose : Zero-initialize ws_upgrade_cfg and populate safe RFC defaults.
; Inputs  : rdi = pointer to ws_upgrade_cfg struct (128 bytes).
; Return  : rax = AEGIS_OK (0), or AEGIS_ERR_INVAL if cfg == NULL.
; Clobbers: rax, rcx, rdx, rdi, rsi.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_upgrade_default_cfg:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    mov r12, rdi
    xor rsi, rsi
    mov rdx, WS_UPGRADE_CFG_SIZE
    call aegis_memset

    mov qword [r12 + ws_upgrade_cfg.max_header_bytes], HTTP_DEFAULT_MAX_HEADER_BYTES
    mov qword [r12 + ws_upgrade_cfg.strict_mode], 1
    mov qword [r12 + ws_upgrade_cfg.allow_deflate], 1
    mov qword [r12 + ws_upgrade_cfg.server_max_window_bits], WS_DEFLATE_DEFAULT_WBITS
    mov qword [r12 + ws_upgrade_cfg.client_max_window_bits], WS_DEFLATE_DEFAULT_WBITS
    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; http_upgrade_status_reason(rdi=status_code) -> rax = ptr, rdx = len
; ----------------------------------------------------------------------------
; Purpose : Map supported HTTP status codes to standard RFC 9110 reason text.
; Inputs  : rdi = HTTP status code (101, 400, 401, 403, 404, 405, 426, 431).
; Return  : rax = pointer to NUL-terminated reason string, rdx = byte length.
; Clobbers: rax, rdx.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_upgrade_status_reason:
    cmp rdi, HTTP_STATUS_SWITCHING_PROTOCOLS
    je .s101
    cmp rdi, HTTP_STATUS_BAD_REQUEST
    je .s400
    cmp rdi, HTTP_STATUS_UNAUTHORIZED
    je .s401
    cmp rdi, HTTP_STATUS_FORBIDDEN
    je .s403
    cmp rdi, HTTP_STATUS_NOT_FOUND
    je .s404
    cmp rdi, HTTP_STATUS_METHOD_NOT_ALLOWED
    je .s405
    cmp rdi, HTTP_STATUS_UPGRADE_REQUIRED
    je .s426
    cmp rdi, HTTP_STATUS_HDR_FIELDS_LARGE
    je .s431
    lea rax, [rel _rsn_unk]
    mov rdx, _RSN_UNK_LEN
    ret
.s101:
    lea rax, [rel _rsn_101]
    mov rdx, _RSN_101_LEN
    ret
.s400:
    lea rax, [rel _rsn_400]
    mov rdx, _RSN_400_LEN
    ret
.s401:
    lea rax, [rel _rsn_401]
    mov rdx, _RSN_401_LEN
    ret
.s403:
    lea rax, [rel _rsn_403]
    mov rdx, _RSN_403_LEN
    ret
.s404:
    lea rax, [rel _rsn_404]
    mov rdx, _RSN_404_LEN
    ret
.s405:
    lea rax, [rel _rsn_405]
    mov rdx, _RSN_405_LEN
    ret
.s426:
    lea rax, [rel _rsn_426]
    mov rdx, _RSN_426_LEN
    ret
.s431:
    lea rax, [rel _rsn_431]
    mov rdx, _RSN_431_LEN
    ret

; ============================================================================
; http_upgrade_rej_reason_str(rdi=rej_reason) -> rax = const char*
; ----------------------------------------------------------------------------
; Purpose : Map HTTP_REJ_* code to human-readable diagnostic string.
; Inputs  : rdi = rejection code (0..HTTP_REJ_MAX_CODE).
; Return  : rax = pointer to NUL-terminated string.
; Clobbers: rax, rcx.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_upgrade_rej_reason_str:
    cmp rdi, HTTP_REJ_MAX_CODE
    ja .unknown
    lea rcx, [rel _rej_str_table]
    movsxd rax, dword [rcx + rdi * 4]
    add rax, rcx
    ret
.unknown:
    lea rax, [rel _rsn_unk]
    ret
