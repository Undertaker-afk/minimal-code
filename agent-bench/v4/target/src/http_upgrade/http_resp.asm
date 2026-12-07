; ============================================================================
; http_upgrade/http_resp.asm — HTTP/1.1 101 & Error Response Builders
; ============================================================================
; Implements:
;   - http_resp_build_101
;   - http_resp_build_error
;   - http_resp_build_400
;   - http_resp_build_401
;   - http_resp_build_405
;   - http_resp_build_426
;   - http_resp_build_431
;   - http_resp_build_from_negotiated
;   - http_resp_write_ring
; ============================================================================
default rel

%include "http_upgrade.inc"

extern aegis_ring_avail_write
extern aegis_ring_write

section .rodata
_resp_101_hdr:
    db "HTTP/1.1 101 Switching Protocols", 13, 10
    db "Upgrade: websocket", 13, 10
    db "Connection: Upgrade", 13, 10
    db "Sec-WebSocket-Accept: "
%define _RESP_101_HDR_LEN 95

_resp_hdr_proto:    db "Sec-WebSocket-Protocol: "
%define _RESP_HDR_PROTO_LEN 24

_resp_hdr_ext:      db "Sec-WebSocket-Extensions: "
%define _RESP_HDR_EXT_LEN 26

_resp_http11_sp:    db "HTTP/1.1 "
%define _RESP_HTTP11_SP_LEN 9

_resp_crlf:         db 13, 10
%define _RESP_CRLF_LEN 2

_resp_err_common:
    db "Connection: close", 13, 10
    db "Content-Length: 0", 13, 10
%define _RESP_ERR_COMMON_LEN 38

_resp_err_426_hdr:
    db "Sec-WebSocket-Version: 13", 13, 10
%define _RESP_ERR_426_LEN 27

_resp_err_405_hdr:
    db "Allow: GET", 13, 10
%define _RESP_ERR_405_LEN 12

_resp_err_401_hdr:
    db "WWW-Authenticate: Bearer realm=", 34, "aegisws", 34, 13, 10
%define _RESP_ERR_401_LEN 49

section .text
global http_resp_build_101
global http_resp_build_error
global http_resp_build_400
global http_resp_build_401
global http_resp_build_405
global http_resp_build_426
global http_resp_build_431
global http_resp_build_from_negotiated
global http_resp_write_ring

; ============================================================================
; _resp_emit(rdi=out_buf, rsi=u64* pos, rdx=out_cap, rcx=src, r8=len) -> rax
; Internal bounds-checked buffer append helper. Returns 0 on ok, NOMEM on ovf.
; ============================================================================
_resp_emit:
    mov rax, [rsi]
    add rax, r8
    cmp rax, rdx
    ja .nomem
    push rsi
    push r8
    mov r9, [rsi]
    lea rdi, [rdi + r9]
    mov rsi, rcx
    mov rdx, r8
    call aegis_memcpy
    pop r8
    pop rsi
    add [rsi], r8
    xor rax, rax
    ret
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    ret

; ============================================================================
; _resp_emit_status_code(rdi=out_buf, rsi=u64* pos, rdx=out_cap, rcx=code)
; Emits 3-digit ASCII HTTP status code (e.g. "400").
; ============================================================================
_resp_emit_status_code:
    mov rax, [rsi]
    add rax, 3
    cmp rax, rdx
    ja .nomem
    mov r8, [rsi]
    mov eax, ecx
    mov ecx, 100
    xor edx, edx
    div ecx                     ; eax = hundreds, edx = rem
    add al, '0'
    mov [rdi + r8], al
    mov eax, edx
    mov ecx, 10
    xor edx, edx
    div ecx                     ; eax = tens, edx = ones
    add al, '0'
    add dl, '0'
    mov [rdi + r8 + 1], al
    mov [rdi + r8 + 2], dl
    add qword [rsi], 3
    xor rax, rax
    ret
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    ret

; ============================================================================
; http_resp_build_101(rdi=neg*, rsi=out_buf, rdx=out_cap) -> rax = len / err
; ----------------------------------------------------------------------------
; Purpose : Serialize RFC 6455 §4.2.2 101 Switching Protocols response.
; Inputs  : rdi = ws_negotiated* neg (accept_len must be 28)
;           rsi = uint8_t* out_buf
;           rdx = out_cap
; Return  : rax = total bytes written (> 0) or AEGIS_ERR_INVAL / NOMEM.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 16 (cursor [rbp+0]).
; ============================================================================
http_resp_build_101:
    FN_PROLOGUE 16
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    cmp qword [rdi + ws_negotiated.accept_len], WS_ACCEPT_B64_LEN
    jne .inval

    mov r12, rdi                ; neg*
    mov r13, rsi                ; out_buf
    mov r14, rdx                ; out_cap
    mov qword [rbp + 0], 0      ; pos = 0

    ; 1. Status line + Upgrade + Connection + "Sec-WebSocket-Accept: "
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_101_hdr]
    mov r8, _RESP_101_HDR_LEN
    call _resp_emit
    test rax, rax
    js .done

    ; 2. 28-byte Base64 Sec-WebSocket-Accept + CRLF
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [r12 + ws_negotiated.accept_key]
    mov r8, WS_ACCEPT_B64_LEN
    call _resp_emit
    test rax, rax
    js .done

    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_crlf]
    mov r8, _RESP_CRLF_LEN
    call _resp_emit
    test rax, rax
    js .done

    ; 3. Optional Sec-WebSocket-Protocol
    mov r8, [r12 + ws_negotiated.subprotocol_len]
    test r8, r8
    jz .chk_ext
    mov rcx, [r12 + ws_negotiated.subprotocol_ptr]
    test rcx, rcx
    jz .chk_ext

    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_hdr_proto]
    mov r8, _RESP_HDR_PROTO_LEN
    call _resp_emit
    test rax, rax
    js .done

    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    mov rcx, [r12 + ws_negotiated.subprotocol_ptr]
    mov r8, [r12 + ws_negotiated.subprotocol_len]
    call _resp_emit
    test rax, rax
    js .done

    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_crlf]
    mov r8, _RESP_CRLF_LEN
    call _resp_emit
    test rax, rax
    js .done

.chk_ext:
    ; 4. Optional Sec-WebSocket-Extensions
    cmp qword [r12 + ws_negotiated.deflate_enabled], 0
    je .final_crlf
    mov r8, [r12 + ws_negotiated.ext_header_len]
    test r8, r8
    jz .final_crlf

    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_hdr_ext]
    mov r8, _RESP_HDR_EXT_LEN
    call _resp_emit
    test rax, rax
    js .done

    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [r12 + ws_negotiated.ext_header_buf]
    mov r8, [r12 + ws_negotiated.ext_header_len]
    call _resp_emit
    test rax, rax
    js .done

    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_crlf]
    mov r8, _RESP_CRLF_LEN
    call _resp_emit
    test rax, rax
    js .done

.final_crlf:
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_crlf]
    mov r8, _RESP_CRLF_LEN
    call _resp_emit
    test rax, rax
    js .done

    mov rax, [rbp + 0]
.done:
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ============================================================================
; http_resp_build_error(rdi=status_code, rsi=rej_reason, rdx=out_buf, rcx=cap)
; ----------------------------------------------------------------------------
; Purpose : Serialize deterministic HTTP/1.1 error response (400/401/403/
;           404/405/426/431) with Connection: close and Content-Length: 0.
; Inputs  : rdi = status_code (100..599)
;           rsi = rej_reason (HTTP_REJ_*, reserved for future diagnostics)
;           rdx = out_buf
;           rcx = out_cap
; Return  : rax = bytes written (> 0) or AEGIS_ERR_INVAL / NOMEM.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 16 (cursor [rbp+0]).
; ============================================================================
http_resp_build_error:
    FN_PROLOGUE 16
    test rdx, rdx
    jz .inval
    cmp rdi, 400
    jb .inval
    cmp rdi, 599
    ja .inval

    mov r12, rdi                ; status_code
    mov r13, rdx                ; out_buf
    mov r14, rcx                ; out_cap
    mov qword [rbp + 0], 0      ; pos = 0

    ; 1. "HTTP/1.1 "
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_http11_sp]
    mov r8, _RESP_HTTP11_SP_LEN
    call _resp_emit
    test rax, rax
    js .done

    ; 2. 3-digit status code
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    mov rcx, r12
    call _resp_emit_status_code
    test rax, rax
    js .done

    ; 3. " " (1 byte)
    mov rax, [rbp + 0]
    inc rax
    cmp rax, r14
    ja .nomem
    mov r8, [rbp + 0]
    mov byte [r13 + r8], ' '
    inc qword [rbp + 0]

    ; 4. Reason phrase
    mov rdi, r12
    call http_upgrade_status_reason ; rax = ptr, rdx = len
    mov rcx, rax
    mov r8, rdx
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    call _resp_emit
    test rax, rax
    js .done

    ; 5. CRLF
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_crlf]
    mov r8, _RESP_CRLF_LEN
    call _resp_emit
    test rax, rax
    js .done

    ; 6. Common error headers (Connection: close, Content-Length: 0)
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_err_common]
    mov r8, _RESP_ERR_COMMON_LEN
    call _resp_emit
    test rax, rax
    js .done

    ; 7. Status-specific headers (426 / 405 / 401)
    cmp r12, HTTP_STATUS_UPGRADE_REQUIRED
    je .add_426
    cmp r12, HTTP_STATUS_METHOD_NOT_ALLOWED
    je .add_405
    cmp r12, HTTP_STATUS_UNAUTHORIZED
    je .add_401
    jmp .final_crlf

.add_426:
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_err_426_hdr]
    mov r8, _RESP_ERR_426_LEN
    call _resp_emit
    test rax, rax
    js .done
    jmp .final_crlf

.add_405:
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_err_405_hdr]
    mov r8, _RESP_ERR_405_LEN
    call _resp_emit
    test rax, rax
    js .done
    jmp .final_crlf

.add_401:
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_err_401_hdr]
    mov r8, _RESP_ERR_401_LEN
    call _resp_emit
    test rax, rax
    js .done

.final_crlf:
    mov rdi, r13
    mov rsi, rbp
    mov rdx, r14
    lea rcx, [rel _resp_crlf]
    mov r8, _RESP_CRLF_LEN
    call _resp_emit
    test rax, rax
    js .done

    mov rax, [rbp + 0]
.done:
    FN_EPILOGUE 16
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 16
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 16

; ============================================================================
; Convenience Wrappers: 400, 401, 405, 426, 431
; Inputs: rdi = rej_reason, rsi = out_buf, rdx = out_cap -> rax = len / err
; ============================================================================
http_resp_build_400:
    mov rcx, rdx
    mov rdx, rsi
    mov rsi, rdi
    mov rdi, HTTP_STATUS_BAD_REQUEST
    jmp http_resp_build_error

http_resp_build_401:
    mov rcx, rdx
    mov rdx, rsi
    mov rsi, rdi
    mov rdi, HTTP_STATUS_UNAUTHORIZED
    jmp http_resp_build_error

http_resp_build_405:
    mov rcx, rdx
    mov rdx, rsi
    mov rsi, rdi
    mov rdi, HTTP_STATUS_METHOD_NOT_ALLOWED
    jmp http_resp_build_error

http_resp_build_426:
    mov rcx, rdx
    mov rdx, rsi
    mov rsi, rdi
    mov rdi, HTTP_STATUS_UPGRADE_REQUIRED
    jmp http_resp_build_error

http_resp_build_431:
    mov rcx, rdx
    mov rdx, rsi
    mov rsi, rdi
    mov rdi, HTTP_STATUS_HDR_FIELDS_LARGE
    jmp http_resp_build_error

; ============================================================================
; http_resp_build_from_negotiated(rdi=neg*, rsi=out_buf, rdx=out_cap) -> rax
; ----------------------------------------------------------------------------
; Purpose : Build 101 or appropriate error response from ws_negotiated.
; Inputs  : rdi = ws_negotiated* neg, rsi = out_buf, rdx = out_cap.
; Return  : rax = bytes written (> 0) or negative error.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : Tail-calls build_101 or build_error.
; ============================================================================
http_resp_build_from_negotiated:
    test rdi, rdi
    jz .inval
    cmp qword [rdi + ws_negotiated.status_code], HTTP_STATUS_SWITCHING_PROTOCOLS
    je http_resp_build_101
    mov rcx, rdx
    mov rdx, rsi
    mov rsi, [rdi + ws_negotiated.rej_reason]
    mov rdi, [rdi + ws_negotiated.status_code]
    jmp http_resp_build_error
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ============================================================================
; http_resp_write_ring(rdi=neg*, rsi=ring*, rdx=scratch_buf, rcx=scratch_cap)
; ----------------------------------------------------------------------------
; Purpose : Format HTTP response into scratch_buf and write atomically to ring.
; Inputs  : rdi = ws_negotiated* neg
;           rsi = aegis_ring* ring
;           rdx = uint8_t* scratch_buf
;           rcx = scratch_cap
; Return  : rax = bytes written into ring (> 0) or negative error.
; Clobbers: rax, rcx, rdx, rsi, rdi, r8..r11.
; Stack   : FN_PROLOGUE 0.
; ============================================================================
http_resp_write_ring:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rsi, rsi
    jz .inval
    test rdx, rdx
    jz .inval
    test rcx, rcx
    jz .inval

    mov r12, rdi                ; neg*
    mov r13, rsi                ; ring*
    mov r14, rdx                ; scratch_buf
    mov r15, rcx                ; scratch_cap

    mov rdi, r12
    mov rsi, r14
    mov rdx, r15
    call http_resp_build_from_negotiated
    test rax, rax
    js .done
    mov rbx, rax                ; response_len

    mov rdi, r13
    call aegis_ring_avail_write
    cmp rax, rbx
    jb .nomem

    mov rdi, r13
    mov rsi, r14
    mov rdx, rbx
    call aegis_ring_write
.done:
    FN_EPILOGUE 0
.nomem:
    mov rax, AEGIS_ERR_NOMEM
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
