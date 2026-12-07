; ============================================================================
; src/ws_frame/ws_utf8.asm — Streaming DFA UTF-8 & Close Code Validator
; ============================================================================
; Implements:
;   1. Incremental RFC 3629 UTF-8 DFA validator (ws_utf8_init / feed / finish)
;      capable of validating UTF-8 sequences split across arbitrary WebSocket
;      fragment boundaries, with an SSE2 ASCII fast-path when in ACCEPT state.
;   2. Strict rejection of overlong encodings (C0..C1, E0 80..9F, F0 80..8F),
;      UTF-16 surrogates (ED A0..BF -> U+D800..U+DFFF), codepoints > U+10FFFF
;      (F4 90..BF, F5..FF), and unexpected/missing continuation bytes.
;   3. RFC 6455 §7.4.1 Close frame status code & UTF-8 reason validator.
; ============================================================================
default rel

%include "ws_frame.inc"

section .rodata

; ----------------------------------------------------------------------------
; 256-byte Byte-to-Character-Class Lookup Table (classes 0..11)
;   0: 00..7F  ASCII
;   1: 80..8F  continuation low
;   2: C2..DF  2-byte lead
;   3: E1..EC, EE..EF  normal 3-byte lead
;   4: ED      3-byte surrogate-guard lead (next must be 80..9F)
;   5: F4      4-byte max-Unicode-guard lead (next must be 80..8F)
;   6: F1..F3  normal 4-byte lead
;   7: A0..BF  continuation high
;   8: C0..C1, F5..FF  always invalid byte
;   9: 90..9F  continuation mid
;  10: E0      3-byte overlong-guard lead (next must be A0..BF)
;  11: F0      4-byte overlong-guard lead (next must be 90..BF)
; ----------------------------------------------------------------------------
_utf8_class_tbl:
    ; 0x00..0x7F: 128 x class 0 (ASCII)
    times 128 db 0
    ; 0x80..0x8F: 16 x class 1
    times 16  db 1
    ; 0x90..0x9F: 16 x class 9
    times 16  db 9
    ; 0xA0..0xBF: 32 x class 7
    times 32  db 7
    ; 0xC0..0xC1: 2 x class 8 (overlong invalid)
    times 2   db 8
    ; 0xC2..0xDF: 30 x class 2 (2-byte lead)
    times 30  db 2
    ; 0xE0: class 10 (3-byte overlong guard)
    db 10
    ; 0xE1..0xEC: 12 x class 3 (3-byte lead)
    times 12  db 3
    ; 0xED: class 4 (3-byte surrogate guard)
    db 4
    ; 0xEE..0xEF: 2 x class 3 (3-byte lead)
    times 2   db 3
    ; 0xF0: class 11 (4-byte overlong guard)
    db 11
    ; 0xF1..0xF3: 3 x class 6 (4-byte lead)
    times 3   db 6
    ; 0xF4: class 5 (4-byte >U+10FFFF guard)
    db 5
    ; 0xF5..0xFF: 11 x class 8 (invalid)
    times 11  db 8

; ----------------------------------------------------------------------------
; 9 states x 16 bytes (144 bytes) Transition Table:
;   next_state = _utf8_trans_tbl[ (state << 4) | class ]
;   States: 0=ACCEPT, 1=REJECT, 2=TAIL1, 3=TAIL2, 4=E0, 5=ED, 6=TAIL3, 7=F0, 8=F4
;   Classes:  0   1   2   3   4   5   6   7   8   9  10  11 | pad(12..15)
; ----------------------------------------------------------------------------
_utf8_trans_tbl:
    ; State 0 (ACCEPT)
    db 0, 1, 2, 3, 5, 8, 6, 1, 1, 1, 4, 7,  1, 1, 1, 1
    ; State 1 (REJECT)
    db 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,  1, 1, 1, 1
    ; State 2 (TAIL1: expect any cont 1, 7, 9 -> ACCEPT)
    db 1, 0, 1, 1, 1, 1, 1, 0, 1, 0, 1, 1,  1, 1, 1, 1
    ; State 3 (TAIL2: expect any cont 1, 7, 9 -> TAIL1)
    db 1, 2, 1, 1, 1, 1, 1, 2, 1, 2, 1, 1,  1, 1, 1, 1
    ; State 4 (E0: expect 0xA0..0xBF = class 7 -> TAIL1)
    db 1, 1, 1, 1, 1, 1, 1, 2, 1, 1, 1, 1,  1, 1, 1, 1
    ; State 5 (ED: expect 0x80..0x9F = classes 1, 9 -> TAIL1)
    db 1, 2, 1, 1, 1, 1, 1, 1, 1, 2, 1, 1,  1, 1, 1, 1
    ; State 6 (TAIL3: expect any cont 1, 7, 9 -> TAIL2)
    db 1, 3, 1, 1, 1, 1, 1, 3, 1, 3, 1, 1,  1, 1, 1, 1
    ; State 7 (F0: expect 0x90..0xBF = classes 7, 9 -> TAIL2)
    db 1, 1, 1, 1, 1, 1, 1, 3, 1, 3, 1, 1,  1, 1, 1, 1
    ; State 8 (F4: expect 0x80..0x8F = class 1 -> TAIL2)
    db 1, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,  1, 1, 1, 1

section .text
global ws_utf8_init
global ws_utf8_reset
global ws_utf8_feed
global ws_utf8_finish
global ws_utf8_validate_buf
global ws_utf8_is_accept
global ws_close_validate_code
global ws_close_validate_payload

; ----------------------------------------------------------------------------
; ws_utf8_init(rdi=ws_utf8_dfa*) -> rax = status
; Purpose:   Initializes a streaming UTF-8 DFA struct to ACCEPT state.
; Inputs:    rdi = pointer to ws_utf8_dfa (32 bytes).
; Return:    rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_utf8_init:
    test rdi, rdi
    jz .inval
    mov dword [rdi + ws_utf8_dfa.state], WS_UTF8_ACCEPT
    mov dword [rdi + ws_utf8_dfa.flags], 0
    mov qword [rdi + ws_utf8_dfa.bytes_seen], 0
    mov qword [rdi + ws_utf8_dfa.err_offset], 0
    mov dword [rdi + ws_utf8_dfa.codepoint], 0
    mov dword [rdi + ws_utf8_dfa.reserved], 0
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_utf8_reset(rdi=ws_utf8_dfa*) -> rax = status
; Purpose:   Resets an existing ws_utf8_dfa to ACCEPT, preserving flags.
; Inputs:    rdi = pointer to ws_utf8_dfa.
; Return:    rax = AEGIS_OK or AEGIS_ERR_INVAL.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_utf8_reset:
    test rdi, rdi
    jz .inval
    mov dword [rdi + ws_utf8_dfa.state], WS_UTF8_ACCEPT
    mov qword [rdi + ws_utf8_dfa.bytes_seen], 0
    mov qword [rdi + ws_utf8_dfa.err_offset], 0
    mov dword [rdi + ws_utf8_dfa.codepoint], 0
    xor eax, eax
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_utf8_is_accept(rdi=const ws_utf8_dfa*) -> rax = 1 if ACCEPT else 0
; Purpose:   Checks if the DFA is currently at a valid codepoint boundary.
; Inputs:    rdi = pointer to ws_utf8_dfa.
; Return:    rax = 1 if state == WS_UTF8_ACCEPT, else 0.
; Clobbers:  rax.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_utf8_is_accept:
    xor eax, eax
    test rdi, rdi
    jz .done
    cmp dword [rdi + ws_utf8_dfa.state], WS_UTF8_ACCEPT
    sete al
.done:
    ret

; ----------------------------------------------------------------------------
; ws_utf8_feed(rdi=ws_utf8_dfa*, rsi=buf, rdx=len) -> rax = status
; Purpose:   Feeds a chunk of bytes into the incremental UTF-8 DFA validator.
;            Uses an SSE2 pmovmskb ASCII fast-path whenever state == ACCEPT
;            and >= 16 bytes remain, dropping seamlessly into the byte-by-byte
;            DFA for non-ASCII / split codepoints.
; Inputs:    rdi = ws_utf8_dfa*
;            rsi = input bytes (may be NULL only when len == 0)
;            rdx = len in bytes
; Return:    rax = AEGIS_OK (0) if valid so far (including mid-codepoint),
;                  AEGIS_ERR_UTF8 (-8) on invalid byte/sequence (err_offset set),
;                  AEGIS_ERR_INVAL (-1) on invalid pointer.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8, r9, r10, r11, xmm0.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_utf8_feed:
    FN_PROLOGUE 0
    test rdi, rdi
    jz .inval
    test rdx, rdx
    jz .check_sticky
    test rsi, rsi
    jz .inval

    mov r8d, [rdi + ws_utf8_dfa.state]
    cmp r8d, WS_UTF8_REJECT
    je .already_reject

    lea r9,  [rel _utf8_class_tbl]
    lea r10, [rel _utf8_trans_tbl]
    mov r11, [rdi + ws_utf8_dfa.bytes_seen]

.outer_loop:
    test rdx, rdx
    jz .feed_ok

    ; SSE2 ASCII fast-path only when in ACCEPT state and >= 16 bytes remain
    test r8d, r8d
    jnz .scalar_step
    cmp rdx, 16
    jb .scalar_step

.ascii_16_loop:
    movdqu xmm0, [rsi]
    pmovmskb eax, xmm0
    test eax, eax
    jnz .scalar_step            ; non-ASCII byte encountered in this 16B chunk
    add rsi, 16
    sub rdx, 16
    add r11, 16
    cmp rdx, 16
    jae .ascii_16_loop
    test rdx, rdx
    jz .feed_ok

.scalar_step:
    movzx eax, byte [rsi]
    movzx ecx, byte [r9 + rax]  ; char class (0..11)
    mov eax, r8d
    shl eax, 4
    or eax, ecx
    movzx r8d, byte [r10 + rax] ; next DFA state
    cmp r8d, WS_UTF8_REJECT
    je .reject_now

    inc rsi
    inc r11
    dec rdx
    jmp .outer_loop

.check_sticky:
    cmp dword [rdi + ws_utf8_dfa.state], WS_UTF8_REJECT
    je .already_reject
    xor eax, eax
    FN_EPILOGUE 0

.feed_ok:
    mov [rdi + ws_utf8_dfa.state], r8d
    mov [rdi + ws_utf8_dfa.bytes_seen], r11
    xor eax, eax
    FN_EPILOGUE 0

.reject_now:
    mov dword [rdi + ws_utf8_dfa.state], WS_UTF8_REJECT
    mov [rdi + ws_utf8_dfa.bytes_seen], r11
    mov [rdi + ws_utf8_dfa.err_offset], r11
    mov rax, AEGIS_ERR_UTF8
    FN_EPILOGUE 0

.already_reject:
    mov rax, AEGIS_ERR_UTF8
    FN_EPILOGUE 0

.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0

; ----------------------------------------------------------------------------
; ws_utf8_finish(rdi=ws_utf8_dfa*) -> rax = status
; Purpose:   Finalizes streaming UTF-8 validation at end of message (FIN=1).
;            Rejects truncated multi-byte sequences (state != WS_UTF8_ACCEPT).
; Inputs:    rdi = ws_utf8_dfa*
; Return:    rax = AEGIS_OK (0) if complete valid UTF-8,
;                  AEGIS_ERR_UTF8 (-8) if truncated or previously rejected,
;                  AEGIS_ERR_INVAL (-1) if rdi == NULL.
; Clobbers:  rax, rcx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_utf8_finish:
    test rdi, rdi
    jz .inval
    mov ecx, [rdi + ws_utf8_dfa.state]
    cmp ecx, WS_UTF8_ACCEPT
    jne .bad_utf8
    xor eax, eax
    ret
.bad_utf8:
    cmp ecx, WS_UTF8_REJECT
    je .ret_err
    mov rax, [rdi + ws_utf8_dfa.bytes_seen]
    mov [rdi + ws_utf8_dfa.err_offset], rax
    mov dword [rdi + ws_utf8_dfa.state], WS_UTF8_REJECT
.ret_err:
    mov rax, AEGIS_ERR_UTF8
    ret
.inval:
    mov rax, AEGIS_ERR_INVAL
    ret

; ----------------------------------------------------------------------------
; ws_utf8_validate_buf(rdi=buf, rsi=len) -> rax = status
; Purpose:   One-shot RFC 3629 UTF-8 validation of a complete byte buffer.
; Inputs:    rdi = buf (may be NULL iff len == 0), rsi = len.
; Return:    rax = AEGIS_OK (0), AEGIS_ERR_UTF8 (-8), or AEGIS_ERR_INVAL (-1).
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0.
; Stack:     FN_PROLOGUE 32 (stack-allocated ws_utf8_dfa).
; ----------------------------------------------------------------------------
ws_utf8_validate_buf:
    FN_PROLOGUE WS_UTF8_DFA_SIZE
    test rsi, rsi
    jz .empty_ok
    test rdi, rdi
    jz .inval

    mov r12, rdi                ; buf
    mov r13, rsi                ; len

    mov rdi, rbp
    call ws_utf8_init

    mov rdi, rbp
    mov rsi, r12
    mov rdx, r13
    call ws_utf8_feed
    test rax, rax
    js .fail

    mov rdi, rbp
    call ws_utf8_finish
    FN_EPILOGUE WS_UTF8_DFA_SIZE

.empty_ok:
    xor eax, eax
    FN_EPILOGUE WS_UTF8_DFA_SIZE
.fail:
    FN_EPILOGUE WS_UTF8_DFA_SIZE
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE WS_UTF8_DFA_SIZE

; ----------------------------------------------------------------------------
; ws_close_validate_code(rdi=code_u16) -> rax = status
; Purpose:   Validates a 16-bit WebSocket Close status code per RFC 6455 §7.4.1.
;            Valid wire codes: 1000..1003, 1007..1011, 3000..4999.
;            Explicitly rejects: <1000, 1004, 1005, 1006, 1012..2999 (incl. 1015),
;            and >= 5000.
; Inputs:    rdi = 16-bit status code (zero-extended in rdi / edi).
; Return:    rax = AEGIS_OK (0) if valid, AEGIS_ERR_PROTOCOL (-7) if invalid.
; Clobbers:  rax, rcx.
; Stack:     Leaf, no stack allocation.
; ----------------------------------------------------------------------------
ws_close_validate_code:
    movzx ecx, di
    cmp ecx, 1000
    jb .bad
    cmp ecx, 1003
    jbe .ok                     ; 1000..1003
    cmp ecx, 1007
    jb .bad                     ; rejects 1004, 1005, 1006
    cmp ecx, 1011
    jbe .ok                     ; 1007..1011
    cmp ecx, WS_CLOSE_PRIVATE_MIN
    jb .bad                     ; rejects 1012..2999 (incl. 1015)
    cmp ecx, WS_CLOSE_PRIVATE_MAX
    jbe .ok                     ; 3000..4999
.bad:
    mov rax, AEGIS_ERR_PROTOCOL
    ret
.ok:
    xor eax, eax
    ret

; ----------------------------------------------------------------------------
; ws_close_validate_payload(rdi=buf, rsi=len, rdx=out_code_u16*) -> rax
; Purpose:   Validates a WebSocket Close frame payload per RFC 6455 §5.5.1 & §7.4:
;              - len == 0: valid empty Close (writes 0 to *out_code if non-NULL)
;              - len == 1: invalid (AEGIS_ERR_PROTOCOL)
;              - len > 125: invalid control payload length (AEGIS_ERR_PROTOCOL)
;              - len >= 2: big-endian u16 code must pass ws_close_validate_code,
;                and remaining (len - 2) reason bytes must be valid UTF-8.
; Inputs:    rdi = payload pointer (may be NULL iff len == 0)
;            rsi = payload byte length
;            rdx = optional pointer to uint16_t to receive decoded close code
; Return:    rax = AEGIS_OK (0) on success,
;                  AEGIS_ERR_PROTOCOL (-7) on bad length or bad close code,
;                  AEGIS_ERR_UTF8 (-8) on invalid UTF-8 reason string,
;                  AEGIS_ERR_INVAL (-1) if buf == NULL when len > 0.
; Clobbers:  rax, rcx, rdx, rdi, rsi, r8..r11, xmm0.
; Stack:     FN_PROLOGUE 0.
; ----------------------------------------------------------------------------
ws_close_validate_payload:
    FN_PROLOGUE 0
    mov r12, rdi                ; buf
    mov r13, rsi                ; len
    mov r14, rdx                ; out_code_u16*

    test r13, r13
    jnz .non_empty
    test r14, r14
    jz .ok_ret
    mov word [r14], 0
.ok_ret:
    xor eax, eax
    FN_EPILOGUE 0

.non_empty:
    test r12, r12
    jz .inval
    cmp r13, 1
    je .proto_err
    cmp r13, WS_MAX_CTRL_PAYLOAD
    ja .proto_err

    ; Read 16-bit big-endian close code: (buf[0] << 8) | buf[1]
    movzx eax, word [r12]
    xchg al, ah
    movzx r15d, ax              ; save decoded host-endian close code

    mov edi, r15d
    call ws_close_validate_code
    test rax, rax
    js .proto_err

    test r14, r14
    jz .check_reason
    mov [r14], r15w

.check_reason:
    cmp r13, 2
    je .ok_ret
    lea rdi, [r12 + 2]
    lea rsi, [r13 - 2]
    call ws_utf8_validate_buf
    ; Return AEGIS_OK or AEGIS_ERR_UTF8 directly
    FN_EPILOGUE 0

.proto_err:
    mov rax, AEGIS_ERR_PROTOCOL
    FN_EPILOGUE 0
.inval:
    mov rax, AEGIS_ERR_INVAL
    FN_EPILOGUE 0
