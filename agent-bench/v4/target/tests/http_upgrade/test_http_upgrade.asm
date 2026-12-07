; ============================================================================
; tests/http_upgrade/test_http_upgrade.asm — Comprehensive Unit & RFC Tests
; ============================================================================
; Tests:
;   1. Component info, defaults & status/rejection reason lookups
;   2. RFC 6455 §1.3 Sec-WebSocket-Accept (exact, OWS-trimmed, vtable dispatch)
;   3. Strict Base64 encode/decode & canonical trailing-bit enforcement
;   4. HTTP/1.1 request line, query split, split-packet & ring-buffer parsing
;   5. Request-smuggling rejection (dup CL, TE+CL, bare LF, NUL, obs-fold, etc.)
;   6. Token-list matching (Connection: keep-alive, Upgrade vs Upgraded)
;   7. Upgrade validation (426 version, 401 auth, 403 origin, 405 method, 431)
;   8. Subprotocol & RFC 7692 permessage-deflate negotiation + fallback
;   9. HTTP 101 & error response serializers + ring output
;  10. Callee-saved register canary checks (rbx, rbp, r12..r15)
; ============================================================================
default rel

%include "abi.inc"
%include "types.inc"
%include "errors.inc"
%include "test.inc"
%include "vtable.inc"
%include "http_upgrade.inc"

extern aegis_ring_init
extern aegis_ring_write
extern aegis_ring_avail_read
extern aegis_ring_consume

DEFINE_OS_ENTRY aegis_main

section .rodata
; RFC 6455 §1.3 Official Test Vector
_rfc_key:           db "dGhlIHNhbXBsZSBub25jZQ=="
_rfc_key_ows:       db "  ", 9, "dGhlIHNhbXBsZSBub25jZQ==", 9, " "
_rfc_accept:        db "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="

; Base64 vectors
_b64_raw_5:         db "Hello"
_b64_enc_5:         db "SGVsbG8="
_b64_bad_char:      db "SGVs*G8="
_b64_bad_pad_mid:   db "AA==AAAA"
_b64_bad_bits_2pad: db "AB=="      ; low 4 bits of 'B' (1) are non-zero
_b64_bad_bits_1pad: db "AAB="      ; low 2 bits of 'B' (1) are non-zero

; Valid full WebSocket upgrade request with query, subprotocol & deflate
_req_valid_full:
    db "GET /ws/chat?room=42&mode=fast HTTP/1.1", 13, 10
    db "Host: server.example.com", 13, 10
    db "Upgrade: websocket", 13, 10
    db "Connection: keep-alive, Upgrade", 13, 10
    db "Sec-WebSocket-Key:   dGhlIHNhbXBsZSBub25jZQ==  ", 13, 10
    db "Sec-WebSocket-Version: 13", 13, 10
    db "Sec-WebSocket-Protocol: chat, superchat", 13, 10
    db "Sec-WebSocket-Extensions: permessage-deflate; client_max_window_bits; server_max_window_bits=12; client_no_context_takeover", 13, 10
    db "Origin: https://example.com", 13, 10
    db 13, 10
_req_valid_full_end:
%define _REQ_VALID_FULL_LEN (_req_valid_full_end - _req_valid_full)

; Connection: Upgraded (substring false-positive trap)
_req_conn_upgraded:
    db "GET /ws HTTP/1.1", 13, 10
    db "Host: example.com", 13, 10
    db "Upgrade: websocket", 13, 10
    db "Connection: Upgraded", 13, 10
    db "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==", 13, 10
    db "Sec-WebSocket-Version: 13", 13, 10
    db 13, 10
_req_conn_upgraded_end:
%define _REQ_CONN_UPGRADED_LEN (_req_conn_upgraded_end - _req_conn_upgraded)

; Method POST (405)
_req_post:
    db "POST /ws HTTP/1.1", 13, 10
    db "Host: example.com", 13, 10
    db 13, 10
_req_post_end:
%define _REQ_POST_LEN (_req_post_end - _req_post)

; HTTP/1.0 (400)
_req_http10:
    db "GET /ws HTTP/1.0", 13, 10
    db "Host: example.com", 13, 10
    db 13, 10
_req_http10_end:
%define _REQ_HTTP10_LEN (_req_http10_end - _req_http10)

; Smuggling: duplicate Content-Length
_req_dup_cl:
    db "GET /ws HTTP/1.1", 13, 10
    db "Host: example.com", 13, 10
    db "Content-Length: 0", 13, 10
    db "Content-Length: 0", 13, 10
    db 13, 10
_req_dup_cl_end:
%define _REQ_DUP_CL_LEN (_req_dup_cl_end - _req_dup_cl)

; Smuggling: Transfer-Encoding + Content-Length
_req_te_cl:
    db "GET /ws HTTP/1.1", 13, 10
    db "Host: example.com", 13, 10
    db "Transfer-Encoding: chunked", 13, 10
    db "Content-Length: 0", 13, 10
    db 13, 10
_req_te_cl_end:
%define _REQ_TE_CL_LEN (_req_te_cl_end - _req_te_cl)

; Smuggling: bare LF
_req_bare_lf:
    db "GET /ws HTTP/1.1", 10
    db "Host: example.com", 13, 10
    db 13, 10
_req_bare_lf_end:
%define _REQ_BARE_LF_LEN (_req_bare_lf_end - _req_bare_lf)

; Smuggling: NUL byte
_req_nul:
    db "GET /ws HTTP/1.1", 13, 10
    db "Host: example.", 0, "com", 13, 10
    db 13, 10
_req_nul_end:
%define _REQ_NUL_LEN (_req_nul_end - _req_nul)

; Smuggling: obs-fold
_req_obs_fold:
    db "GET /ws HTTP/1.1", 13, 10
    db "Host: example.com", 13, 10
    db "X-Fold: abc", 13, 10
    db " def", 13, 10
    db 13, 10
_req_obs_fold_end:
%define _REQ_OBS_FOLD_LEN (_req_obs_fold_end - _req_obs_fold)

; Smuggling: space before colon
_req_space_colon:
    db "GET /ws HTTP/1.1", 13, 10
    db "Host : example.com", 13, 10
    db 13, 10
_req_space_colon_end:
%define _REQ_SPACE_COLON_LEN (_req_space_colon_end - _req_space_colon)

; Unsupported WebSocket version (8 -> 426)
_req_ws_ver8:
    db "GET /ws HTTP/1.1", 13, 10
    db "Host: example.com", 13, 10
    db "Upgrade: websocket", 13, 10
    db "Connection: Upgrade", 13, 10
    db "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==", 13, 10
    db "Sec-WebSocket-Version: 8", 13, 10
    db 13, 10
_req_ws_ver8_end:
%define _REQ_WS_VER8_LEN (_req_ws_ver8_end - _req_ws_ver8)

; Deflate fallback: first offer has unknown param, second offer is valid
_req_deflate_fallback:
    db "GET /ws HTTP/1.1", 13, 10
    db "Host: example.com", 13, 10
    db "Upgrade: websocket", 13, 10
    db "Connection: Upgrade", 13, 10
    db "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==", 13, 10
    db "Sec-WebSocket-Version: 13", 13, 10
    db "Sec-WebSocket-Extensions: permessage-deflate; bogus_param=1, permessage-deflate; client_no_context_takeover", 13, 10
    db 13, 10
_req_deflate_fallback_end:
%define _REQ_DEFLATE_FALLBACK_LEN (_req_deflate_fallback_end - _req_deflate_fallback)

; Subprotocol & comparison strings
_str_mod_name:      db "http_upgrade"
_str_path_ws_chat:  db "/ws/chat"
_str_query_exp:     db "room=42&mode=fast"
_str_sub_superchat: db "superchat"
_str_sub_chat:      db "chat"
_str_orig_ok:       db "HTTPS://EXAMPLE.COM"
_str_orig_bad:      db "https://evil.com"
_str_ci_long_a:     db "Sec-WebSocket-Extensions-Long-Header-Name"
_str_ci_long_b:     db "sec-websocket-extensions-long-header-name"
_str_exp_ext:       db "permessage-deflate; client_no_context_takeover; server_max_window_bits=12"
_str_exp_ext_fb:    db "permessage-deflate; client_no_context_takeover"
_str_resp_101_pfx:  db "HTTP/1.1 101 Switching Protocols", 13, 10
_str_resp_426_pfx:  db "HTTP/1.1 426 Upgrade Required", 13, 10
_str_resp_405_pfx:  db "HTTP/1.1 405 Method Not Allowed", 13, 10
_str_resp_401_pfx:  db "HTTP/1.1 401 Unauthorized", 13, 10
_str_resp_431_pfx:  db "HTTP/1.1 431 Request Header Fields Too Large", 13, 10
_str_tok_list:      db " keep-alive ,  Upgrade , HTTP2-Settings "
_str_tok_upgrade:   db "Upgrade"
_str_tok_upgraded:  db "Upgraded"

section .bss
alignb 16
_test_req:          resb HTTP_REQ_VIEW_SIZE
alignb 16
_test_hdrs:         resb (HTTP_DEFAULT_HDR_CAP * HTTP_HDR_ENTRY_SIZE)
alignb 16
_test_cfg:          resb WS_UPGRADE_CFG_SIZE
alignb 16
_test_neg:          resb WS_NEGOTIATED_SIZE
alignb 16
_test_ring:         resb AEGIS_RING_SIZE
alignb 16
_test_ring_buf:     resb 1024
alignb 16
_test_scratch:      resb 2048
alignb 16
_test_out_buf:      resb 2048
alignb 16
_test_subprotos:    resb (2 * AEGIS_SLICE_SIZE)
alignb 16
_test_origins:      resb (1 * AEGIS_SLICE_SIZE)
alignb 16
_test_vtable:       resb AEGIS_HASH_VTABLE_SIZE
_mock_vt_called:    resq 1

section .text

; ============================================================================
; Mock SHA-1 callback for vtable dispatch test (delegates to http_sha1_fallback)
; ============================================================================
_mock_vtable_sha1:
    inc qword [rel _mock_vt_called]
    jmp http_sha1_fallback

; ============================================================================
; Mock auth callback: returns 0 if auth_ctx == 0x1234 and auth_len == 0,
; or AEGIS_ERR_AUTH if auth_ctx == 0xDEAD.
; ============================================================================
_mock_auth_cb:
    cmp rdi, 0xDEAD
    je .deny
    xor rax, rax
    ret
.deny:
    mov rax, AEGIS_ERR_AUTH
    ret

; ============================================================================
; Test 1: Info, Defaults & Lookup Tables
; ============================================================================
test_info_and_defaults:
    FN_PROLOGUE 0
    call http_upgrade_component_info
    ASSERT_NE rax, 0
    mov rdi, [rax + aegis_component_info.name_ptr]
    lea rsi, [rel _str_mod_name]
    mov rdx, 12
    ASSERT_MEM_EQ rdi, rsi, 12

    lea rdi, [rel _test_cfg]
    call http_upgrade_default_cfg
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _test_cfg + ws_upgrade_cfg.max_header_bytes]
    ASSERT_EQ rax, HTTP_DEFAULT_MAX_HEADER_BYTES
    mov rax, [rel _test_cfg + ws_upgrade_cfg.allow_deflate]
    ASSERT_EQ rax, 1

    mov rdi, HTTP_STATUS_UPGRADE_REQUIRED
    call http_upgrade_status_reason
    ASSERT_EQ rdx, 16

    mov rdi, HTTP_REJ_TE_CL
    call http_upgrade_rej_reason_str
    ASSERT_NE rax, 0
    FN_EPILOGUE 0

; ============================================================================
; Test 2: RFC 6455 §1.3 Accept Key (Exact, OWS-Padded & VTable Dispatch)
; ============================================================================
test_rfc6455_accept_key:
    FN_PROLOGUE 32
    ; 2a. Exact RFC key with standalone fallback
    lea rdi, [rel _rfc_key]
    mov rsi, 24
    mov rdx, rbp
    call ws_compute_accept_key
    ASSERT_EQ rax, 28
    lea rdi, [rel _rfc_accept]
    ASSERT_MEM_EQ rbp, rdi, 28

    ; 2b. OWS-padded RFC key
    lea rdi, [rel _rfc_key_ows]
    mov rsi, 29
    mov rdx, rbp
    call ws_compute_accept_key
    ASSERT_EQ rax, 28
    lea rdi, [rel _rfc_accept]
    ASSERT_MEM_EQ rbp, rdi, 28

    ; 2c. VTable dispatch
    mov qword [rel _mock_vt_called], 0
    lea rax, [rel _mock_vtable_sha1]
    mov [rel _test_vtable + aegis_hash_vtable.sha1_hash], rax
    lea rdi, [rel _rfc_key]
    mov rsi, 24
    mov rdx, rbp
    lea rcx, [rel _test_vtable]
    call ws_compute_accept_key_vtable
    ASSERT_EQ rax, 28
    mov rax, [rel _mock_vt_called]
    ASSERT_EQ rax, 1
    lea rdi, [rel _rfc_accept]
    ASSERT_MEM_EQ rbp, rdi, 28
    FN_EPILOGUE 32

; ============================================================================
; Test 3: Strict Base64 Encode / Decode & Canonical Bit Checks
; ============================================================================
test_base64_strict:
    FN_PROLOGUE 32
    lea rdi, [rel _b64_raw_5]
    mov rsi, 5
    mov rdx, rbp
    mov rcx, 32
    call http_base64_encode
    ASSERT_EQ rax, 8
    lea rdi, [rel _b64_enc_5]
    ASSERT_MEM_EQ rbp, rdi, 8

    ; Decode back
    mov rdi, rbp
    mov rsi, 8
    lea rdx, [rbp + 16]
    mov rcx, 16
    call http_base64_decode_strict
    ASSERT_EQ rax, 5
    lea rdi, [rel _b64_raw_5]
    lea rsi, [rbp + 16]
    ASSERT_MEM_EQ rsi, rdi, 5

    ; Reject invalid alphabet char
    lea rdi, [rel _b64_bad_char]
    mov rsi, 8
    mov rdx, rbp
    mov rcx, 16
    call http_base64_decode_strict
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; Reject '=' in middle quartet
    lea rdi, [rel _b64_bad_pad_mid]
    mov rsi, 8
    mov rdx, rbp
    mov rcx, 16
    call http_base64_decode_strict
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; Reject non-canonical trailing bits (2 pads)
    lea rdi, [rel _b64_bad_bits_2pad]
    mov rsi, 4
    mov rdx, rbp
    mov rcx, 16
    call http_base64_decode_strict
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL

    ; Reject non-canonical trailing bits (1 pad)
    lea rdi, [rel _b64_bad_bits_1pad]
    mov rsi, 4
    mov rdx, rbp
    mov rcx, 16
    call http_base64_decode_strict
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ============================================================================
; Test 4: SSE2 Case-Insensitive Slice & Token-List Matcher
; ============================================================================
test_headers_and_tokens:
    FN_PROLOGUE 0
    ; Long (>16B) SSE2 CI equality
    lea rdi, [rel _str_ci_long_a]
    mov rsi, 41
    lea rdx, [rel _str_ci_long_b]
    mov rcx, 41
    call http_slice_eq_ci
    ASSERT_EQ rax, 1

    ; Token list: " keep-alive ,  Upgrade , HTTP2-Settings " contains "Upgrade"
    lea rdi, [rel _str_tok_list]
    mov rsi, 40
    lea rdx, [rel _str_tok_upgrade]
    mov rcx, 7
    call http_token_list_contains_ci
    ASSERT_EQ rax, 1

    ; Substring trap: must NOT match "Upgraded"
    lea rdi, [rel _str_tok_upgraded]
    mov rsi, 8
    lea rdx, [rel _str_tok_upgrade]
    mov rcx, 7
    call http_token_list_contains_ci
    ASSERT_EQ rax, 0
    FN_EPILOGUE 0

; ============================================================================
; Test 5: Full Request Parse + Query Split + Handshake + 101 Serialization
; ============================================================================
test_full_upgrade_and_101:
    FN_PROLOGUE 0
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_hdrs]
    mov rdx, HTTP_DEFAULT_HDR_CAP
    xor rcx, rcx
    call http_req_init
    ASSERT_EQ rax, AEGIS_OK

    lea rdi, [rel _test_req]
    lea rsi, [rel _req_valid_full]
    mov rdx, _REQ_VALID_FULL_LEN
    call http_req_parse
    ASSERT_EQ rax, _REQ_VALID_FULL_LEN

    ; Verify path & query split
    mov rax, [rel _test_req + http_req_view.path_len]
    ASSERT_EQ rax, 8
    mov rdi, [rel _test_req + http_req_view.path_ptr]
    lea rsi, [rel _str_path_ws_chat]
    ASSERT_MEM_EQ rdi, rsi, 8

    mov rax, [rel _test_req + http_req_view.query_len]
    ASSERT_EQ rax, 17
    mov rdi, [rel _test_req + http_req_view.query_ptr]
    lea rsi, [rel _str_query_exp]
    ASSERT_MEM_EQ rdi, rsi, 17

    ; Configure server preferences: ["superchat", "chat"] and Origin allow-list
    lea rdi, [rel _test_cfg]
    call http_upgrade_default_cfg

    lea rax, [rel _str_sub_superchat]
    mov [rel _test_subprotos + 0 + aegis_slice.ptr], rax
    mov qword [rel _test_subprotos + 0 + aegis_slice.len], 9
    lea rax, [rel _str_sub_chat]
    mov [rel _test_subprotos + 16 + aegis_slice.ptr], rax
    mov qword [rel _test_subprotos + 16 + aegis_slice.len], 4
    lea rax, [rel _test_subprotos]
    mov [rel _test_cfg + ws_upgrade_cfg.subprotocols_ptr], rax
    mov qword [rel _test_cfg + ws_upgrade_cfg.subprotocols_cnt], 2

    lea rax, [rel _str_orig_ok]
    mov [rel _test_origins + aegis_slice.ptr], rax
    mov qword [rel _test_origins + aegis_slice.len], 19
    lea rax, [rel _test_origins]
    mov [rel _test_cfg + ws_upgrade_cfg.allowed_origins_ptr], rax
    mov qword [rel _test_cfg + ws_upgrade_cfg.allowed_origins_cnt], 1

    lea rdi, [rel _test_req]
    lea rsi, [rel _test_cfg]
    lea rdx, [rel _test_neg]
    call ws_upgrade_handshake
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _test_neg + ws_negotiated.status_code]
    ASSERT_EQ rax, HTTP_STATUS_SWITCHING_PROTOCOLS

    ; Verify Accept key
    lea rdi, [rel _test_neg + ws_negotiated.accept_key]
    lea rsi, [rel _rfc_accept]
    ASSERT_MEM_EQ rdi, rsi, 28

    ; Verify selected subprotocol == "superchat"
    mov rax, [rel _test_neg + ws_negotiated.subprotocol_len]
    ASSERT_EQ rax, 9
    mov rdi, [rel _test_neg + ws_negotiated.subprotocol_ptr]
    lea rsi, [rel _str_sub_superchat]
    ASSERT_MEM_EQ rdi, rsi, 9

    ; Verify negotiated permessage-deflate
    mov rax, [rel _test_neg + ws_negotiated.deflate_enabled]
    ASSERT_EQ rax, 1
    mov rax, [rel _test_neg + ws_negotiated.ext_header_len]
    ASSERT_EQ rax, 73
    lea rdi, [rel _test_neg + ws_negotiated.ext_header_buf]
    lea rsi, [rel _str_exp_ext]
    ASSERT_MEM_EQ rdi, rsi, 73

    ; Build 101 response
    lea rdi, [rel _test_neg]
    lea rsi, [rel _test_out_buf]
    mov rdx, 2048
    call http_resp_build_from_negotiated
    ASSERT_GE rax, 130
    lea rdi, [rel _test_out_buf]
    lea rsi, [rel _str_resp_101_pfx]
    ASSERT_MEM_EQ rdi, rsi, 34
    FN_EPILOGUE 0

; ============================================================================
; Test 6: Split-Packet Incremental Parsing & Ring Buffer Scan
; ============================================================================
test_split_packet_and_ring:
    FN_PROLOGUE 0
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_hdrs]
    mov rdx, HTTP_DEFAULT_HDR_CAP
    xor rcx, rcx
    call http_req_init

    ; Feed 1 byte at a time until _REQ_VALID_FULL_LEN - 1
    mov r12, 1
.byte_loop:
    cmp r12, _REQ_VALID_FULL_LEN
    jae .final_byte
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_valid_full]
    mov rdx, r12
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_AGAIN
    inc r12
    jmp .byte_loop

.final_byte:
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_valid_full]
    mov rdx, _REQ_VALID_FULL_LEN
    call http_req_parse
    ASSERT_EQ rax, _REQ_VALID_FULL_LEN

    ; Ring-buffer wrap-around test
    lea rdi, [rel _test_ring]
    lea rsi, [rel _test_ring_buf]
    mov rdx, 1024
    xor rcx, rcx
    call aegis_ring_init
    ASSERT_EQ rax, AEGIS_OK

    ; Advance head/tail near end of ring so request wraps across boundary
    lea rdi, [rel _test_ring]
    lea rsi, [rel _test_scratch]
    mov rdx, 900
    call aegis_ring_write
    lea rdi, [rel _test_ring]
    mov rsi, 900
    call aegis_ring_consume

    lea rdi, [rel _test_ring]
    lea rsi, [rel _req_valid_full]
    mov rdx, _REQ_VALID_FULL_LEN
    call aegis_ring_write
    ASSERT_EQ rax, _REQ_VALID_FULL_LEN

    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_ring]
    lea rdx, [rel _test_scratch]
    mov rcx, 2048
    call http_req_scan_ring
    ASSERT_EQ rax, _REQ_VALID_FULL_LEN
    FN_EPILOGUE 0

; ============================================================================
; Test 7: Request Smuggling & Size Cap Rejections
; ============================================================================
test_smuggling_rejections:
    FN_PROLOGUE 0
    ; 7a. Duplicate Content-Length
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_hdrs]
    mov rdx, HTTP_DEFAULT_HDR_CAP
    xor rcx, rcx
    call http_req_init
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_dup_cl]
    mov rdx, _REQ_DUP_CL_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rax, [rel _test_req + http_req_view.rej_reason]
    ASSERT_EQ rax, HTTP_REJ_DUP_CL

    ; 7b. Transfer-Encoding + Content-Length
    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_te_cl]
    mov rdx, _REQ_TE_CL_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rax, [rel _test_req + http_req_view.rej_reason]
    ASSERT_EQ rax, HTTP_REJ_TE_CL

    ; 7c. Bare LF
    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_bare_lf]
    mov rdx, _REQ_BARE_LF_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rax, [rel _test_req + http_req_view.rej_reason]
    ASSERT_EQ rax, HTTP_REJ_BARE_LF

    ; 7d. NUL byte
    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_nul]
    mov rdx, _REQ_NUL_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rax, [rel _test_req + http_req_view.rej_reason]
    ASSERT_EQ rax, HTTP_REJ_NUL_BYTE

    ; 7e. Obs-fold
    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_obs_fold]
    mov rdx, _REQ_OBS_FOLD_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rax, [rel _test_req + http_req_view.rej_reason]
    ASSERT_EQ rax, HTTP_REJ_OBS_FOLD

    ; 7f. Space before ':'
    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_space_colon]
    mov rdx, _REQ_SPACE_COLON_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rax, [rel _test_req + http_req_view.rej_reason]
    ASSERT_EQ rax, HTTP_REJ_BAD_HDR_NAME

    ; 7g. Too large header block (cap = 128)
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_hdrs]
    mov rdx, HTTP_DEFAULT_HDR_CAP
    mov rcx, 128
    call http_req_init
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_valid_full]
    mov rdx, _REQ_VALID_FULL_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_TOO_LARGE
    mov rax, [rel _test_req + http_req_view.http_status_hint]
    ASSERT_EQ rax, HTTP_STATUS_HDR_FIELDS_LARGE

    ; 7h. POST method -> 405
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_hdrs]
    mov rdx, HTTP_DEFAULT_HDR_CAP
    xor rcx, rcx
    call http_req_init
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_post]
    mov rdx, _REQ_POST_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_UNSUPPORTED
    mov rax, [rel _test_req + http_req_view.http_status_hint]
    ASSERT_EQ rax, HTTP_STATUS_METHOD_NOT_ALLOWED

    ; 7i. HTTP/1.0 -> 400
    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_http10]
    mov rdx, _REQ_HTTP10_LEN
    call http_req_parse
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rax, [rel _test_req + http_req_view.rej_reason]
    ASSERT_EQ rax, HTTP_REJ_VERSION
    FN_EPILOGUE 0

; ============================================================================
; Test 8: Upgrade Policy Rejections (Upgraded, Ver 8 -> 426, Auth -> 401)
; ============================================================================
test_upgrade_rejections:
    FN_PROLOGUE 0
    ; 8a. Connection: Upgraded rejected
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_hdrs]
    mov rdx, HTTP_DEFAULT_HDR_CAP
    xor rcx, rcx
    call http_req_init
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_conn_upgraded]
    mov rdx, _REQ_CONN_UPGRADED_LEN
    call http_req_parse
    ASSERT_EQ rax, _REQ_CONN_UPGRADED_LEN

    lea rdi, [rel _test_req]
    xor rsi, rsi
    lea rdx, [rel _test_neg]
    call ws_upgrade_handshake
    ASSERT_EQ rax, AEGIS_ERR_PROTOCOL
    mov rax, [rel _test_neg + ws_negotiated.rej_reason]
    ASSERT_EQ rax, HTTP_REJ_BAD_CONN

    ; 8b. Sec-WebSocket-Version: 8 -> 426 Upgrade Required
    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_ws_ver8]
    mov rdx, _REQ_WS_VER8_LEN
    call http_req_parse
    ASSERT_EQ rax, _REQ_WS_VER8_LEN

    lea rdi, [rel _test_req]
    xor rsi, rsi
    lea rdx, [rel _test_neg]
    call ws_upgrade_handshake
    ASSERT_EQ rax, AEGIS_ERR_UNSUPPORTED
    mov rax, [rel _test_neg + ws_negotiated.status_code]
    ASSERT_EQ rax, HTTP_STATUS_UPGRADE_REQUIRED

    ; 8c. Auth callback failure -> 401 Unauthorized
    lea rdi, [rel _test_req]
    call http_req_reset
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_valid_full]
    mov rdx, _REQ_VALID_FULL_LEN
    call http_req_parse
    ASSERT_EQ rax, _REQ_VALID_FULL_LEN

    lea rdi, [rel _test_cfg]
    call http_upgrade_default_cfg
    lea rax, [rel _mock_auth_cb]
    mov [rel _test_cfg + ws_upgrade_cfg.auth_cb], rax
    mov qword [rel _test_cfg + ws_upgrade_cfg.auth_ctx], 0xDEAD

    lea rdi, [rel _test_req]
    lea rsi, [rel _test_cfg]
    lea rdx, [rel _test_neg]
    call ws_upgrade_handshake
    ASSERT_EQ rax, AEGIS_ERR_AUTH
    mov rax, [rel _test_neg + ws_negotiated.status_code]
    ASSERT_EQ rax, HTTP_STATUS_UNAUTHORIZED
    FN_EPILOGUE 0

; ============================================================================
; Test 9: permessage-deflate Fallback & Error Response Builders
; ============================================================================
test_deflate_fallback_and_responses:
    FN_PROLOGUE 0
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_hdrs]
    mov rdx, HTTP_DEFAULT_HDR_CAP
    xor rcx, rcx
    call http_req_init
    lea rdi, [rel _test_req]
    lea rsi, [rel _req_deflate_fallback]
    mov rdx, _REQ_DEFLATE_FALLBACK_LEN
    call http_req_parse
    ASSERT_EQ rax, _REQ_DEFLATE_FALLBACK_LEN

    lea rdi, [rel _test_cfg]
    call http_upgrade_default_cfg
    lea rdi, [rel _test_req]
    lea rsi, [rel _test_cfg]
    lea rdx, [rel _test_neg]
    call ws_upgrade_handshake
    ASSERT_EQ rax, AEGIS_OK
    mov rax, [rel _test_neg + ws_negotiated.deflate_enabled]
    ASSERT_EQ rax, 1
    mov rax, [rel _test_neg + ws_negotiated.ext_header_len]
    ASSERT_EQ rax, 46
    lea rdi, [rel _test_neg + ws_negotiated.ext_header_buf]
    lea rsi, [rel _str_exp_ext_fb]
    ASSERT_MEM_EQ rdi, rsi, 46

    ; Error builders: 401, 405, 426, 431
    mov rdi, HTTP_REJ_AUTH_FAILED
    lea rsi, [rel _test_out_buf]
    mov rdx, 512
    call http_resp_build_401
    ASSERT_GE rax, 60
    lea rdi, [rel _test_out_buf]
    lea rsi, [rel _str_resp_401_pfx]
    ASSERT_MEM_EQ rdi, rsi, 27

    mov rdi, HTTP_REJ_METHOD
    lea rsi, [rel _test_out_buf]
    mov rdx, 512
    call http_resp_build_405
    ASSERT_GE rax, 60
    lea rdi, [rel _test_out_buf]
    lea rsi, [rel _str_resp_405_pfx]
    ASSERT_MEM_EQ rdi, rsi, 33

    mov rdi, HTTP_REJ_UNSUPPORTED_WS_VER
    lea rsi, [rel _test_out_buf]
    mov rdx, 512
    call http_resp_build_426
    ASSERT_GE rax, 60
    lea rdi, [rel _test_out_buf]
    lea rsi, [rel _str_resp_426_pfx]
    ASSERT_MEM_EQ rdi, rsi, 31

    mov rdi, HTTP_REJ_TOO_LARGE
    lea rsi, [rel _test_out_buf]
    mov rdx, 512
    call http_resp_build_431
    ASSERT_GE rax, 60
    lea rdi, [rel _test_out_buf]
    lea rsi, [rel _str_resp_431_pfx]
    ASSERT_MEM_EQ rdi, rsi, 46

    ; Ring write test
    lea rdi, [rel _test_ring]
    lea rsi, [rel _test_ring_buf]
    mov rdx, 1024
    xor rcx, rcx
    call aegis_ring_init
    lea rdi, [rel _test_neg]
    lea rsi, [rel _test_ring]
    lea rdx, [rel _test_scratch]
    mov rcx, 2048
    call http_resp_write_ring
    ASSERT_GE rax, 130
    mov r12, rax
    lea rdi, [rel _test_ring]
    call aegis_ring_avail_read
    ASSERT_EQ rax, r12
    FN_EPILOGUE 0

; ============================================================================
; Test 10: Callee-Saved Register Canary Check (rbx, rbp, r12..r15)
; ============================================================================
test_abi_callee_saved_canaries:
    FN_PROLOGUE 0
    mov rbx, 0x1122334455667788
    mov r12, 0x2233445566778899
    mov r13, 0x33445566778899AA
    mov r14, 0x445566778899AABB
    mov r15, 0x5566778899AABBCC
    push rbp

    lea rdi, [rel _test_req]
    lea rsi, [rel _test_hdrs]
    mov rdx, HTTP_DEFAULT_HDR_CAP
    xor rcx, rcx
    call http_req_init

    lea rdi, [rel _test_req]
    lea rsi, [rel _req_valid_full]
    mov rdx, _REQ_VALID_FULL_LEN
    call http_req_parse

    lea rdi, [rel _test_req]
    xor rsi, rsi
    lea rdx, [rel _test_neg]
    call ws_upgrade_handshake

    lea rdi, [rel _test_neg]
    lea rsi, [rel _test_out_buf]
    mov rdx, 2048
    call http_resp_build_101

    pop rcx
    ASSERT_EQ rcx, rbp
    ASSERT_EQ rbx, 0x1122334455667788
    ASSERT_EQ r12, 0x2233445566778899
    ASSERT_EQ r13, 0x33445566778899AA
    ASSERT_EQ r14, 0x445566778899AABB
    ASSERT_EQ r15, 0x5566778899AABBCC
    FN_EPILOGUE 0

; ============================================================================
; Entry Point: aegis_main
; ============================================================================
global aegis_main
aegis_main:
    FN_PROLOGUE 0
    TEST_SUITE_BEGIN "http_upgrade"
    TEST_RUN "info_and_defaults",             test_info_and_defaults
    TEST_RUN "rfc6455_accept_key",            test_rfc6455_accept_key
    TEST_RUN "base64_strict",                 test_base64_strict
    TEST_RUN "headers_and_tokens",            test_headers_and_tokens
    TEST_RUN "full_upgrade_and_101",          test_full_upgrade_and_101
    TEST_RUN "split_packet_and_ring",         test_split_packet_and_ring
    TEST_RUN "smuggling_rejections",          test_smuggling_rejections
    TEST_RUN "upgrade_rejections",            test_upgrade_rejections
    TEST_RUN "deflate_fallback_and_responses",test_deflate_fallback_and_responses
    TEST_RUN "abi_callee_saved_canaries",     test_abi_callee_saved_canaries
    TEST_SUITE_END
    FN_EPILOGUE 0
