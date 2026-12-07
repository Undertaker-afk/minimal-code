; ============================================================================
; http_upgrade/http_headers.asm — Header Lookup, SSE2 CI Match & Token List
; ============================================================================
; Implements:
;   - http_ascii_tolower
;   - http_slice_eq
;   - http_slice_eq_ci          (SSE2 16-byte fast path + scalar tail)
;   - http_trim_ows
;   - http_hdr_find
;   - http_hdr_find_next
;   - http_hdr_count
;   - http_token_list_iter
;   - http_token_list_contains_ci
;   - http_ws_validate_key
;   - http_ws_validate_version
;   - http_validate_upgrade_headers
; ============================================================================
default rel

%include "http_upgrade.inc"

section .rodata
align 16
_sse_40:        times 16 db 0x40        ; 'A' - 1
_sse_5b:        times 16 db 0x5B        ; 'Z' + 1
_sse_20:        times 16 db 0x20        ; ASCII case bit

_tok_websocket: db "websocket", 0
_tok_upgrade:   db "Upgrade", 0
_str_hdr_upgr:  db "Upgrade", 0
_str_hdr_conn:  db "Connection", 0
_str_hdr_orig:  db "Origin", 0
_str_hdr_auth:  db "Authorization", 0
_str_ver_13:    db "13", 0

section .text
global http_ascii_tolower
global http_slice_eq
global http_slice_eq_ci
global http_trim_ows
global http_hdr_find
global http_hdr_find_next
global http_hdr_count
global http_token_list_iter
global http_token_list_contains_ci
global http_ws_validate_key
global http_ws_validate_version
global http_validate_upgrade_headers

; ============================================================================
; http_ascii_tolower(rdi=byte_val) -> rax = lowercase ASCII byte
; ----------------------------------------------------------------------------
; Purpose : Convert ASCII 'A'..'Z' to 'a'..'z' branchlessly.
; Inputs  : rdi = byte value (low 8 bits used).
; Return  : rax = zero-extended lowercase byte.
; Clobbers: rax, rcx.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_ascii_tolower:
    movzx eax, dil
    lea ecx, [eax - 'A']
    cmp ecx, 25
    lea ecx, [eax + 0x20]
    cmovbe eax, ecx
    ret

; ============================================================================
; http_slice_eq(rdi=ptr1, rsi=len1, rdx=ptr2, rcx=len2) -> rax = 1 or 0
; ----------------------------------------------------------------------------
; Purpose : Exact byte-slice equality with SSE2 16-byte fast path.
; Inputs  : rdi=ptr1, rsi=len1, rdx=ptr2, rcx=len2.
; Return  : rax = 1 if equal, 0 if not equal.
; Clobbers: rax, rcx, rdx, rdi, rsi, r8, xmm0, xmm1.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_slice_eq:
    cmp rsi, rcx
    jne .not_eq
    test rsi, rsi
    jz .eq
    cmp rdi, rdx
    je .eq
    test rdi, rdi
    jz .not_eq
    test rdx, rdx
    jz .not_eq

    mov r8, rsi
    shr r8, 4                   ; 16-byte chunks
    jz .tail
.sse_loop:
    movdqu xmm0, [rdi]
    movdqu xmm1, [rdx]
    pcmpeqb xmm0, xmm1
    pmovmskb eax, xmm0
    cmp eax, 0xFFFF
    jne .not_eq
    add rdi, 16
    add rdx, 16
    dec r8
    jnz .sse_loop

.tail:
    and rsi, 15
    jz .eq
.scalar_loop:
    mov al, [rdi]
    cmp al, [rdx]
    jne .not_eq
    inc rdi
    inc rdx
    dec rsi
    jnz .scalar_loop
.eq:
    mov rax, 1
    ret
.not_eq:
    xor rax, rax
    ret

; ============================================================================
; http_slice_eq_ci(rdi=ptr1, rsi=len1, rdx=ptr2, rcx=len2) -> rax = 1 or 0
; ----------------------------------------------------------------------------
; Purpose : Case-insensitive ASCII byte-slice equality (SSE2 + scalar tail).
; Inputs  : rdi=ptr1, rsi=len1, rdx=ptr2, rcx=len2.
; Return  : rax = 1 if ASCII case-insensitively equal, 0 otherwise.
; Clobbers: rax, rcx, rdx, rdi, rsi, r8, r9, xmm0..xmm5.
; Stack   : 0 bytes (leaf, only xmm0..xmm5 used -> Win64 safe).
; ============================================================================
http_slice_eq_ci:
    cmp rsi, rcx
    jne .not_eq
    test rsi, rsi
    jz .eq
    cmp rdi, rdx
    je .eq
    test rdi, rdi
    jz .not_eq
    test rdx, rdx
    jz .not_eq

    mov r8, rsi
    shr r8, 4
    jz .tail

    movdqa xmm3, [rel _sse_40]
    movdqa xmm4, [rel _sse_5b]
    movdqa xmm5, [rel _sse_20]

.sse_loop:
    movdqu xmm0, [rdi]
    movdqu xmm1, [rdx]

    ; Lowercase xmm0: mask = (xmm0 > 0x40) & (0x5B > xmm0)
    movdqa xmm2, xmm0
    pcmpgtb xmm2, xmm3          ; xmm0 > 0x40
    movdqa xmm5, xmm4
    pcmpgtb xmm5, xmm0          ; 0x5B > xmm0
    pand xmm2, xmm5
    pand xmm2, [rel _sse_20]
    por xmm0, xmm2

    ; Lowercase xmm1
    movdqa xmm2, xmm1
    pcmpgtb xmm2, xmm3          ; xmm1 > 0x40
    movdqa xmm5, xmm4
    pcmpgtb xmm5, xmm1          ; 0x5B > xmm1
    pand xmm2, xmm5
    pand xmm2, [rel _sse_20]
    por xmm1, xmm2

    pcmpeqb xmm0, xmm1
    pmovmskb eax, xmm0
    cmp eax, 0xFFFF
    jne .not_eq

    add rdi, 16
    add rdx, 16
    dec r8
    jnz .sse_loop

.tail:
    and rsi, 15
    jz .eq
.scalar_loop:
    movzx eax, byte [rdi]
    lea r9d, [eax - 'A']
    cmp r9d, 25
    lea r9d, [eax + 0x20]
    cmovbe eax, r9d

    movzx ecx, byte [rdx]
    lea r9d, [ecx - 'A']
    cmp r9d, 25
    lea r9d, [ecx + 0x20]
    cmovbe ecx, r9d

    cmp al, cl
    jne .not_eq
    inc rdi
    inc rdx
    dec rsi
    jnz .scalar_loop
.eq:
    mov rax, 1
    ret
.not_eq:
    xor rax, rax
    ret

; ============================================================================
; http_trim_ows(rdi=ptr, rsi=len) -> rax = trimmed_ptr, rdx = trimmed_len
; ----------------------------------------------------------------------------
; Purpose : Trim leading and trailing RFC 9110 OWS (' ' and '\t').
; Inputs  : rdi = pointer to bytes, rsi = byte length.
; Return  : rax = pointer to first non-OWS byte (or rdi if empty),
;           rdx = trimmed byte length.
; Clobbers: rax, rdx, rcx.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_trim_ows:
    mov rax, rdi
    mov rdx, rsi
    test rdx, rdx
    jz .done
    test rax, rax
    jz .zero

.lead_loop:
    test rdx, rdx
    jz .done
    mov cl, [rax]
    cmp cl, ' '
    je .lead_adv
    cmp cl, 9
    jne .trail_loop
.lead_adv:
    inc rax
    dec rdx
    jmp .lead_loop

.trail_loop:
    test rdx, rdx
    jz .done
    mov cl, [rax + rdx - 1]
    cmp cl, ' '
    je .trail_dec
    cmp cl, 9
    jne .done
.trail_dec:
    dec rdx
    jmp .trail_loop

.zero:
    xor rdx, rdx
.done:
    ret

; ============================================================================
; http_hdr_find_next(rdi=req*, rsi=name_ptr, rdx=name_len, rcx=start_idx)
; ----------------------------------------------------------------------------
; Purpose : Find next header matching name (case-insensitive) from start_idx.
; Inputs  : rdi = http_req_view* req
;           rsi = name_ptr
;           rdx = name_len
;           rcx = start_idx (0-based)
; Return  : rax = matching header index (>= 0) or HTTP_HDR_NONE (-1).
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11, xmm0..xmm5.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_hdr_find_next:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .not_found
    test rsi, rsi
    jz .not_found
    test rdx, rdx
    jz .not_found

    mov r12, [rdi + http_req_view.hdrs_ptr]
    test r12, r12
    jz .not_found
    mov r13, [rdi + http_req_view.hdr_count]
    mov r14, rsi                ; name_ptr
    mov r15, rdx                ; name_len
    mov rbx, rcx                ; i = start_idx

.loop:
    cmp rbx, r13
    jae .not_found
    imul rax, rbx, HTTP_HDR_ENTRY_SIZE
    add rax, r12
    mov rdi, [rax + http_hdr_entry.name_ptr]
    mov rsi, [rax + http_hdr_entry.name_len]
    mov rdx, r14
    mov rcx, r15
    call http_slice_eq_ci
    test rax, rax
    jnz .found
    inc rbx
    jmp .loop

.found:
    mov rax, rbx
    FN_EPILOGUE 0
.not_found:
    mov rax, HTTP_HDR_NONE
    FN_EPILOGUE 0

; ============================================================================
; http_hdr_find(rdi=req*, rsi=name_ptr, rdx=name_len) -> rax = index or -1
; ----------------------------------------------------------------------------
; Purpose : Find first header matching name (case-insensitive).
; Inputs  : rdi = http_req_view* req, rsi = name_ptr, rdx = name_len.
; Return  : rax = index (>= 0) or HTTP_HDR_NONE (-1).
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11, xmm0..xmm5.
; Stack   : Tail-calls http_hdr_find_next with start_idx = 0.
; ============================================================================
http_hdr_find:
    xor rcx, rcx
    jmp http_hdr_find_next

; ============================================================================
; http_hdr_count(rdi=req*, rsi=name_ptr, rdx=name_len) -> rax = count
; ----------------------------------------------------------------------------
; Purpose : Count headers matching name (case-insensitive).
; Inputs  : rdi = http_req_view* req, rsi = name_ptr, rdx = name_len.
; Return  : rax = number of matching headers.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11, xmm0..xmm5.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_hdr_count:
    FN_PROLOGUE 0
    xor r12, r12                ; count = 0
    xor rcx, rcx                ; start_idx = 0
    mov r13, rdi
    mov r14, rsi
    mov r15, rdx
.loop:
    mov rdi, r13
    mov rsi, r14
    mov rdx, r15
    call http_hdr_find_next
    test rax, rax
    js .done
    inc r12
    lea rcx, [rax + 1]
    jmp .loop
.done:
    mov rax, r12
    FN_EPILOGUE 0

; ============================================================================
; http_token_list_iter(rdi=ptr, rsi=len, rdx=u64* cursor, rcx=aegis_slice* out)
; ----------------------------------------------------------------------------
; Purpose : Iterate comma-separated tokens in a header value, trimming OWS
;           and skipping empty elements.
; Inputs  : rdi = header value ptr
;           rsi = header value len
;           rdx = uint64_t* cursor (initialized to 0 by caller)
;           rcx = aegis_slice* out_tok
; Return  : rax = 1 if token yielded, 0 if end of list, < 0 on invalid args.
; Clobbers: rax, rcx, rdx, r8, r9, r10.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_token_list_iter:
    FN_PROLOGUE 0
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval
    test rsi, rsi
    jz .eof
    test rdi, rdi
    jz .inval

    mov r12, rdi                ; base ptr
    mov r13, rsi                ; total len
    mov r14, rdx                ; cursor*
    mov r15, rcx                ; out_tok*
    mov rbx, [r14]              ; pos = *cursor

.next_seg:
    cmp rbx, r13
    jae .eof_update

    ; Find next ',' or end of string
    mov r8, rbx                 ; seg_start
.scan_comma:
    cmp rbx, r13
    jae .seg_end
    cmp byte [r12 + rbx], ','
    je .got_comma
    inc rbx
    jmp .scan_comma

.got_comma:
    mov r9, rbx                 ; seg_end
    inc rbx                     ; advance past ','
    jmp .trim_seg

.seg_end:
    mov r9, rbx

.trim_seg:
    lea rdi, [r12 + r8]
    mov rsi, r9
    sub rsi, r8
    call http_trim_ows          ; rax = trimmed_ptr, rdx = trimmed_len
    test rdx, rdx
    jz .next_seg                ; skip empty OWS-only segments

    mov [r15 + aegis_slice.ptr], rax
    mov [r15 + aegis_slice.len], rdx
    mov [r14], rbx
    mov rax, 1
    FN_EPILOGUE 0

.eof_update:
    mov [r14], rbx
.eof:
    mov qword [r15 + aegis_slice.ptr], 0
    mov qword [r15 + aegis_slice.len], 0
    xor rax, rax
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ============================================================================
; http_token_list_contains_ci(rdi=val_ptr, rsi=val_len, rdx=tok_ptr, rcx=tok_len)
; ----------------------------------------------------------------------------
; Purpose : Check whether a comma-separated header value contains an exact
;           token (case-insensitive) after OWS trimming. Prevents substring
;           false positives (e.g. "Upgraded" does NOT match "Upgrade").
; Inputs  : rdi=val_ptr, rsi=val_len, rdx=tok_ptr, rcx=tok_len.
; Return  : rax = 1 if token found, 0 otherwise.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11, xmm0..xmm5.
; Stack   : FN_PROLOGUE 32 (cursor [rbp+0], slice [rbp+8..23]).
; ============================================================================
http_token_list_contains_ci:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .no
    test rsi, rsi
    jz .no
    test rdx, rdx
    jz .no
    test rcx, rcx
    jz .no

    mov r12, rdi                ; val_ptr
    mov r13, rsi                ; val_len
    mov r14, rdx                ; tok_ptr
    mov r15, rcx                ; tok_len
    mov qword [rbp + 0], 0      ; cursor = 0

.iter_loop:
    mov rdi, r12
    mov rsi, r13
    lea rdx, [rbp + 0]          ; &cursor
    lea rcx, [rbp + 8]          ; &out_tok
    call http_token_list_iter
    cmp rax, 1
    jne .no

    mov rdi, [rbp + 8 + aegis_slice.ptr]
    mov rsi, [rbp + 8 + aegis_slice.len]
    mov rdx, r14
    mov rcx, r15
    call http_slice_eq_ci
    test rax, rax
    jz .iter_loop

    mov rax, 1
    FN_EPILOGUE 32

.no:
    xor rax, rax
    FN_EPILOGUE 32

; ============================================================================
; http_ws_validate_key(rdi=val_ptr, rsi=val_len, rdx=aegis_slice* out_trimmed)
; ----------------------------------------------------------------------------
; Purpose : Trim OWS on Sec-WebSocket-Key, enforce 24-char Base64 encoding,
;           and strictly decode to verify raw nonce is exactly 16 bytes.
; Inputs  : rdi = val_ptr, rsi = val_len, rdx = optional aegis_slice* out_trimmed.
; Return  : rax = AEGIS_OK (0) or AEGIS_ERR_PROTOCOL (< 0).
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 32 (16B decoded nonce buffer at [rbp+0..15]).
; ============================================================================
http_ws_validate_key:
    FN_PROLOGUE 32
    test rdi, rdi
    jz .bad
    mov r12, rdx                ; out_trimmed*

    call http_trim_ows          ; rax = ptr, rdx = len
    cmp rdx, WS_KEY_B64_LEN
    jne .bad

    mov r13, rax                ; trimmed_ptr
    mov r14, rdx                ; trimmed_len (24)

    mov rdi, r13
    mov rsi, r14
    lea rdx, [rbp + 0]          ; dst16
    mov rcx, 16
    call http_base64_decode_strict
    mov r15, rax

    ; Zeroize decoded nonce buffer regardless of outcome
    lea rdi, [rbp + 0]
    mov rsi, 16
    call aegis_zeroize

    cmp r15, WS_KEY_RAW_LEN
    jne .bad

    test r12, r12
    jz .ok
    mov [r12 + aegis_slice.ptr], r13
    mov [r12 + aegis_slice.len], r14
.ok:
    xor rax, rax
    FN_EPILOGUE 32
.bad:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 32

; ============================================================================
; http_ws_validate_version(rdi=val_ptr, rsi=val_len) -> rax = status
; ----------------------------------------------------------------------------
; Purpose : Validate Sec-WebSocket-Version header value per RFC 6455 §4.2.1.
; Inputs  : rdi = val_ptr, rsi = val_len.
; Return  : rax = AEGIS_OK if "13",
;                 AEGIS_ERR_UNSUPPORTED if valid decimal integer != 13 (426),
;                 AEGIS_ERR_PROTOCOL if empty or non-numeric (400).
; Clobbers: rax, rcx, rdx, rdi, rsi.
; Stack   : 0 bytes (leaf).
; ============================================================================
http_ws_validate_version:
    test rdi, rdi
    jz .proto
    call http_trim_ows          ; rax = ptr, rdx = len
    test rdx, rdx
    jz .proto

    ; Verify all characters are ASCII digits '0'..'9'
    xor rcx, rcx
.digit_loop:
    cmp rcx, rdx
    jae .digits_ok
    movzx r8d, byte [rax + rcx]
    sub r8d, '0'
    cmp r8d, 9
    ja .proto
    inc rcx
    jmp .digit_loop

.digits_ok:
    cmp rdx, 2
    jne .unsup
    cmp word [rax], 0x3331      ; "13" little-endian
    jne .unsup
    xor rax, rax
    ret
.unsup:
    mov rax, AEGIS_ERR_UNSUPPORTED
    ret
.proto:
    mov rax, AEGIS_ERR_PROTOCOL
    ret

; ============================================================================
; http_validate_upgrade_headers(rdi=req*, rsi=cfg*, rdx=neg*) -> rax = status
; ----------------------------------------------------------------------------
; Purpose : Validate all RFC 6455 §4.2.1 upgrade headers and server policy
;           (Upgrade, Connection, Sec-WebSocket-Version, Sec-WebSocket-Key,
;            required_path, allowed_origins, auth_cb).
; Inputs  : rdi = http_req_view* req (in HTTP_PARSE_DONE state)
;           rsi = ws_upgrade_cfg* cfg (optional, may be NULL)
;           rdx = ws_negotiated* neg (status_code & rej_reason populated on err)
; Return  : rax = AEGIS_OK (0) or negative error code.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11, xmm0..xmm5.
; Stack   : FN_PROLOGUE 16.
; ============================================================================
http_validate_upgrade_headers:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .inval

    mov r12, rdi                ; req*
    mov r13, rsi                ; cfg*
    mov r14, rdx                ; neg*

    ; 1. Check Upgrade header(s) contain "websocket"
    xor rbx, rbx                ; start_idx = 0
.upgr_loop:
    mov rdi, r12
    lea rsi, [rel _str_hdr_upgr]
    mov rdx, 7
    mov rcx, rbx
    call http_hdr_find_next
    test rax, rax
    js .err_upgrade
    mov rbx, rax
    imul r8, rax, HTTP_HDR_ENTRY_SIZE
    add r8, [r12 + http_req_view.hdrs_ptr]
    mov rdi, [r8 + http_hdr_entry.val_ptr]
    mov rsi, [r8 + http_hdr_entry.val_len]
    lea rdx, [rel _tok_websocket]
    mov rcx, 9
    call http_token_list_contains_ci
    test rax, rax
    jnz .check_conn
    inc rbx
    jmp .upgr_loop

.check_conn:
    ; 2. Check Connection header(s) contain "Upgrade"
    xor rbx, rbx
.conn_loop:
    mov rdi, r12
    lea rsi, [rel _str_hdr_conn]
    mov rdx, 10
    mov rcx, rbx
    call http_hdr_find_next
    test rax, rax
    js .err_conn
    mov rbx, rax
    imul r8, rax, HTTP_HDR_ENTRY_SIZE
    add r8, [r12 + http_req_view.hdrs_ptr]
    mov rdi, [r8 + http_hdr_entry.val_ptr]
    mov rsi, [r8 + http_hdr_entry.val_len]
    lea rdx, [rel _tok_upgrade]
    mov rcx, 7
    call http_token_list_contains_ci
    test rax, rax
    jnz .check_ver
    inc rbx
    jmp .conn_loop

.check_ver:
    ; 3. Check Sec-WebSocket-Version == "13"
    mov rax, [r12 + http_req_view.ws_ver_idx]
    test rax, rax
    js .err_bad_ver
    imul r8, rax, HTTP_HDR_ENTRY_SIZE
    add r8, [r12 + http_req_view.hdrs_ptr]
    mov rdi, [r8 + http_hdr_entry.val_ptr]
    mov rsi, [r8 + http_hdr_entry.val_len]
    call http_ws_validate_version
    cmp rax, AEGIS_OK
    je .check_key
    cmp rax, AEGIS_ERR_UNSUPPORTED
    je .err_unsup_ver
    jmp .err_bad_ver

.check_key:
    ; 4. Check Sec-WebSocket-Key (strict 24B Base64 -> 16B nonce)
    mov rax, [r12 + http_req_view.ws_key_idx]
    test rax, rax
    js .err_bad_key
    imul r8, rax, HTTP_HDR_ENTRY_SIZE
    add r8, [r12 + http_req_view.hdrs_ptr]
    mov rdi, [r8 + http_hdr_entry.val_ptr]
    mov rsi, [r8 + http_hdr_entry.val_len]
    xor rdx, rdx
    call http_ws_validate_key
    test rax, rax
    js .err_bad_key

    ; 5. Optional cfg checks
    test r13, r13
    jz .all_ok

    ; 5a. Required path check
    mov rcx, [r13 + ws_upgrade_cfg.required_path_len]
    test rcx, rcx
    jz .chk_origin
    mov rdx, [r13 + ws_upgrade_cfg.required_path_ptr]
    test rdx, rdx
    jz .chk_origin
    mov rdi, [r12 + http_req_view.path_ptr]
    mov rsi, [r12 + http_req_view.path_len]
    call http_slice_eq
    test rax, rax
    jz .err_path

.chk_origin:
    mov rbx, [r13 + ws_upgrade_cfg.allowed_origins_cnt]
    test rbx, rbx
    jz .chk_auth
    mov r15, [r13 + ws_upgrade_cfg.allowed_origins_ptr]
    test r15, r15
    jz .chk_auth

    mov rax, [r12 + http_req_view.origin_idx]
    test rax, rax
    js .err_origin
    imul r8, rax, HTTP_HDR_ENTRY_SIZE
    add r8, [r12 + http_req_view.hdrs_ptr]
    mov [rbp + 0], r8           ; save Origin entry*

    xor r9, r9                  ; i = 0
.orig_loop:
    cmp r9, rbx
    jae .err_origin
    imul rax, r9, AEGIS_SLICE_SIZE
    mov rdx, [r15 + rax + aegis_slice.ptr]
    mov rcx, [r15 + rax + aegis_slice.len]
    mov r8, [rbp + 0]
    mov rdi, [r8 + http_hdr_entry.val_ptr]
    mov rsi, [r8 + http_hdr_entry.val_len]
    push r9
    call http_slice_eq_ci
    pop r9
    test rax, rax
    jnz .chk_auth
    inc r9
    jmp .orig_loop

.chk_auth:
    mov r8, [r13 + ws_upgrade_cfg.auth_cb]
    test r8, r8
    jz .all_ok
    mov rax, [r12 + http_req_view.auth_idx]
    xor rsi, rsi
    xor rdx, rdx
    test rax, rax
    js .call_auth
    imul r9, rax, HTTP_HDR_ENTRY_SIZE
    add r9, [r12 + http_req_view.hdrs_ptr]
    mov rsi, [r9 + http_hdr_entry.val_ptr]
    mov rdx, [r9 + http_hdr_entry.val_len]
.call_auth:
    mov rdi, [r13 + ws_upgrade_cfg.auth_ctx]
    mov rcx, r12
    call r8
    test rax, rax
    js .err_auth

.all_ok:
    xor rax, rax
    FN_EPILOGUE 16

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

.err_upgrade:
    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_BAD_REQUEST
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_BAD_UPGRADE
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 16

.err_conn:
    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_BAD_REQUEST
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_BAD_CONN
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 16

.err_bad_ver:
    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_BAD_REQUEST
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_BAD_WS_VER
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 16

.err_unsup_ver:
    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_UPGRADE_REQUIRED
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_UNSUPPORTED_WS_VER
    mov rax, AEGIS_ERR_UNSUPPORTED
    FN_EPILOGUE 16

.err_bad_key:
    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_BAD_REQUEST
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_BAD_WS_KEY
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 16

.err_path:
    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_NOT_FOUND
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_PATH_MISMATCH
    mov rax, AEGIS_ERR_NOT_FOUND
    FN_EPILOGUE 16

.err_origin:
    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_FORBIDDEN
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_ORIGIN_DENIED
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 16

.err_auth:
    mov qword [r14 + ws_negotiated.status_code], HTTP_STATUS_UNAUTHORIZED
    mov qword [r14 + ws_negotiated.rej_reason], HTTP_REJ_AUTH_FAILED
    mov rax, AEGIS_ERR_AUTH
    FN_EPILOGUE 16
