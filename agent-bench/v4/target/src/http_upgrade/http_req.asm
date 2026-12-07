; ============================================================================
; http_upgrade/http_req.asm — Incremental HTTP/1.1 Request Parser & Anti-Smuggling
; ============================================================================
; Implements:
;   - http_req_init
;   - http_req_reset
;   - http_req_set_flags
;   - http_req_parse
;   - http_req_scan_ring
;
; Security & RFC 9110 / RFC 9112 Compliance:
;   - Enforces GET method (405 Method Not Allowed on other valid methods).
;   - Enforces HTTP/1.1 version and valid request-target with query splitting.
;   - Incremental \r\n\r\n header-block termination returning AEGIS_ERR_AGAIN
;     on split packets and AEGIS_ERR_TOO_LARGE (431) above max_header_bytes.
;   - Rejects request-smuggling vectors: NUL bytes, bare LF in strict mode,
;     obsolete line folding (obs-fold), whitespace before ':', duplicate
;     Content-Length, Transfer-Encoding + Content-Length, non-zero body, and
;     duplicate or missing Host headers.
; ============================================================================
default rel

%include "http_upgrade.inc"

section .rodata
_str_get:       db "GET", 0
_str_http11:    db "HTTP/1.1", 0
_hdr_host:      db "Host", 0
_hdr_upgrade:   db "Upgrade", 0
_hdr_conn:      db "Connection", 0
_hdr_cl:        db "Content-Length", 0
_hdr_te:        db "Transfer-Encoding", 0
_hdr_ws_key:    db "Sec-WebSocket-Key", 0
_hdr_ws_ver:    db "Sec-WebSocket-Version", 0
_hdr_ws_proto:  db "Sec-WebSocket-Protocol", 0
_hdr_ws_ext:    db "Sec-WebSocket-Extensions", 0
_hdr_origin:    db "Origin", 0
_hdr_auth:      db "Authorization", 0

; 256-byte RFC 9110 token character (tchar) lookup table:
; tchar = "!" / "#" / "$" / "%" / "&" / "'" / "*" / "+" / "-" / "." /
;         "^" / "_" / "`" / "|" / "~" / DIGIT / ALPHA
align 16
_tchar_table:
    ; 0x00..0x1F (control chars)
    times 32 db 0
    ; 0x20..0x2F: SP ! " # $ % & ' ( ) * + , - . /
    db 0, 1, 0, 1, 1, 1, 1, 1, 0, 0, 1, 1, 0, 1, 1, 0
    ; 0x30..0x3F: 0-9 : ; < = > ?
    times 10 db 1
    db 0, 0, 0, 0, 0, 0
    ; 0x40..0x4F: @ A-O
    db 0
    times 15 db 1
    ; 0x50..0x5F: P-Z [ \ ] ^ _
    times 11 db 1
    db 0, 0, 0, 1, 1
    ; 0x60..0x6F: ` a-o
    db 1
    times 15 db 1
    ; 0x70..0x7F: p-z { | } ~ DEL
    times 11 db 1
    db 0, 1, 0, 1, 0
    ; 0x80..0xFF (non-ASCII)
    times 128 db 0

section .text
global http_req_init
global http_req_reset
global http_req_set_flags
global http_req_parse
global http_req_scan_ring

; ============================================================================
; _req_fail(rdi=req*, rsi=rej_reason, rdx=http_status, rcx=err_code) -> rax
; Internal helper to record parser error state cleanly.
; ============================================================================
_req_fail:
    mov qword [rdi + http_req_view.state], HTTP_PARSE_ERROR
    mov [rdi + http_req_view.rej_reason], rsi
    mov [rdi + http_req_view.http_status_hint], rdx
    mov rax, rcx
    ret

; ============================================================================
; _req_reset_cached_indices(rdi=req*) -> void
; Internal helper to reset all cached header indices to HTTP_HDR_NONE (-1).
; ============================================================================
_req_reset_cached_indices:
    mov qword [rdi + http_req_view.upgrade_idx], HTTP_HDR_NONE
    mov qword [rdi + http_req_view.connection_idx], HTTP_HDR_NONE
    mov qword [rdi + http_req_view.ws_key_idx], HTTP_HDR_NONE
    mov qword [rdi + http_req_view.ws_ver_idx], HTTP_HDR_NONE
    mov qword [rdi + http_req_view.ws_proto_idx], HTTP_HDR_NONE
    mov qword [rdi + http_req_view.ws_ext_idx], HTTP_HDR_NONE
    mov qword [rdi + http_req_view.origin_idx], HTTP_HDR_NONE
    mov qword [rdi + http_req_view.auth_idx], HTTP_HDR_NONE
    ret

; ============================================================================
; http_req_init(rdi=req*, rsi=hdrs_ptr, rdx=hdr_cap, rcx=max_header_bytes)
; ----------------------------------------------------------------------------
; Purpose : Initialize an http_req_view with caller-owned header storage.
; Inputs  : rdi = http_req_view* req
;           rsi = http_hdr_entry* hdrs_ptr
;           rdx = hdr_cap (entries, > 0)
;           rcx = max_header_bytes (0 -> default 8192)
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (< 0).
; Clobbers: rax, rcx, rdx, rsi, rdi.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_req_init:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval

    test rcx, rcx
    jnz .check_max
    mov rcx, HTTP_DEFAULT_MAX_HEADER_BYTES
.check_max:
    cmp rcx, HTTP_MIN_MAX_HEADER_BYTES
    jb .inval
    cmp rcx, HTTP_HARD_MAX_HEADER_BYTES
    ja .inval

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx

    xor rsi, rsi
    mov rdx, HTTP_REQ_VIEW_SIZE
    call aegis_memset

    mov [r12 + http_req_view.hdrs_ptr], r13
    mov [r12 + http_req_view.hdr_cap], r14
    mov [r12 + http_req_view.max_header_bytes], r15
    mov qword [r12 + http_req_view.flags], HTTP_DEFAULT_FLAGS
    mov qword [r12 + http_req_view.state], HTTP_PARSE_INIT
    mov rdi, r12
    call _req_reset_cached_indices

    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; http_req_reset(rdi=req*) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; ----------------------------------------------------------------------------
; Purpose : Reset parser state for reuse while keeping hdrs_ptr/cap/flags.
; Inputs  : rdi = http_req_view* req
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (< 0).
; Clobbers: rax, rcx, rdx, rsi, rdi.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_req_reset:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval

    mov r12, rdi
    mov r13, [r12 + http_req_view.hdrs_ptr]
    mov r14, [r12 + http_req_view.hdr_cap]
    mov r15, [r12 + http_req_view.max_header_bytes]
    mov rbx, [r12 + http_req_view.flags]

    xor rsi, rsi
    mov rdx, HTTP_REQ_VIEW_SIZE
    call aegis_memset

    mov [r12 + http_req_view.hdrs_ptr], r13
    mov [r12 + http_req_view.hdr_cap], r14
    mov [r12 + http_req_view.max_header_bytes], r15
    mov [r12 + http_req_view.flags], rbx
    mov qword [r12 + http_req_view.state], HTTP_PARSE_INIT
    mov rdi, r12
    call _req_reset_cached_indices

    xor rax, rax
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; http_req_set_flags(rdi=req*, rsi=flags) -> rax = AEGIS_OK or AEGIS_ERR_INVAL
; ----------------------------------------------------------------------------
; Purpose : Configure parser policy flags (HTTP_FLAG_*).
; Inputs  : rdi = http_req_view* req, rsi = flags bitmask.
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_INVAL (< 0).
; Clobbers: rax.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_req_set_flags:
    test rdi, rdi
    jz .inval
    mov [rdi + http_req_view.flags], rsi
    xor rax, rax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; _req_scan_eoh(rdi=req*, rsi=buf, rdx=len) -> rax = 0 (found) / AGAIN / ERR
; Internal incremental \r\n\r\n scanner with NUL & bare-LF checks.
; ============================================================================
_req_scan_eoh:
    FN_PROLOGUE 0
    mov r12, rdi                ; req*
    mov r13, rsi                ; buf
    mov r14, rdx                ; len

    ; If caller provided a new buffer pointer, restart incremental scan from 0
    cmp r13, [r12 + http_req_view.raw_buf_ptr]
    je .same_buf
    mov [r12 + http_req_view.raw_buf_ptr], r13
    mov qword [r12 + http_req_view.scan_pos], 0
    mov qword [r12 + http_req_view.crlf_state], 0
    mov qword [r12 + http_req_view.req_line_end_off], 0
    mov qword [r12 + http_req_view.header_end_off], 0
.same_buf:
    mov r8, [r12 + http_req_view.max_header_bytes]
    mov r9, r14
    cmp r9, r8
    cmova r9, r8                ; scan_limit = min(len, max_header_bytes)

    mov rcx, [r12 + http_req_view.scan_pos]
    mov r10, [r12 + http_req_view.crlf_state]
    mov r11, [r12 + http_req_view.flags]
    and r11, HTTP_FLAG_STRICT_CRLF

.scan_loop:
    cmp rcx, r9
    jae .not_found_yet
    movzx eax, byte [r13 + rcx]
    test al, al
    jz .err_nul

    cmp al, 13                  ; '\r'
    je .got_cr
    cmp al, 10                  ; '\n'
    je .got_lf
    xor r10, r10                ; reset crlf_state
    inc rcx
    jmp .scan_loop

.got_cr:
    cmp r10, 2
    je .cr_to_3
    mov r10, 1
    inc rcx
    jmp .scan_loop
.cr_to_3:
    mov r10, 3
    inc rcx
    jmp .scan_loop

.got_lf:
    cmp r10, 1
    je .lf_from_1
    cmp r10, 3
    je .lf_from_3
    ; Bare LF without preceding CR
    test r11, r11
    jnz .err_bare_lf
    ; Non-strict mode: treat bare LF as line ending if preceded by LF
    cmp r10, 2
    je .lf_from_3
    mov r10, 2
    cmp qword [r12 + http_req_view.req_line_end_off], 0
    jne .non_strict_next
    lea rax, [rcx + 1]
    mov [r12 + http_req_view.req_line_end_off], rax
.non_strict_next:
    inc rcx
    jmp .scan_loop

.lf_from_1:
    mov r10, 2
    cmp qword [r12 + http_req_view.req_line_end_off], 0
    jne .next_after_lf1
    lea rax, [rcx + 1]
    mov [r12 + http_req_view.req_line_end_off], rax
.next_after_lf1:
    inc rcx
    jmp .scan_loop

.lf_from_3:
    lea rax, [rcx + 1]
    mov [r12 + http_req_view.scan_pos], rax
    mov qword [r12 + http_req_view.crlf_state], 4
    mov [r12 + http_req_view.header_end_off], rax
    xor rax, rax
    FN_EPILOGUE 0

.not_found_yet:
    mov [r12 + http_req_view.scan_pos], rcx
    mov [r12 + http_req_view.crlf_state], r10
    cmp r14, r8
    jae .err_too_large
    mov qword [r12 + http_req_view.state], HTTP_PARSE_SCANNING
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 0

.err_nul:
    mov rdi, r12
    mov rsi, HTTP_REJ_NUL_BYTE
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_bare_lf:
    mov rdi, r12
    mov rsi, HTTP_REJ_BARE_LF
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_too_large:
    mov rdi, r12
    mov rsi, HTTP_REJ_TOO_LARGE
    mov rdx, HTTP_STATUS_HDR_FIELDS_LARGE
    mov rcx, AEGIS_ERR_TOO_LARGE
    call _req_fail
    FN_EPILOGUE 0

; ============================================================================
; _req_parse_request_line(rdi=req*, rsi=buf) -> rax = AEGIS_OK or err
; Parses "METHOD SP request-target SP HTTP/1.1" and splits path?query.
; ============================================================================
_req_parse_request_line:
    FN_PROLOGUE 0
    mov r12, rdi                ; req*
    mov r13, rsi                ; buf

    mov r14, [r12 + http_req_view.req_line_end_off]
    ; Strip trailing \r\n (or \n in non-strict mode)
    cmp r14, 1
    jb .err_req_line
    cmp byte [r13 + r14 - 1], 10
    jne .err_req_line
    dec r14
    test r14, r14
    jz .err_req_line
    cmp byte [r13 + r14 - 1], 13
    jne .line_len_ready
    dec r14
.line_len_ready:
    test r14, r14
    jz .err_req_line
    cmp r14, HTTP_MAX_REQUEST_LINE_BYTES
    ja .err_too_large

    ; 1. Find first SP (' ') -> method
    xor rcx, rcx
.find_sp1:
    cmp rcx, r14
    jae .err_req_line
    mov al, [r13 + rcx]
    cmp al, ' '
    je .got_sp1
    ; Method characters must be valid tchars
    lea r8, [rel _tchar_table]
    movzx eax, al
    cmp byte [r8 + rax], 0
    je .err_req_line
    inc rcx
    jmp .find_sp1

.got_sp1:
    test rcx, rcx
    jz .err_req_line
    mov [r12 + http_req_view.method_ptr], r13
    mov [r12 + http_req_view.method_len], rcx

    ; Enforce exact "GET"
    cmp rcx, 3
    jne .err_method
    cmp word [r13], 'GE'
    jne .err_method
    cmp byte [r13 + 2], 'T'
    jne .err_method

    ; 2. Find second SP (' ') -> request-target
    inc rcx
    mov r15, rcx                ; target_start
.find_sp2:
    cmp rcx, r14
    jae .err_req_line
    movzx eax, byte [r13 + rcx]
    cmp al, ' '
    je .got_sp2
    ; Reject control chars, space, DEL, and '#' fragment in target
    cmp al, 0x20
    jbe .err_target
    cmp al, 0x7F
    je .err_target
    cmp al, '#'
    je .err_target
    inc rcx
    jmp .find_sp2

.got_sp2:
    mov rbx, rcx
    sub rbx, r15                ; target_len
    test rbx, rbx
    jz .err_target

    lea r8, [r13 + r15]         ; target_ptr
    mov [r12 + http_req_view.target_ptr], r8
    mov [r12 + http_req_view.target_len], rbx

    ; Validate target starts with '/' or absolute-form scheme if allowed
    cmp byte [r8], '/'
    je .split_query
    mov rax, [r12 + http_req_view.flags]
    test rax, HTTP_FLAG_ALLOW_ABS_TARGET
    jz .err_target
    ; Check "http://" / "https://" / "ws://" / "wss://" (simple "://" scan)
    xor r9, r9
.scan_scheme:
    cmp r9, rbx
    jae .err_target
    cmp byte [r8 + r9], ':'
    je .check_slashes
    inc r9
    jmp .scan_scheme
.check_slashes:
    test r9, r9
    jz .err_target
    lea r10, [r9 + 3]
    cmp r10, rbx
    jae .err_target
    cmp byte [r8 + r9 + 1], '/'
    jne .err_target
    cmp byte [r8 + r9 + 2], '/'
    jne .err_target

.split_query:
    ; Scan target for '?' to split path and query
    xor r9, r9
.q_loop:
    cmp r9, rbx
    jae .no_query
    cmp byte [r8 + r9], '?'
    je .has_query
    inc r9
    jmp .q_loop
.has_query:
    mov [r12 + http_req_view.path_ptr], r8
    mov [r12 + http_req_view.path_len], r9
    lea r10, [r8 + r9 + 1]
    mov r11, rbx
    sub r11, r9
    dec r11
    mov [r12 + http_req_view.query_ptr], r10
    mov [r12 + http_req_view.query_len], r11
    jmp .parse_version
.no_query:
    mov [r12 + http_req_view.path_ptr], r8
    mov [r12 + http_req_view.path_len], rbx
    mov qword [r12 + http_req_view.query_ptr], 0
    mov qword [r12 + http_req_view.query_len], 0

.parse_version:
    ; 3. Remainder after second SP is HTTP version
    inc rcx
    mov r9, r14
    sub r9, rcx                 ; version_len
    lea r8, [r13 + rcx]         ; version_ptr
    mov [r12 + http_req_view.version_ptr], r8
    mov [r12 + http_req_view.version_len], r9

    cmp r9, 8
    jne .err_version
    ; Check "HTTP/1.1"
    mov eax, [r8]
    cmp eax, 0x50545448         ; "HTTP" little-endian
    jne .err_req_line
    mov eax, [r8 + 4]
    cmp eax, 0x312E312F         ; "/1.1" little-endian
    jne .err_version

    xor rax, rax
    FN_EPILOGUE 0

.err_req_line:
    mov rdi, r12
    mov rsi, HTTP_REJ_REQ_LINE
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_method:
    mov rdi, r12
    mov rsi, HTTP_REJ_METHOD
    mov rdx, HTTP_STATUS_METHOD_NOT_ALLOWED
    mov rcx, AEGIS_ERR_UNSUPPORTED
    call _req_fail
    FN_EPILOGUE 0

.err_target:
    mov rdi, r12
    mov rsi, HTTP_REJ_TARGET
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_version:
    mov rdi, r12
    mov rsi, HTTP_REJ_VERSION
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_too_large:
    mov rdi, r12
    mov rsi, HTTP_REJ_TOO_LARGE
    mov rdx, HTTP_STATUS_HDR_FIELDS_LARGE
    mov rcx, AEGIS_ERR_TOO_LARGE
    call _req_fail
    FN_EPILOGUE 0

; ============================================================================
; _req_parse_u64_strict(rdi=ptr, rsi=len) -> rax = value (>= 0) or -1
; Parses non-empty ASCII decimal digits without overflow.
; ============================================================================
_req_parse_u64_strict:
    test rsi, rsi
    jz .bad
    xor rax, rax
    xor rcx, rcx
    mov r9, 0x1999999999999999  ; floor(2^63 / 10)
.loop:
    cmp rcx, rsi
    jae .ok
    movzx r8d, byte [rdi + rcx]
    sub r8d, '0'
    cmp r8d, 9
    ja .bad
    cmp rax, r9
    ja .bad
    imul rax, rax, 10
    add rax, r8
    jc .bad
    test rax, rax
    js .bad
    inc rcx
    jmp .loop
.ok:
    ret
.bad:
    mov rax, -1
    ret

; ============================================================================
; _req_classify_header(rdi=req*, rsi=hdr_idx, rdx=entry*) -> rax = 0 or err
; Classifies standard headers, caches indices, and checks smuggling vectors.
; ============================================================================
_req_classify_header:
    FN_PROLOGUE 0
    mov r12, rdi                ; req*
    mov r13, rsi                ; hdr_idx
    mov r14, rdx                ; entry*
    mov r15, [r14 + http_hdr_entry.name_ptr]
    mov rbx, [r14 + http_hdr_entry.name_len]

    ; Check "Host" (len 4)
    cmp rbx, 4
    jne .chk_upgrade
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_host]
    mov rcx, 4
    call http_slice_eq_ci
    test rax, rax
    jz .chk_upgrade
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_HOST
    inc qword [r12 + http_req_view.host_count]
    cmp qword [r12 + http_req_view.host_count], 1
    ja .err_dup_host
    xor rax, rax
    FN_EPILOGUE 0

.chk_upgrade:
    cmp rbx, 7
    jne .chk_conn
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_upgrade]
    mov rcx, 7
    call http_slice_eq_ci
    test rax, rax
    jz .chk_conn
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_UPGRADE
    cmp qword [r12 + http_req_view.upgrade_idx], HTTP_HDR_NONE
    jne .done_ok
    mov [r12 + http_req_view.upgrade_idx], r13
    jmp .done_ok

.chk_conn:
    cmp rbx, 10
    jne .chk_cl
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_conn]
    mov rcx, 10
    call http_slice_eq_ci
    test rax, rax
    jz .chk_cl
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_CONNECTION
    cmp qword [r12 + http_req_view.connection_idx], HTTP_HDR_NONE
    jne .done_ok
    mov [r12 + http_req_view.connection_idx], r13
    jmp .done_ok

.chk_cl:
    cmp rbx, 14
    jne .chk_te
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_cl]
    mov rcx, 14
    call http_slice_eq_ci
    test rax, rax
    jz .chk_te
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_SMUGGLE_CL
    inc qword [r12 + http_req_view.cl_count]
    cmp qword [r12 + http_req_view.cl_count], 1
    ja .err_dup_cl
    cmp qword [r12 + http_req_view.has_te], 0
    jne .err_te_cl
    mov rdi, [r14 + http_hdr_entry.val_ptr]
    mov rsi, [r14 + http_hdr_entry.val_len]
    call _req_parse_u64_strict
    test rax, rax
    js .err_bad_cl
    mov [r12 + http_req_view.content_length], rax
    jmp .done_ok

.chk_te:
    cmp rbx, 17
    jne .chk_ws_key
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_te]
    mov rcx, 17
    call http_slice_eq_ci
    test rax, rax
    jz .chk_ws_key
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_SMUGGLE_TE
    mov qword [r12 + http_req_view.has_te], 1
    cmp qword [r12 + http_req_view.cl_count], 0
    jne .err_te_cl
    jmp .done_ok

.chk_ws_key:
    cmp rbx, 17
    jne .chk_ws_ver
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_ws_key]
    mov rcx, 17
    call http_slice_eq_ci
    test rax, rax
    jz .chk_ws_ver
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_WS_KEY
    cmp qword [r12 + http_req_view.ws_key_idx], HTTP_HDR_NONE
    jne .done_ok
    mov [r12 + http_req_view.ws_key_idx], r13
    jmp .done_ok

.chk_ws_ver:
    cmp rbx, 21
    jne .chk_ws_proto
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_ws_ver]
    mov rcx, 21
    call http_slice_eq_ci
    test rax, rax
    jz .chk_ws_proto
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_WS_VER
    cmp qword [r12 + http_req_view.ws_ver_idx], HTTP_HDR_NONE
    jne .done_ok
    mov [r12 + http_req_view.ws_ver_idx], r13
    jmp .done_ok

.chk_ws_proto:
    cmp rbx, 22
    jne .chk_ws_ext
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_ws_proto]
    mov rcx, 22
    call http_slice_eq_ci
    test rax, rax
    jz .chk_ws_ext
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_WS_PROTO
    cmp qword [r12 + http_req_view.ws_proto_idx], HTTP_HDR_NONE
    jne .done_ok
    mov [r12 + http_req_view.ws_proto_idx], r13
    jmp .done_ok

.chk_ws_ext:
    cmp rbx, 24
    jne .chk_origin
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_ws_ext]
    mov rcx, 24
    call http_slice_eq_ci
    test rax, rax
    jz .chk_origin
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_WS_EXT
    cmp qword [r12 + http_req_view.ws_ext_idx], HTTP_HDR_NONE
    jne .done_ok
    mov [r12 + http_req_view.ws_ext_idx], r13
    jmp .done_ok

.chk_origin:
    cmp rbx, 6
    jne .chk_auth
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_origin]
    mov rcx, 6
    call http_slice_eq_ci
    test rax, rax
    jz .chk_auth
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_ORIGIN
    cmp qword [r12 + http_req_view.origin_idx], HTTP_HDR_NONE
    jne .done_ok
    mov [r12 + http_req_view.origin_idx], r13
    jmp .done_ok

.chk_auth:
    cmp rbx, 13
    jne .done_ok
    mov rdi, r15
    mov rsi, rbx
    lea rdx, [rel _hdr_auth]
    mov rcx, 13
    call http_slice_eq_ci
    test rax, rax
    jz .done_ok
    or qword [r14 + http_hdr_entry.flags], HTTP_HDR_FLAG_STD_AUTH
    cmp qword [r12 + http_req_view.auth_idx], HTTP_HDR_NONE
    jne .done_ok
    mov [r12 + http_req_view.auth_idx], r13

.done_ok:
    xor rax, rax
    FN_EPILOGUE 0

.err_dup_host:
    mov rdi, r12
    mov rsi, HTTP_REJ_DUP_HOST
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_dup_cl:
    mov rdi, r12
    mov rsi, HTTP_REJ_DUP_CL
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_te_cl:
    mov rdi, r12
    mov rsi, HTTP_REJ_TE_CL
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_bad_cl:
    mov rdi, r12
    mov rsi, HTTP_REJ_BAD_CL
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

; ============================================================================
; _req_parse_headers(rdi=req*, rsi=buf) -> rax = AEGIS_OK or err
; Parses all header lines after req_line_end_off up to header_end_off - 2.
; ============================================================================
_req_parse_headers:
    FN_PROLOGUE 0
    mov r12, rdi                ; req*
    mov r13, rsi                ; buf
    mov r14, [r12 + http_req_view.req_line_end_off]
    mov r15, [r12 + http_req_view.header_end_off]

    ; Compute limit before final empty line (\r\n)
    cmp r15, 2
    jb .post_checks
    sub r15, 2
    cmp r14, r15
    jae .post_checks

.hdr_line_loop:
    cmp r14, r15
    jae .post_checks

    ; Find end of current line (\n)
    mov rcx, r14
.find_eol:
    cmp rcx, r15
    jae .eol_found
    cmp byte [r13 + rcx], 10
    je .eol_found
    inc rcx
    jmp .find_eol

.eol_found:
    ; line_end_raw = rcx; strip trailing '\r' if present
    mov rbx, rcx
    cmp rbx, r14
    jbe .empty_line_check
    cmp byte [r13 + rbx - 1], 13
    jne .empty_line_check
    dec rbx
.empty_line_check:
    ; Empty line before final CRLF means end of headers
    cmp rbx, r14
    je .post_checks

    ; Next line starts at rcx + 1
    lea r9, [rcx + 1]

    ; Reject obs-fold: line starts with SP or HTAB
    mov al, [r13 + r14]
    cmp al, ' '
    je .err_obs_fold
    cmp al, 9
    je .err_obs_fold

    ; Scan header name until ':' and validate tchars (rejects space before ':')
    mov r8, r14                 ; name_start
    lea r10, [rel _tchar_table]
.find_colon:
    cmp r8, rbx
    jae .err_bad_name
    movzx eax, byte [r13 + r8]
    cmp al, ':'
    je .got_colon
    cmp byte [r10 + rax], 0
    je .err_bad_name
    inc r8
    jmp .find_colon

.got_colon:
    mov r10, r8
    sub r10, r14                ; name_len
    test r10, r10
    jz .err_bad_name

    ; Validate header value [r8+1 .. rbx] for illegal CTLs (<0x20 except \t, or 0x7F)
    lea r11, [r8 + 1]           ; val_start
.val_scan:
    cmp r11, rbx
    jae .val_trim
    movzx eax, byte [r13 + r11]
    cmp al, 9                   ; '\t' allowed
    je .val_char_ok
    cmp al, 0x20
    jb .err_bad_val
    cmp al, 0x7F
    je .err_bad_val
.val_char_ok:
    inc r11
    jmp .val_scan

.val_trim:
    ; Trim OWS around value [r8+1 .. rbx]
    lea rdi, [r13 + r8 + 1]
    mov rsi, rbx
    sub rsi, r8
    dec rsi
    push r9
    push r10
    call http_trim_ows          ; rax = trimmed_ptr, rdx = trimmed_len
    pop r10
    pop r9

    ; Check header capacity
    mov rcx, [r12 + http_req_view.hdr_count]
    cmp rcx, [r12 + http_req_view.hdr_cap]
    jae .err_too_many

    ; Store http_hdr_entry (40 bytes = index * 40)
    imul r11, rcx, HTTP_HDR_ENTRY_SIZE
    add r11, [r12 + http_req_view.hdrs_ptr]
    lea r8, [r13 + r14]         ; name_ptr
    mov [r11 + http_hdr_entry.name_ptr], r8
    mov [r11 + http_hdr_entry.name_len], r10
    mov [r11 + http_hdr_entry.val_ptr], rax
    mov [r11 + http_hdr_entry.val_len], rdx
    mov qword [r11 + http_hdr_entry.flags], HTTP_HDR_FLAG_NONE

    inc qword [r12 + http_req_view.hdr_count]

    ; Classify header & run smuggling checks
    push r9
    mov rdi, r12
    mov rsi, rcx
    mov rdx, r11
    call _req_classify_header
    pop r9
    test rax, rax
    js .fail_propagated

    mov r14, r9
    jmp .hdr_line_loop

.post_checks:
    mov rax, [r12 + http_req_view.flags]
    test rax, HTTP_FLAG_REQUIRE_HOST
    jz .chk_body_smuggle
    cmp qword [r12 + http_req_view.host_count], 0
    je .err_missing_host

.chk_body_smuggle:
    cmp qword [r12 + http_req_view.cl_count], 0
    je .chk_te_present
    cmp qword [r12 + http_req_view.content_length], 0
    jne .err_body_not_allowed

.chk_te_present:
    cmp qword [r12 + http_req_view.has_te], 0
    jne .err_bad_te

    xor rax, rax
    FN_EPILOGUE 0

.fail_propagated:
    FN_EPILOGUE 0

.err_obs_fold:
    mov rdi, r12
    mov rsi, HTTP_REJ_OBS_FOLD
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_bad_name:
    mov rdi, r12
    mov rsi, HTTP_REJ_BAD_HDR_NAME
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_bad_val:
    mov rdi, r12
    mov rsi, HTTP_REJ_BAD_HDR_VAL
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_too_many:
    mov rdi, r12
    mov rsi, HTTP_REJ_TOO_MANY_HDRS
    mov rdx, HTTP_STATUS_HDR_FIELDS_LARGE
    mov rcx, AEGIS_ERR_TOO_LARGE
    call _req_fail
    FN_EPILOGUE 0

.err_missing_host:
    mov rdi, r12
    mov rsi, HTTP_REJ_MISSING_HOST
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_body_not_allowed:
    mov rdi, r12
    mov rsi, HTTP_REJ_BODY_NOT_ALLOWED
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

.err_bad_te:
    mov rdi, r12
    mov rsi, HTTP_REJ_BAD_TE
    mov rdx, HTTP_STATUS_BAD_REQUEST
    mov rcx, AEGIS_ERR_PROTOCOL
    call _req_fail
    FN_EPILOGUE 0

; ============================================================================
; http_req_parse(rdi=req*, rsi=buf, rdx=len) -> rax = header_end_off or err
; ----------------------------------------------------------------------------
; Purpose : Incrementally scan and parse an HTTP/1.1 request header block.
; Inputs  : rdi = initialized http_req_view* req
;           rsi = const uint8_t* buf
;           rdx = byte length currently available in buf
; Return  : rax > 0 : byte offset immediately after \r\n\r\n (HTTP_PARSE_DONE)
;           rax = AEGIS_ERR_AGAIN (-3) : incomplete header block
;           rax < 0 : protocol/size/argument error (rej_reason & hint populated)
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_req_parse:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    cmp qword [rdi + http_req_view.hdrs_ptr], 0
    je .inval
    test rdx, rdx
    jz .empty_buf
    test rsi, rsi
    jz .inval
.empty_buf:
    mov rax, [rdi + http_req_view.state]
    cmp rax, HTTP_PARSE_DONE
    je .already_done
    cmp rax, HTTP_PARSE_ERROR
    je .bad_state

    mov r12, rdi
    mov r13, rsi
    mov r14, rdx

    call _req_scan_eoh
    test rax, rax
    jnz .done                   ; AEGIS_ERR_AGAIN or error

    mov rdi, r12
    mov rsi, r13
    call _req_parse_request_line
    test rax, rax
    js .done

    mov rdi, r12
    mov rsi, r13
    call _req_parse_headers
    test rax, rax
    js .done

    mov qword [r12 + http_req_view.state], HTTP_PARSE_DONE
    mov qword [r12 + http_req_view.rej_reason], HTTP_REJ_NONE
    mov qword [r12 + http_req_view.http_status_hint], 0
    mov rax, [r12 + http_req_view.header_end_off]
.done:
    FN_EPILOGUE 0
.already_done:
    mov rax, [rdi + http_req_view.header_end_off]
    FN_EPILOGUE 0
.bad_state:
    mov rax, AEGIS_ERR_BAD_STATE
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; http_req_scan_ring(rdi=req*, rsi=ring*, rdx=scratch_buf, rcx=scratch_cap)
; ----------------------------------------------------------------------------
; Purpose : Peek available bytes from aegis_ring into scratch_buf and parse.
; Inputs  : rdi = http_req_view* req
;           rsi = aegis_ring* ring
;           rdx = uint8_t* scratch_buf
;           rcx = scratch_cap
; Return  : rax > 0 : header_end_off (caller may aegis_ring_consume rax bytes)
;           rax < 0 : AEGIS_ERR_AGAIN, AEGIS_ERR_TOO_LARGE, or error code.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_req_scan_ring:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi                ; req*
    mov r13, rsi                ; ring*
    mov r14, rdx                ; scratch_buf
    mov r15, rcx                ; scratch_cap

    mov rdi, r13
    call aegis_ring_avail_read
    test rax, rax
    jz .need_more

    mov rdx, rax
    cmp rdx, r15
    cmova rdx, r15              ; peek_len = min(avail, scratch_cap)
    mov rdi, r13
    mov rsi, r14
    xor rcx, rcx                ; offset = 0
    call aegis_ring_peek
    test rax, rax
    js .done

    mov rdi, r12
    mov rsi, r14
    mov rdx, rax
    call http_req_parse
.done:
    FN_EPILOGUE 0
.need_more:
    mov rax, AEGIS_ERR_AGAIN
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
